//! Exports: the leaves of a network that write files.
//!
//! Writing a file is framework IO, never a module's (see
//! `docs/architecture.md`, "Data access"). An export renders a node over a
//! region, converts the result from the linear Rec.2020 working space to
//! an output space (sRGB unless asked otherwise, [`OutputSpace`]), encodes
//! it with that space's tags (an ICC profile, and cICP in PNG) so readers
//! show the right colours, and writes it atomically: to a temporary file next to
//! the destination, then renamed, so a reader never sees half a file. Two
//! exports to the same destination never race: the caller runs them as
//! scheduler jobs holding the destination as a resource ([`destination`]).
//!
//! What goes wrong is said by key ([`Message`], `export-…`): the job's end
//! on the bus carries it, for an interface to show in its language.

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};

pub use helios_colour::OutputSpace;
use helios_core::jobs::{Jobs, Progress, Report, Start};
use helios_core::{
    Bus, ContentHash, Engine, Event, Graph, Image, JobId, JobSpec, Message, NodeId, Priority,
    Region, Scheduler,
};
use helios_photo::color;
use image::codecs::jpeg::JpegEncoder;
use image::codecs::tiff::TiffEncoder;
use image::{DynamicImage, ImageBuffer, ImageEncoder, Rgb};
use serde::{Deserialize, Serialize};

pub mod batch;

/// The fact kinds this crate publishes.
/// A file written crosses to other nodes with its path: private.
pub const FACTS: &[helios_core::FactDecl] =
    &[helios_core::FactDecl::of::<Written>("A file was written").crossable_private()];

/// An output format.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "format", rename_all = "lowercase")]
pub enum Format {
    Jpeg {
        #[serde(default = "default_quality")]
        quality: u8,
    },
    Png {
        #[serde(default = "default_bits")]
        bits: u8,
    },
    /// 16-bit TIFF.
    Tiff,
}

fn default_quality() -> u8 {
    92
}

fn default_bits() -> u8 {
    8
}

impl Format {
    /// The format a file name asks for, by extension.
    pub fn from_path(path: &Path) -> Option<Self> {
        match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
            "jpg" | "jpeg" => Some(Format::Jpeg {
                quality: default_quality(),
            }),
            "png" => Some(Format::Png {
                bits: default_bits(),
            }),
            "tif" | "tiff" => Some(Format::Tiff),
            _ => None,
        }
    }
}

/// The scheduler resource that serializes writes to a path.
pub fn destination(path: &Path) -> String {
    format!("destination:{}", path.display())
}

/// Values encoded in `space`, in [0, 1], three per pixel, row by row.
fn to_space(image: &Image, space: OutputSpace) -> Result<Vec<f64>, Message> {
    let channels = image.channels() as usize;
    if channels != 1 && channels < 3 {
        return Err(Message::new(
            "export-channels",
            "cannot export an image of { $channels } channels",
        )
        .with("channels", channels));
    }
    let gamut = space.gamut_map();
    let mut out = Vec::with_capacity(image.region().area() * 3);
    for pixel in image.data().chunks_exact(channels) {
        let rgb = if channels == 1 {
            [f64::from(pixel[0]); 3]
        } else {
            [
                f64::from(pixel[0]),
                f64::from(pixel[1]),
                f64::from(pixel[2]),
            ]
        };
        // Colours the space cannot hold are brought inside keeping their
        // hue and lightness (Helios's one gamut mapping), not clipped
        // channel by channel.
        for v in gamut.map(rgb) {
            out.push(space.encode(v));
        }
    }
    Ok(out)
}

/// A mask (one channel, 0 to 1) made ready to write as its values: 0
/// black, 1 white and 0.5 the middle of the file's scale, rather than as
/// linear light (which [`encode`] lifts through the sRGB curve). The
/// mask display's grey, for agents and pictures.
pub fn mask_as_grey(mask: &Image) -> Result<Image, Message> {
    if mask.channels() != 1 {
        return Err(Message::new(
            "export-not-a-mask",
            "a mask has one channel, not { $channels }",
        )
        .with("channels", mask.channels()));
    }
    Ok(Image::from_fn(mask.region(), 1, |x, y, _| {
        color::srgb_decode(f64::from(mask.pixel(x, y)[0]).clamp(0.0, 1.0)) as f32
    }))
}

/// An image (linear Rec.2020) as 8-bit sRGB, red, green, blue and an
/// opaque alpha per pixel, row by row: what an 8-bit PNG export holds,
/// for the system clipboard's images.
pub fn srgb8_rgba(image: &Image) -> Result<Vec<u8>, Message> {
    let srgb = to_space(image, OutputSpace::Srgb)?;
    let mut out = Vec::with_capacity(srgb.len() / 3 * 4);
    for rgb in srgb.chunks_exact(3) {
        out.extend(rgb.iter().map(|v| (v * 255.0).round() as u8));
        out.push(255);
    }
    Ok(out)
}

/// Encodes an image (linear Rec.2020) into the bytes of a file, in sRGB.
pub fn encode(image: &Image, format: &Format) -> Result<Vec<u8>, Message> {
    encode_in(image, format, OutputSpace::Srgb)
}

/// Encodes an image (linear Rec.2020) into the bytes of a file in `space`,
/// tagged with it: JPEG carries the space's ICC v2 profile (APP2), for
/// older readers; PNG its ICC v4 profile (iCCP) and, but for Adobe RGB,
/// its cICP chunk; TIFF its ICC v4 profile (tag 34675).
pub fn encode_in(image: &Image, format: &Format, space: OutputSpace) -> Result<Vec<u8>, Message> {
    let (w, h) = (image.region().width, image.region().height);
    let values = to_space(image, space)?;
    let eight = || -> Vec<u8> { values.iter().map(|v| (v * 255.0).round() as u8).collect() };
    let sixteen = || -> Vec<u16> {
        values
            .iter()
            .map(|v| (v * 65535.0).round() as u16)
            .collect()
    };
    let failed = |error: String| {
        Message::new(
            "export-encode-failed",
            "cannot encode the image: { $error }",
        )
        .with("error", error)
    };
    let mut out = Cursor::new(Vec::new());
    let result = match format {
        Format::Jpeg { quality } => {
            let mut encoder = JpegEncoder::new_with_quality(&mut out, (*quality).clamp(1, 100));
            encoder
                .set_icc_profile(space.icc_v2())
                .map_err(|e| failed(e.to_string()))?;
            let buffer = ImageBuffer::<Rgb<u8>, _>::from_raw(w, h, eight()).expect("sizes match");
            DynamicImage::ImageRgb8(buffer).write_with_encoder(encoder)
        }
        Format::Png { bits: 8 } => {
            return write_png(w, h, &eight(), png::BitDepth::Eight, space)
                .map_err(|e| failed(e.to_string()));
        }
        Format::Png { bits: 16 } => {
            let bytes: Vec<u8> = sixteen().iter().flat_map(|v| v.to_be_bytes()).collect();
            return write_png(w, h, &bytes, png::BitDepth::Sixteen, space)
                .map_err(|e| failed(e.to_string()));
        }
        Format::Png { bits } => {
            return Err(
                Message::new("export-png-bits", "PNG has 8 or 16 bits, not { $bits }")
                    .with("bits", u32::from(*bits)),
            );
        }
        Format::Tiff => {
            let mut encoder = TiffEncoder::new(&mut out);
            encoder
                .set_icc_profile(space.icc_v4())
                .map_err(|e| failed(e.to_string()))?;
            let buffer =
                ImageBuffer::<Rgb<u16>, _>::from_raw(w, h, sixteen()).expect("sizes match");
            DynamicImage::ImageRgb16(buffer).write_with_encoder(encoder)
        }
    };
    result.map_err(|e| failed(e.to_string()))?;
    Ok(out.into_inner())
}

/// A PNG through `png` directly: `image`'s encoder cannot write cICP. The
/// samples are RGB, big-endian when 16-bit; compression and filter are
/// `image`'s defaults.
fn write_png(
    w: u32,
    h: u32,
    samples: &[u8],
    depth: png::BitDepth,
    space: OutputSpace,
) -> Result<Vec<u8>, png::EncodingError> {
    let mut info = png::Info::with_size(w, h);
    // No sRGB chunk: with one set, `png` would leave the profile out.
    info.icc_profile = Some(space.icc_v4().into());
    let mut out = Vec::new();
    let mut encoder = png::Encoder::with_info(&mut out, info)?;
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(depth);
    encoder.set_compression(png::Compression::Balanced);
    encoder.set_filter(png::Filter::Adaptive);
    let mut writer = encoder.write_header()?;
    // PNG third edition: cICP comes before the image data, and readers
    // that know it take it over iCCP.
    if let Some(cicp) = space.cicp() {
        writer.write_chunk(png::chunk::cICP, &cicp)?;
    }
    writer.write_image_data(samples)?;
    writer.finish()?;
    Ok(out)
}

/// Writes bytes so that `path` holds either its old content or the new one,
/// never a part: a temporary file next to it, then a rename.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), Message> {
    let name = path.file_name().ok_or_else(|| {
        Message::new("export-not-a-file", "{ $path } is not a file path").with("path", path)
    })?;
    let temp = path.with_file_name(format!(
        ".{}.helios-{}",
        name.to_string_lossy(),
        std::process::id()
    ));
    let written = std::fs::write(&temp, bytes).and_then(|()| std::fs::rename(&temp, path));
    written.map_err(|e| {
        let _ = std::fs::remove_file(&temp);
        // The cause in the user's words (a full disk, no permission…),
        // never the system's English; its technical text kept as
        // `details`, an argument the sentence does not show.
        let explained = helios_core::errors::Explained::of_error(&e);
        Message::new("export-write-failed", "cannot write { $path }: { $error }")
            .with("path", path)
            .with("error", explained.sentence())
            .with("details", explained.details)
    })
}

/// What an export wrote.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Exported {
    pub path: PathBuf,
    pub bytes: u64,
    /// Content hash of the file written.
    pub hash: ContentHash,
}

/// Renders a node's port over a region and writes it to `path`.
pub fn export(
    engine: &Engine,
    graph: &Graph,
    node: NodeId,
    port: &str,
    region: Region,
    path: &Path,
    format: &Format,
) -> Result<Exported, Message> {
    let image = engine
        .render(graph, node, port, region)
        .map_err(|e| Message::plain(e.to_string()))?;
    let bytes = encode(&image, format)?;
    write_atomic(path, &bytes)?;
    Ok(Exported {
        path: path.to_path_buf(),
        bytes: bytes.len() as u64,
        hash: ContentHash::of(&bytes),
    })
}

/// What to export: one port of one node, over a region, to a file.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Request {
    pub node: NodeId,
    pub port: String,
    pub region: Region,
    pub path: PathBuf,
    /// Read from the path's extension when absent.
    pub format: Option<Format>,
}

impl Request {
    pub fn format(&self) -> Result<Format, Message> {
        self.format
            .clone()
            .or_else(|| Format::from_path(&self.path))
            .ok_or_else(|| {
                Message::new("export-no-format", "no format for { $path }").with("path", &self.path)
            })
    }
}

/// A file was written.
#[derive(Serialize)]
pub struct Written {
    pub job: JobId,
    #[serde(flatten)]
    pub exported: Exported,
}

impl Event for Written {
    const KIND: &'static str = "helios.export.written";
}

/// Queues an export as a batch job holding its destination: two exports to
/// the same file run one after the other, exports to different files run
/// side by side. The job announces the file on the bus once written.
pub fn submit(
    scheduler: &Scheduler,
    bus: Arc<Bus>,
    engine: Arc<Engine>,
    graph: Arc<Graph>,
    request: Request,
) -> Result<JobId, Message> {
    let format = request.format()?;
    let path = request.path.clone();
    submit_with(scheduler, bus, &path, format, move || {
        engine
            .render(&graph, request.node, &request.port, request.region)
            .map_err(|e| e.to_string())
    })
}

/// [`submit`] for a caller that renders its own way, for instance from a
/// graph behind a lock it takes only once the job runs.
pub fn submit_with(
    scheduler: &Scheduler,
    bus: Arc<Bus>,
    path: &Path,
    format: Format,
    render: impl FnOnce() -> Result<Image, String> + Send + 'static,
) -> Result<JobId, Message> {
    submit_reported(scheduler, &Jobs::new(bus), None, path, format, render)
}

/// The steps of an export, as its job reports them: the render weighs
/// most.
pub const STEPS: [(&str, &str, f64); 3] = [
    ("render", "Render", 3.0),
    ("encode", "Encode", 1.0),
    ("write", "Write", 1.0),
];

/// Says the job's end when its work never ran: the scheduler dropped it,
/// cancelled before it started.
struct Unstarted(Option<(Arc<Report>, Option<OnEnd>)>);

impl Drop for Unstarted {
    fn drop(&mut self) {
        if let Some((report, ended)) = self.0.take() {
            report.cancelled();
            if let Some(ended) = ended {
                ended(End::Cancelled);
            }
        }
    }
}

/// An export's work, its steps said through `step`; cancelled before a
/// write, nothing is written.
fn run(
    stopped: &dyn Fn() -> bool,
    render: impl FnOnce(&dyn Fn() -> bool) -> Result<Image, String>,
    output: &Output,
    path: &Path,
    step: &dyn Fn(&str),
) -> Result<Exported, Message> {
    let cancelled = || Message::new("export-cancelled", "cancelled");
    if stopped() {
        return Err(cancelled());
    }
    step("render");
    let mut image = render(stopped).map_err(Message::plain)?;
    if let Some(long_edge) = output.long_edge {
        image = fit(&image, long_edge);
    }
    step("encode");
    let bytes = encode_in(&image, &output.format, output.space)?;
    // Cancelled while rendering: nothing is written.
    if stopped() {
        return Err(cancelled());
    }
    step("write");
    write_atomic(path, &bytes)?;
    Ok(Exported {
        hash: ContentHash::of(&bytes),
        bytes: bytes.len() as u64,
        path: path.to_path_buf(),
    })
}

/// An image scaled down so its longer side is at most `long_edge` pixels
/// (each pixel the mean of those it covers); a smaller one is kept as it
/// is, never enlarged.
pub fn fit(image: &Image, long_edge: u32) -> Image {
    let r = image.region();
    let longer = r.width.max(r.height);
    if long_edge == 0 || longer <= long_edge || r.is_empty() {
        return image.clone();
    }
    let scale = f64::from(long_edge) / f64::from(longer);
    let w = ((f64::from(r.width) * scale).round() as u32).max(1);
    let h = ((f64::from(r.height) * scale).round() as u32).max(1);
    let at = |v: i64| (v as f64 * scale).floor() as i64;
    image.sample_at(
        Region {
            x: at(r.x),
            y: at(r.y),
            width: w,
            height: h,
        },
        scale,
    )
}

/// How an export writes its file: its format, the colour space it is
/// encoded in, and how large it may be.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Output {
    #[serde(flatten)]
    pub format: Format,
    /// sRGB unless said otherwise.
    #[serde(default)]
    pub space: OutputSpace,
    /// The longer side at most, in pixels: a larger image is scaled down.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub long_edge: Option<u32>,
}

impl From<Format> for Output {
    fn from(format: Format) -> Self {
        Output {
            format,
            space: OutputSpace::Srgb,
            long_edge: None,
        }
    }
}

/// How an export job ended, for whoever follows it (a batch).
#[derive(Clone, Debug)]
pub enum End {
    Written(Exported),
    Failed(Message),
    Cancelled,
}

/// What a job calls once it ended.
pub type OnEnd = Box<dyn FnOnce(End) + Send>;

/// The exports' job ids in this process: `export-1`, `export-2`...
static NEXT: AtomicU64 = AtomicU64::new(1);

/// [`submit_with`] reporting to `jobs`: the export is a job people follow
/// (`helios.job.*` on the jobs' bus: started when queued, its steps, a log line,
/// its end), and [`Jobs::cancel`] with its id (`export-<n>`) cancels it,
/// queued or running. `node` is the graph node it renders, when there is
/// one: the job names it, and that node's queue lists it.
pub fn submit_reported(
    scheduler: &Scheduler,
    jobs: &Jobs,
    node: Option<&str>,
    path: &Path,
    format: Format,
    render: impl FnOnce() -> Result<Image, String> + Send + 'static,
) -> Result<JobId, Message> {
    Ok(submit_job(
        scheduler,
        jobs,
        Child::default(),
        node,
        path,
        format.into(),
        move |_: &dyn Fn() -> bool| render(),
    ))
}

/// [`submit_reported`] as a child of the job `parent` (a batch), with a
/// weight of 1 there: egui-pop's jobs model folds it under its parent.
pub fn submit_child(
    scheduler: &Scheduler,
    jobs: &Jobs,
    parent: &str,
    node: Option<&str>,
    path: &Path,
    format: Format,
    render: impl FnOnce() -> Result<Image, String> + Send + 'static,
) -> Result<JobId, Message> {
    Ok(submit_job(
        scheduler,
        jobs,
        Child {
            parent: Some(parent),
            ended: None,
        },
        node,
        path,
        format.into(),
        move |_: &dyn Fn() -> bool| render(),
    ))
}

/// The batch an export belongs to, and who hears of its end.
pub struct InBatch<'a> {
    /// The batch's job.
    pub parent: &'a str,
    /// Called once the export ended, whichever way.
    pub ended: OnEnd,
}

/// [`submit_child`] writing `output` (its space, its size), the batch
/// told of its end: what a batch counts its images by. Its `render` is
/// handed whether the export was asked to stop, for a render that waits
/// (an original fetched from another node) to give up early.
pub fn submit_counted(
    scheduler: &Scheduler,
    jobs: &Jobs,
    batch: InBatch<'_>,
    node: Option<&str>,
    path: &Path,
    output: Output,
    render: impl FnOnce(&dyn Fn() -> bool) -> Result<Image, String> + Send + 'static,
) -> JobId {
    submit_job(
        scheduler,
        jobs,
        Child {
            parent: Some(batch.parent),
            ended: Some(batch.ended),
        },
        node,
        path,
        output,
        render,
    )
}

/// The batch a job belongs to, and who hears of its end.
#[derive(Default)]
struct Child<'a> {
    parent: Option<&'a str>,
    ended: Option<OnEnd>,
}

fn submit_job(
    scheduler: &Scheduler,
    jobs: &Jobs,
    child: Child<'_>,
    node: Option<&str>,
    path: &Path,
    output: Output,
    render: impl FnOnce(&dyn Fn() -> bool) -> Result<Image, String> + Send + 'static,
) -> JobId {
    let dest = destination(path);
    scheduler.ensure_resource(&dest, 1);
    let spec = JobSpec::new(&format!("export {}", path.display()))
        .priority(Priority::Batch)
        .needs(&dest, 1);
    let path = path.to_path_buf();
    let item = path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into(),
    );
    let mut start = Start::new(
        &format!("export-{}", NEXT.fetch_add(1, Ordering::Relaxed)),
        &format!("Export {item}"),
        "export",
    )
    .total(1);
    for (id, title, weight) in STEPS {
        start = start.step(id, title, weight);
    }
    if let Some(parent) = child.parent {
        start = start.parent(parent, 1.0);
    }
    if let Some(node) = node {
        start = start.node(node);
    }
    let report = Arc::new(jobs.start(start));
    let mut unstarted = Unstarted(Some((report.clone(), child.ended)));
    let bus = jobs.bus().clone();
    let id: Arc<OnceLock<JobId>> = Arc::new(OnceLock::new());
    let job_id = id.clone();
    // Asked to stop through the jobs: the work sees it whenever it comes,
    // and the scheduler cancels the job once it has its id.
    let asked = Arc::new(AtomicBool::new(false));
    {
        let asked = asked.clone();
        let id = id.clone();
        let canceller = scheduler.canceller();
        report.on_cancel(move || {
            asked.store(true, Ordering::SeqCst);
            if let Some(job) = id.get() {
                canceller.cancel(*job);
            }
        });
    }
    let job = scheduler.submit_message(spec, move |cancel| {
        // It runs: its end is said here, not by the guard.
        let (report, ended) = unstarted.0.take().expect("the work runs once");
        let stopped = || cancel.is_cancelled() || asked.load(Ordering::SeqCst);
        let step = |s: &str| report.progress(Progress::new().done(0).item(&item).step(s));
        let outcome = run(&stopped, render, &output, &path, &step);
        match &outcome {
            Ok(exported) => {
                report.progress(Progress::new().counts(1, 1));
                report.log(format!(
                    "{}: {} bytes written",
                    exported.path.display(),
                    exported.bytes
                ));
                // Where it went: the Activity focus offers its folder.
                report.finished_result(serde_json::json!({
                    "path": exported.path,
                    "folder": exported.path.parent(),
                }));
                // A worker can start the job before `submit_message`
                // returns its id.
                let job = *job_id.wait();
                bus.publish(
                    "export",
                    None,
                    &Written {
                        job,
                        exported: exported.clone(),
                    },
                );
            }
            Err(_) if stopped() => report.cancelled(),
            Err(why) => {
                report.log(&why.english);
                report.failed(&why.english);
            }
        }
        if let Some(ended) = ended {
            ended(match &outcome {
                Ok(exported) => End::Written(exported.clone()),
                Err(_) if stopped() => End::Cancelled,
                Err(why) => End::Failed(why.clone()),
            });
        }
        outcome.map(|_| ())
    });
    let _ = id.set(job);
    job
}
