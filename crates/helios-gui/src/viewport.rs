//! The image viewport: egui-pop's generic viewport (`egui_pop::viewport`)
//! fed by Helios's engine.
//!
//! egui-pop draws: pan and zoom in physical pixels (100 % is one image
//! pixel on one screen pixel), the zoom ladder, a proxy of the whole image
//! then the exact tiles of what is visible, the GPU path, before and
//! after, the pixel readout. Helios supplies the pixels and the colour:
//!
//! - **The pixels** come from [`EngineSource`]s: the edit ("after") and
//!   the edit as it was opened ("before"), sharing one engine and its
//!   cache. An edit (a value of the store moved) shows the new graph and
//!   the viewport renders again. Once the window's GPU path is attached
//!   ([`Viewport::attach_gpu`]), the engine computes on the GPU the window
//!   draws with, and its results reach the screen as device tiles,
//!   without leaving the GPU.
//! - **The display transform** ([`HeliosDisplay`]) takes the working
//!   space (linear Rec.2020) to the encoding egui-pop draws for: the
//!   target's primaries, clamped to its range, through its transfer (in
//!   egui-pop's shader on the GPU path). sRGB clips what lies outside the
//!   sRGB gamut; a wider target (Rec.2020 with gamma 2.2, extended sRGB)
//!   keeps it. What the window wants follows the Wide-gamut preview
//!   setting ([`crate::display`]).
//! - **The view** (zoom, centre, fit) and the comparison live in the value
//!   store at `view/viewport/*`, so keys, the palette and agents move them
//!   like any value. The viewport's View signals drive them: a drag is one
//!   gesture holding them against other origins, and none of it is an
//!   undoable edit (the values are transient).
//! - **Drawn masks**: the selected mask's shapes are outlined over the
//!   image and the selected shape's handles edit it (see
//!   [`crate::masks`]).
//! - **The mask display**: the selected mask node over the image, as an
//!   overlay or in grey, rendered with the image (see
//!   [`crate::mask_display`]); it follows the selection and the edits.
//! - **Pictures**: `viewport.display` is what is on screen (the mask
//!   display included);
//!   `viewport.scene` is the float data of the view before the display
//!   transform.

use helios_controls::render::HandleKeys;
use std::sync::{Arc, Mutex, PoisonError};

use egui::Ui;
use egui_pop::core::areas::{self, AreaKind, AreaSpec};
use egui_pop::core::ui::UiPop as _;
use egui_pop::viewport::display::{
    DisplayTarget, DisplayTransform, Primaries, Stage, SurfaceFormat, Transfer,
};
use egui_pop::viewport::navigation::NavCommand;
use egui_pop::viewport::source::{Readout, TileSource};
use egui_pop::viewport::tiles::{exact_scale, scaled_size};
use egui_pop::viewport::view::{MAX_ZOOM, MIN_ZOOM};
use egui_pop::viewport::{Compare, Phase, Signal, View, ViewportState, Zoom};
use helios_core::{Engine, Graph, Image, NodeId, Region, Value};
use helios_node_core::photo_access::Rendition;
use helios_shell::commands::Origin;
use helios_values::{Change, Descriptor, GestureId, Set, Store};

use crate::engine_source::{EngineSource, GpuSlot, Shown, Stats};

/// The value paths of the view.
pub const ZOOM: &str = "view/viewport/zoom";
pub const CENTER_X: &str = "view/viewport/center_x";
pub const CENTER_Y: &str = "view/viewport/center_y";
pub const FIT: &str = "view/viewport/fit";
/// Before and after side by side.
pub const COMPARE: &str = "view/viewport/compare";
/// Where they meet, as a fraction of the view's width ("before" left).
pub const SPLIT: &str = "view/viewport/split";

/// Declares the view's values in a store.
pub fn declare(store: &mut Store) {
    // Physical screen pixels per image pixel: 100 % is one image pixel on
    // one pixel of the screen, whatever the window's scale.
    let mut zoom = Descriptor::float("zoom", MIN_ZOOM, MAX_ZOOM, 1.0);
    zoom.unit = Some("%".into());
    zoom.display_scale = 100.0;
    zoom.precision = 1;
    // Where one looks is not an edit: never undone, never saved.
    store.declare(ZOOM, zoom.transient());
    store.declare(
        CENTER_X,
        Descriptor::float("centre x", -1e6, 1e6, 0.0).transient(),
    );
    store.declare(
        CENTER_Y,
        Descriptor::float("centre y", -1e6, 1e6, 0.0).transient(),
    );
    store.declare(FIT, Descriptor::bool("fit to the view", true).transient());
    store.declare(
        COMPARE,
        Descriptor::bool("before and after", false).transient(),
    );
    store.declare(
        SPLIT,
        Descriptor::float("before and after split", 0.0, 1.0, 0.5).transient(),
    );
}

/// Working space (linear Rec.2020) to sRGB primaries, by rows.
pub fn display_matrix() -> [[f32; 3]; 3] {
    working_to(Primaries::Srgb)
}

/// Working space (linear Rec.2020) to `primaries`, by rows: Helios's
/// own matrices for sRGB and Rec.2020, egui-pop's (from the
/// chromaticities) for the others.
pub fn working_to(primaries: Primaries) -> [[f32; 3]; 3] {
    use helios_photo::color;
    let to_xyz = match primaries {
        Primaries::Srgb => color::SRGB_TO_XYZ,
        Primaries::Bt2020 => color::REC2020_TO_XYZ,
        other => other.to_xyz(),
    };
    let m = color::mul(
        &color::inverse(&to_xyz).expect("invertible primaries"),
        &color::REC2020_TO_XYZ,
    );
    m.map(|row| [row[0] as f32, row[1] as f32, row[2] as f32])
}

/// The arithmetic of the display transform for a target taken as it is
/// (no fallback): the working space to the target's primaries, clamped
/// to the target's range (`[0, 1]` for SDR, negatives and headroom kept
/// by the extended transfers), encoded with its transfer.
pub fn display_stage(target: &DisplayTarget) -> Stage {
    Stage {
        matrix: working_to(target.primaries),
        clamp: target.range(),
        transfer: target.transfer,
        white_nits: target.sdr_white_nits,
    }
}

/// Helios's display transform: egui-pop gives it the target the window
/// draws for, and it encodes for that target, so a target wider than sRGB
/// is no longer clipped to sRGB. A target egui-pop cannot draw falls back
/// to sRGB there ([`DisplayTarget::effective`]).
#[derive(Clone, Copy, Debug, Default)]
pub struct HeliosDisplay;

impl DisplayTransform for HeliosDisplay {
    fn stage(&self, target: &DisplayTarget) -> Stage {
        display_stage(&target.effective())
    }
}

/// Helios's display transform, for egui-pop's viewport.
pub fn display_transform() -> HeliosDisplay {
    HeliosDisplay
}

/// Rec.2020 primaries with a 2.2 power, SDR, on 10 bits: the encoding a
/// wide-gamut preview asks the compositor for (what Wayland's
/// colour-management protocol names `bt2020` and `gamma22`).
pub fn rec2020_gamma22() -> DisplayTarget {
    DisplayTarget {
        primaries: Primaries::Bt2020,
        transfer: Transfer::Gamma22,
        surface_format: SurfaceFormat::Rgb10a2Unorm,
        ..DisplayTarget::srgb()
    }
}

/// The display transform on the CPU for a target as it is: encoded
/// floats (0..1 for SDR, beyond for the extended transfers).
pub fn display_for(target: &DisplayTarget, rgb: [f32; 3]) -> [f32; 3] {
    display_stage(target).encode(rgb)
}

/// The display transform on the CPU, for an sRGB display: for tests and
/// for pictures of the scene.
pub fn display(rgb: [f32; 3]) -> [u8; 3] {
    display_stage(&DisplayTarget::srgb()).encode_8bit(rgb)
}

fn float(store: &Store, path: &str) -> f64 {
    store
        .get(path)
        .and_then(|e| e.value.as_f64())
        .unwrap_or(0.0)
}

fn flag(store: &Store, path: &str, default: bool) -> bool {
    store
        .get(path)
        .and_then(|e| e.value.as_bool())
        .unwrap_or(default)
}

/// The view the store holds.
pub fn view_of(store: &Store) -> View {
    if flag(store, FIT, true) {
        View::fit()
    } else {
        View::at(
            float(store, ZOOM),
            [float(store, CENTER_X), float(store, CENTER_Y)],
        )
    }
}

/// The comparison the store holds.
pub fn compare_of(store: &Store) -> Compare {
    if flag(store, COMPARE, false) {
        Compare::Split(float(store, SPLIT) as f32)
    } else {
        Compare::Off
    }
}

/// Refuses to edit a locked shape: its handles, its path's points.
/// What the keyboard asked of a focused handle this frame
/// ([`Viewport::declare_areas`]).
enum Asked {
    /// A case's handle (or a plugin tool's).
    Tool(crate::masks::Keyed, HandleKeys),
    /// A path's handle.
    Path(crate::masks::PathKeyed, HandleKeys),
    /// Delete on a path's corner: removes its point.
    Remove(crate::masks::PathKeyed),
}

fn unlocked(store: &Store, node: &str) -> Result<(), String> {
    if crate::mask_tree::is_locked(store, node) {
        return Err(format!("`{node}` is locked"));
    }
    Ok(())
}

fn write(store: &mut Store, path: &str, value: Value, gesture: Option<GestureId>) {
    let mut set = Set::new(path, Change::To(value), Origin::User);
    set.gesture = gesture;
    // Refused only while another origin's gesture holds it: that one wins.
    let _ = store.set(set);
}

/// Writes a view into the store: fit, or a zoom and a centre.
pub fn write_view(store: &mut Store, view: &View, gesture: Option<GestureId>) {
    match view.zoom {
        Zoom::Fit => write(store, FIT, Value::Bool(true), gesture),
        Zoom::Px(z) => {
            write(store, ZOOM, Value::Float(z), gesture);
            write(store, CENTER_X, Value::Float(view.center[0]), gesture);
            write(store, CENTER_Y, Value::Float(view.center[1]), gesture);
            write(store, FIT, Value::Bool(false), gesture);
        }
    }
}

/// The source node holding the camera's JPEG, the "before" of a compare
/// with it.
pub const CAMERA_JPEG: &str = "camera-jpeg";

/// `image` (four channels) scaled to `extent`, nearest pixel: the camera's
/// JPEG laid over the render it is compared with. Another channel count
/// is padded with opaque alpha.
fn scaled_to(image: &Image, extent: Region) -> Image {
    let from = image.region();
    let channels = image.channels();
    if from.width == 0 || from.height == 0 || extent.width == 0 || extent.height == 0 {
        return Image::from_fn(extent, 4, |_, _, c| if c == 3 { 1.0 } else { 0.0 });
    }
    let (sx, sy) = (
        f64::from(from.width) / f64::from(extent.width),
        f64::from(from.height) / f64::from(extent.height),
    );
    Image::from_fn(extent, 4, |x, y, c| {
        let px = ((x - extent.x) as f64 + 0.5) * sx;
        let py = ((y - extent.y) as f64 + 0.5) * sy;
        let px = from.x + (px as i64).min(i64::from(from.width) - 1);
        let py = from.y + (py as i64).min(i64::from(from.height) - 1);
        let pixel = image.pixel(px, py);
        match pixel.get(c as usize) {
            Some(v) if c < channels.min(4) => *v,
            _ if c == 3 => 1.0,
            // A grey picture: its one channel in each colour.
            _ => pixel[0],
        }
    })
}

/// The image's id as egui-pop's canvas in use (`egui_pop::core::canvas`).
pub const CANVAS: &str = "helios.viewport.canvas";

/// What the zoom commands ask for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ZoomTo {
    Fit,
    /// The view filled, the image centred, its longer side cropped.
    Fill,
    /// 100 %: one image pixel per physical screen pixel.
    Actual,
    /// One step up the zoom ladder.
    In,
    /// One step down.
    Out,
}

/// The graph shown, kept in step with the value store.
struct Edited {
    graph: Graph,
    node: NodeId,
    port: String,
}

/// The viewport panel: egui-pop's widget and its state, the sources of
/// "after" (the edit) and "before" (the edit as it was opened).
pub struct Viewport {
    engine: Arc<Engine>,
    state: ViewportState,
    after: EngineSource,
    before: EngineSource,
    /// What "before" shows when it is not the camera's JPEG: the edit as
    /// it was opened.
    opened: Option<Shown>,
    /// The file whose embedded JPEG "before" shows, when comparing with
    /// the camera's JPEG ([`crate::calibrate::LOOK_COMPARE`]).
    camera_jpeg: Option<std::path::PathBuf>,
    edited: Option<Edited>,
    /// The drag under way, a gesture of the store.
    gesture: Option<GestureId>,
    /// The values under the pointer, once they arrived.
    readout: Option<Readout>,
    /// Editing the drawn masks: drags, hooks, what was drawn.
    masks: crate::masks::Masks,
    /// The plugins' tools over the image: drags, what was drawn.
    plugin_tools: crate::plugin_tools::PluginTools,
    /// What the viewport's window wants to be drawn in.
    wanted: DisplayTarget,
    /// The mask shown over the image, when the mask display is on and
    /// the selected module has a mask.
    layer: Option<crate::mask_display::Layer>,
    /// The GPU the engine computes on, once attached; the sources hand
    /// what it renders as device tiles.
    gpu: GpuSlot,
    /// The pointer asked to leave the view (the darktable profile's
    /// double click on the image), not yet acted on.
    leave: bool,
    /// An image being opened: drawn from its large thumbnail until its
    /// render lands.
    stand_in: Option<StandIn>,
    /// What the image being opened waits on, drawn over its stand-in
    /// ([`Viewport::set_notice`]): its original fetched from another
    /// node, or that node offline.
    notice: Option<Notice>,
    /// The library's photo being opened (hex id), whose renditions still
    /// asked of the photo-access layer the loader follows
    /// ([`crate::renditions`]).
    photo: Option<String>,
    /// The rendition its source is ([`Viewport::set_source`]): the photo
    /// developed, or a raw's embedded preview drawn while it is
    /// ([`Viewport::set_first_paint`]).
    drawn: Rendition,
    /// The photo operation shown over the image: being written past its
    /// delay, or failed ([`Viewport::set_operation`]).
    operation: Option<Operation>,
    pub stats: Arc<Stats>,
}

/// A photo operation shown over the image ([`crate::photo_ops`]): egui-pop's
/// pip, named by its words (tooltip and accessible name).
#[derive(Clone, Debug, PartialEq)]
pub struct Operation {
    /// Failed (the danger pip) rather than being written (busy).
    pub failed: bool,
    /// The operation and where it writes, or why it failed.
    pub words: String,
}

/// The id of the pip drawn while the open photo's operation is written
/// or after it failed (`egui_pop::core::indicator::drawn`).
pub const OPERATION_ID: &str = "viewport.operation";

/// A state of the image being opened, drawn over its large thumbnail as
/// an icon of the registry, its words (`name`) its accessible name and
/// tooltip: never a popup.
#[derive(Clone, Debug, PartialEq)]
pub struct Notice {
    /// An icon of egui-pop's registry (`phosphor:cloud-slash`).
    pub icon: &'static str,
    /// What it says, in words: "Fetching from cloudy… 42%".
    pub name: String,
    /// How far the work is, drawn as a bar under the icon; none: no bar.
    pub fraction: Option<f32>,
    /// The thumbnail behind it greyed (the photo cannot be opened now).
    pub greyed: bool,
}

/// The name the viewport's notice is reached by (its icon's rect).
pub const NOTICE_TARGET: &str = "viewport.notice";

/// The id of the loader drawn while a sharper picture of the photo being
/// opened is on its way (`egui_pop::core::indicator::drawn`).
pub const LOADER_ID: &str = "viewport.loader";

/// The large thumbnail (the cache's 1024 px entry) drawn for an image
/// being opened, scaled to fit, until the render of what the viewport
/// shows is complete: the loupe's first frame, with no blank one.
struct StandIn {
    /// The thumbnail, once it arrived.
    texture: Option<egui::TextureHandle>,
    /// The image was given to the viewport since ([`Viewport::set_source`]):
    /// its render, once complete, replaces the thumbnail.
    sourced: bool,
}

impl Default for Viewport {
    /// A viewport on an engine of its own ([`engine`]).
    fn default() -> Self {
        Viewport::on_engine(engine())
    }
}

/// A viewport engine with the RAM tier's budget, its default until the
/// desktop applies its settings ([`crate::caches::apply_settings`]). The
/// shell makes one per process (its core) and hands it to each window's
/// viewport ([`Viewport::on_engine`]), so windows share its render cache.
pub fn engine() -> Arc<Engine> {
    let budget = helios_cache::Service::global()
        .budget(helios_cache::Tier::Ram)
        .map(|b| b as usize);
    Arc::new(Engine::with_budget(crate::bus(), budget))
}

impl Viewport {
    /// A viewport rendering on `engine`, which other viewports may share:
    /// one engine per process, one viewport per window (see the shell's
    /// `Core` and `Focus`).
    pub fn on_engine(engine: Arc<Engine>) -> Self {
        let mut state = ViewportState::new();
        state.set_display_transform(Arc::new(HeliosDisplay));
        let stats = Arc::<Stats>::default();
        let gpu = GpuSlot::default();
        let after = EngineSource::on_gpu(
            "helios-viewport",
            engine.clone(),
            state.sink(),
            stats.clone(),
            gpu.clone(),
        );
        let before = EngineSource::on_gpu(
            "helios-viewport-before",
            engine.clone(),
            state.before_sink(),
            stats.clone(),
            gpu.clone(),
        );
        Viewport {
            engine,
            state,
            after,
            before,
            opened: None,
            camera_jpeg: None,
            edited: None,
            gesture: None,
            readout: None,
            masks: crate::masks::Masks::default(),
            plugin_tools: crate::plugin_tools::PluginTools::default(),
            wanted: DisplayTarget::srgb(),
            layer: None,
            gpu,
            leave: false,
            stand_in: None,
            notice: None,
            photo: None,
            drawn: Rendition::Original,
            operation: None,
            stats,
        }
    }
    /// Shows a node's output; the store mirrors its parameters
    /// (`helios_values::bind_node`) and [`Viewport::sync`] follows them.
    /// The output as it is now is the "before" of a comparison.
    pub fn set_source(&mut self, graph: Graph, node: NodeId, port: &str) -> Result<(), String> {
        let shown = Shown::new(Arc::new(graph.clone()), node, port)?
            .ok_or("the node has no source feeding it")?;
        // Another image: its mask is found again at the next frame.
        self.layer = None;
        self.after.show(Some(shown.clone()));
        self.before.show(Some(shown.clone()));
        self.opened = Some(shown);
        self.camera_jpeg = None;
        if let Some(s) = &mut self.stand_in {
            s.sourced = true;
        }
        self.notice = None;
        self.drawn = Rendition::Original;
        self.edited = Some(Edited {
            graph,
            node,
            port: port.into(),
        });
        Ok(())
    }

    /// Shows the graph as it is now (after a node was added), with the
    /// mask shown over it.
    fn reshow(&mut self) {
        let Some(e) = &self.edited else { return };
        match Shown::new(Arc::new(e.graph.clone()), e.node, &e.port) {
            Ok(shown) => self
                .after
                .show(shown.map(|s| s.with_mask(self.layer.clone()))),
            Err(e) => log::warn!("viewport: {e}"),
        }
    }

    /// The mask shown over the image, if any.
    pub fn mask_layer(&self) -> Option<&crate::mask_display::Layer> {
        self.layer.as_ref()
    }

    /// Follows the mask display: the mode the store holds, the node the
    /// selection shows (found again in the graph as it is now, so it
    /// follows edits, undo and the selection), the theme's style. A
    /// change shows the image again with it; the same layer costs nothing.
    pub fn follow_mask_display(&mut self, store: &Store, style: crate::mask_display::Style) {
        use crate::mask_display::{self as display, Layer, Mode};
        let mode = display::mode(store);
        let wanted = match (&self.edited, mode) {
            (Some(e), Mode::Overlay | Mode::Grey) => {
                display::target(&e.graph, store).map(|target| Layer {
                    mode,
                    target,
                    style,
                })
            }
            _ => None,
        };
        if wanted != self.layer {
            self.layer = wanted;
            self.reshow();
        }
    }

    /// The mask editing: what was drawn last frame.
    pub fn masks(&self) -> &crate::masks::Masks {
        &self.masks
    }

    /// The plugins' tools over the image: what was drawn last frame.
    pub fn plugin_tools(&self) -> &crate::plugin_tools::PluginTools {
        &self.plugin_tools
    }

    /// The part of the image in view, in image pixels (the whole image
    /// before the first frame).
    fn visible(&self) -> Option<[f64; 4]> {
        let [w, h] = self.after.size()?;
        let (w, h) = (f64::from(w), f64::from(h));
        let v = self
            .state
            .mapping()
            .and_then(|m| m.visible())
            .unwrap_or([0.0, 0.0, w, h]);
        let v = [v[0].max(0.0), v[1].max(0.0), v[2].min(w), v[3].min(h)];
        Some(if v[2] > v[0] && v[3] > v[1] {
            v
        } else {
            [0.0, 0.0, w, h]
        })
    }

    /// Adds a member to the mask edited (a shape, or a parametric member
    /// reading the masked module's input), wired into a free port of its
    /// `mask_combine`, its parameters bound to the store; selects it.
    fn add_shape(
        &mut self,
        store: &mut Store,
        module: &str,
        params: &helios_core::Params,
    ) -> Result<String, String> {
        let e = self.edited.as_mut().ok_or("no image is open")?;
        let mask = crate::masks::current_mask(&e.graph, store)
            .ok_or("the image's network has no mask to draw in (a mask_combine node)")?;
        let net = crate::mask_tree::network(&e.graph, store, Some(&mask));
        let input = crate::mask_tree::blend_input(&e.graph, &net);
        let (id, name) = crate::masks::add_member(&mut e.graph, &mask, module, params, input)?;
        helios_values::bind_node(store, &e.graph, id)?;
        self.reshow();
        if crate::masks::KINDS.iter().any(|(_, m)| *m == module) {
            crate::masks::select(store, &name);
        } else {
            write(store, crate::masks::SHAPE, Value::Text(String::new()), None);
            write(
                store,
                crate::params::SELECTION,
                Value::Text(name.clone()),
                None,
            );
        }
        Ok(name)
    }

    /// The graph brought up to the store, and the mask network a member
    /// belongs to (the selected one's without one).
    fn mask_network(
        &mut self,
        store: &mut Store,
        member: Option<&str>,
    ) -> Result<crate::mask_tree::Network, String> {
        let e = self.edited.as_mut().ok_or("no image is open")?;
        helios_values::sync(store, &mut e.graph)?;
        Ok(crate::mask_tree::network(&e.graph, store, member))
    }

    /// After the network was rewired: the groups' values declared again
    /// as the graph holds them (no undo step), the image rendered again.
    fn rewired(&mut self, store: &mut Store, groups: &[NodeId]) -> Result<(), String> {
        let e = self.edited.as_ref().ok_or("no image is open")?;
        for g in groups {
            helios_values::bind_node(store, &e.graph, *g)?;
        }
        self.reshow();
        Ok(())
    }

    /// Runs a command on a member of the mask (the `Member*` commands of
    /// [`crate::masks::Command`]).
    fn member(
        &mut self,
        command: crate::masks::Command,
        origin: &Origin,
        store: &mut Store,
    ) -> Result<serde_json::Value, String> {
        use crate::mask_tree as tree;
        use crate::masks::Command;
        use serde_json::json;
        let named = match &command {
            Command::MemberMove { member, .. }
            | Command::MemberDelete { member, .. }
            | Command::MemberInvert { member }
            | Command::MemberOpacity { member, .. }
            | Command::MemberRename { member, .. }
            | Command::MemberLock { member, .. } => member.clone(),
            _ => return Err("not a member command".into()),
        };
        let net = self.mask_network(store, named.as_deref())?;
        let member = tree::member_or_selected(&net, store, named.as_deref())?;
        let shape = match store.get(crate::masks::SHAPE).map(|e| &e.value) {
            Some(Value::Text(t)) => t.clone(),
            _ => String::new(),
        };
        match command {
            Command::MemberMove { group, index, .. } => {
                let item = net.member(&member)?;
                let group = group
                    .or_else(|| item.group.clone())
                    .ok_or("the module's mask stays the root")?;
                let e = self.edited.as_mut().ok_or("no image is open")?;
                let groups = tree::move_member(
                    &mut e.graph,
                    &net,
                    &member,
                    &group,
                    index.unwrap_or(usize::MAX),
                )?;
                self.rewired(store, &groups)?;
                if shape == member {
                    write(store, crate::masks::MASK, Value::Text(group.clone()), None);
                }
                Ok(json!({ "member": member, "group": group }))
            }
            Command::MemberDelete { .. } => {
                let parent = net
                    .member(&member)?
                    .group
                    .clone()
                    .ok_or("the module's mask cannot be deleted from its tree")?;
                let e = self.edited.as_mut().ok_or("no image is open")?;
                let group = tree::remove_member(&mut e.graph, &net, &member)?;
                self.rewired(store, &[group])?;
                let selection = tree::selected(&net, store);
                if selection.is_some_and(|s| net.is_within(&s, &member)) {
                    tree::select(store, &net, &parent);
                }
                Ok(json!({ "member": member }))
            }
            Command::MemberInvert { .. } => {
                let on = tree::toggle_invert(store, &net, &member, origin)?;
                Ok(json!({ "member": member, "inverted": on }))
            }
            Command::MemberOpacity { opacity, .. } => {
                let to = tree::set_opacity(store, &net, &member, opacity, origin)?;
                Ok(json!({ "member": member, "opacity": to }))
            }
            Command::MemberRename { label, .. } => {
                tree::rename(store, &net, &member, &label, origin)?;
                Ok(json!({ "member": member, "label": label.trim() }))
            }
            Command::MemberLock { locked, .. } => {
                let on = tree::set_locked(store, &net, &member, locked, origin)?;
                Ok(json!({ "member": member, "locked": on }))
            }
            _ => unreachable!("matched above"),
        }
    }

    /// Writes some of a node's parameters as one undo step.
    fn write_step(
        store: &mut Store,
        label: &str,
        origin: &Origin,
        node: &str,
        writes: Vec<(String, Value)>,
    ) -> Result<(), String> {
        let g = store.begin_group(origin.clone(), label);
        let mut out = Ok(());
        for (param, value) in writes {
            let path = helios_values::node_path(node, &param);
            if let Err(e) = store.set(Set::new(&path, Change::To(value), origin.clone()).gesture(g))
            {
                out = Err(e.to_string());
                break;
            }
        }
        store.end(g);
        out
    }

    /// A shape of the mask edited, as the store holds it now: `name`, or
    /// the selected one.
    fn shape(&self, store: &Store, name: Option<&str>) -> Result<crate::masks::Member, String> {
        let selected = match name {
            Some(n) => n.to_string(),
            None => match store.get(crate::masks::SHAPE).map(|e| &e.value) {
                Some(Value::Text(t)) if !t.is_empty() => t.clone(),
                _ => return Err("no shape is selected".into()),
            },
        };
        let e = self.edited.as_ref().ok_or("no image is open")?;
        let mask = crate::masks::current_mask(&e.graph, store).ok_or("the image has no mask")?;
        crate::masks::members(&e.graph, store, &mask)
            .into_iter()
            .find(|m| m.node == selected)
            .ok_or_else(|| format!("`{selected}` is not a shape of the mask `{mask}`"))
    }

    /// The selected shape, a path.
    fn path(&self, store: &Store) -> Result<crate::masks::Member, String> {
        let m = self.shape(store, None)?;
        if m.module == "mask_path" {
            Ok(m)
        } else {
            Err(format!("`{}` is not a path", m.node))
        }
    }

    /// Runs a mask command (see [`crate::masks::Command`]).
    pub fn mask(
        &mut self,
        command: crate::masks::Command,
        origin: Origin,
        store: &mut Store,
    ) -> Result<serde_json::Value, String> {
        use crate::masks::{self as masks, Command};
        use serde_json::json;
        let stop = |store: &mut Store| {
            write(store, masks::TOOL, Value::Choice("none".into()), None);
            write(store, masks::DRAFT, Value::List(Vec::new()), None);
        };
        match command {
            Command::Select { mask, shape, point } => {
                if let Some(mask) = mask {
                    let e = self.edited.as_ref().ok_or("no image is open")?;
                    if e.graph.find(&mask).is_none() {
                        return Err(format!("no mask `{mask}`"));
                    }
                    write(store, masks::MASK, Value::Text(mask), None);
                }
                if let Some(shape) = shape {
                    if !shape.is_empty() {
                        self.shape(store, Some(&shape))?;
                    }
                    masks::select(store, &shape);
                }
                if let Some(p) = point {
                    write(store, masks::POINT, Value::Int(p), None);
                }
                Ok(json!({}))
            }
            Command::Add { kind, params, .. } if kind == "parametric" => {
                let name = self.add_shape(store, "mask_parametric", &params)?;
                Ok(json!({ "member": name }))
            }
            Command::Add {
                kind,
                params,
                corners,
            } => {
                let module =
                    masks::module_of(&kind).ok_or_else(|| format!("no shape kind `{kind}`"))?;
                let mut p = if module == "mask_path" {
                    if corners.is_empty() {
                        write(store, masks::DRAFT, Value::List(Vec::new()), None);
                        write(store, masks::TOOL, Value::Choice("path".into()), None);
                        return Ok(json!({ "tool": "path" }));
                    }
                    if corners.len() < 3 {
                        return Err("a path needs three points at least".into());
                    }
                    masks::path_params(&corners)
                } else {
                    masks::placed_shape(module, self.visible().ok_or("no image is open")?)
                };
                for (k, v) in params.iter() {
                    p.set(k, v.clone());
                }
                let name = self.add_shape(store, module, &p)?;
                Ok(json!({ "shape": name }))
            }
            Command::Close => {
                if masks::tool(store) != "path" {
                    return Err("no path is being drawn".into());
                }
                let corners = masks::draft(store);
                if corners.len() < 3 {
                    return Err("a path needs three points at least".into());
                }
                let name = self.add_shape(store, "mask_path", &masks::path_params(&corners))?;
                stop(store);
                Ok(json!({ "shape": name }))
            }
            Command::Cancel => {
                stop(store);
                Ok(json!({}))
            }
            Command::PointAdd { at } => {
                let m = self.path(store)?;
                unlocked(store, &m.node)?;
                let (points, n) = masks::inserted(&m.params, at)?;
                let label = format!("add a point to {}", m.node);
                Self::write_step(
                    store,
                    &label,
                    &origin,
                    &m.node,
                    vec![("points".into(), points)],
                )?;
                write(store, masks::POINT, Value::Int(n as i64), None);
                Ok(json!({ "point": n }))
            }
            Command::PointRemove { point } => {
                let m = self.path(store)?;
                unlocked(store, &m.node)?;
                let n = point
                    .or_else(|| masks::point(store))
                    .ok_or("no path point is selected")?;
                let points = masks::removed(&m.params, n)?;
                let label = format!("remove a point of {}", m.node);
                Self::write_step(
                    store,
                    &label,
                    &origin,
                    &m.node,
                    vec![("points".into(), points)],
                )?;
                write(store, masks::POINT, Value::Int(-1), None);
                Ok(json!({}))
            }
            Command::PointSmooth { point, smooth } => {
                let m = self.path(store)?;
                unlocked(store, &m.node)?;
                let n = point
                    .or_else(|| masks::point(store))
                    .ok_or("no path point is selected")?;
                let points = masks::smoothed(&m.params, n, smooth)?;
                let what = if smooth { "smooth" } else { "sharpen" };
                let label = format!("{what} a point of {}", m.node);
                Self::write_step(
                    store,
                    &label,
                    &origin,
                    &m.node,
                    vec![("points".into(), points)],
                )?;
                Ok(json!({}))
            }
            Command::Move { shape, handle, to } => {
                let m = self.shape(store, shape.as_deref())?;
                unlocked(store, &m.node)?;
                // A case's handle: the drag its pointer makes, at once.
                if let Some(g) = helios_rack::tools::of_module(&m.module) {
                    let d = helios_rack::tools::Drag::begin(
                        store,
                        &g,
                        &m.node,
                        &handle,
                        m.params.clone(),
                        origin.clone(),
                    )
                    .ok_or_else(|| format!("no handle `{handle}` on `{}`", m.module))?;
                    if let Err(e) = d.update(store, to) {
                        d.cancel(store);
                        return Err(e);
                    }
                    let steps = crate::controls::steps()
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    let kept = d.commit(store, crate::controls::registry(), &steps);
                    return Ok(json!({ "vetoed": !kept }));
                }
                let writes = masks::drag_writes(&m.module, &handle, &m.params, to)?;
                let label = format!("drag {} {}", m.node, handle.split('.').next().unwrap_or(""));
                Self::write_step(store, &label, &origin, &m.node, writes)?;
                Ok(json!({}))
            }
            Command::Paste { clip } => {
                let clip = crate::clipboard::mask::Clip::from_json(&clip)?;
                let [w, h] = self.image_size().ok_or("no image is open")?;
                let (shapes, lost) = clip.scaled_to([f64::from(w), f64::from(h)]);
                let mut added = Vec::new();
                for s in shapes {
                    added.push(self.add_shape(store, &s.module, &s.params)?);
                }
                Ok(json!({ "shapes": added, "lost": lost }))
            }
            member => self.member(member, &origin, store),
        }
    }

    /// Brings the shown graph up to the store's node values; a change
    /// renders again.
    pub fn sync(&mut self, store: &mut Store) {
        let Some(e) = &mut self.edited else { return };
        match helios_values::sync(store, &mut e.graph) {
            Ok(0) => {}
            Ok(_) => self.reshow(),
            Err(e) => log::warn!("viewport: {e}"),
        }
        self.follow_camera_jpeg(store);
    }

    /// Follows the compare with the camera's JPEG: asked for, "before"
    /// shows the open photo's embedded JPEG; no longer, the edit as it was
    /// opened again. A file without one turns the compare off and says why
    /// ([`crate::calibrate::LOOK_COMPARE_MISSING`]).
    fn follow_camera_jpeg(&mut self, store: &mut Store) {
        use crate::calibrate;
        let wanted = if calibrate::is_comparing(store) {
            calibrate::compared_path(store)
        } else {
            None
        };
        if wanted == self.camera_jpeg {
            return;
        }
        self.camera_jpeg = None;
        let Some(path) = wanted else {
            self.before.show(self.opened.clone());
            return;
        };
        match calibrate::camera_jpeg(&path) {
            Ok(image) => match self.show_camera_jpeg(&image) {
                Ok(()) => self.camera_jpeg = Some(path),
                Err(e) => {
                    eprintln!("helios-gui: viewport: the camera's JPEG: {e}");
                    calibrate::write_compare(store, false, "");
                }
            },
            Err(why) => calibrate::write_compare(store, false, why),
        }
    }

    /// Shows `jpeg` (the camera's embedded JPEG, in the working space) as
    /// "before", scaled to the image shown so the split lines them up.
    ///
    /// # Errors
    /// No image is shown.
    pub fn show_camera_jpeg(&mut self, jpeg: &Image) -> Result<(), String> {
        let extent = self
            .opened
            .as_ref()
            .map(|s| s.extent)
            .ok_or("no image is shown")?;
        let mut graph = Graph::new();
        let node = graph.add_source(CAMERA_JPEG, scaled_to(jpeg, extent));
        let shown = Shown::new(Arc::new(graph), node, helios_core::graph::SOURCE_PORT)?
            .ok_or("the camera's JPEG has no pixels")?;
        self.before.show(Some(shown));
        Ok(())
    }

    /// What "before" shows: the edit as it was opened, or the camera's
    /// JPEG ([`CAMERA_JPEG`]) when comparing with it.
    pub fn before_shown(&self) -> Option<Shown> {
        self.before.shown()
    }

    /// Computes on `gpu`, the process's device the window draws with:
    /// the engine accelerates on it from the next render, and the tiles it
    /// renders there are handed to the viewport on the device. Once in the
    /// viewport's life; false when it had a GPU already.
    pub fn attach_gpu(&self, gpu: Arc<helios_gpu::Gpu>) -> bool {
        if self.gpu.get().is_some() {
            return false;
        }
        self.engine.attach_accelerator(gpu.clone());
        self.gpu.set(gpu).is_ok()
    }

    /// The size of the image shown, in pixels.
    /// The engine the viewport renders with; its bus says what it did
    /// (a GPU fallback, a GPU lost).
    pub fn engine(&self) -> &Arc<Engine> {
        &self.engine
    }

    /// What "after" shows: the graph, its node and port, the extent.
    pub fn shown(&self) -> Option<Shown> {
        self.after.shown()
    }

    /// An image is being opened: its large thumbnail, once given
    /// ([`Viewport::set_stand_in`]), is drawn until its render is
    /// complete. `false` forgets it (the opening failed).
    pub fn await_stand_in(&mut self, on: bool) {
        self.stand_in = on.then_some(StandIn {
            texture: None,
            sourced: false,
        });
        self.notice = None;
    }

    /// What the image being opened waits on, over its stand-in; `None`
    /// takes it away. Given an image ([`Viewport::set_source`]) or another
    /// opening ([`Viewport::await_stand_in`]), it goes.
    pub fn set_notice(&mut self, notice: Option<Notice>) {
        self.notice = notice;
    }

    /// The library's photo being opened (its hex id; none: a file opened
    /// on its own): while a sharper rendition of it than the one drawn is
    /// asked of the photo-access layer, its loader shows.
    pub fn set_photo(&mut self, photo: Option<&str>) {
        self.photo = photo.map(str::to_string);
    }

    /// The source given last ([`Viewport::set_source`]) is a raw's
    /// embedded preview, drawn while the raw is developed: a sharper
    /// picture of it pending, its loader shows ([`crate::renditions`]).
    pub fn set_first_paint(&mut self) {
        self.drawn = Rendition::Preview;
    }

    /// The library's photo shown (its hex id), if any.
    pub fn photo(&self) -> Option<&str> {
        self.photo.as_deref()
    }

    /// The photo operation shown over the image (`None`: none).
    pub fn set_operation(&mut self, operation: Option<Operation>) {
        self.operation = operation;
    }

    /// The notice drawn over the image being opened, if any.
    pub fn notice(&self) -> Option<&Notice> {
        self.notice.as_ref()
    }

    /// Whether an image being opened is not shown yet: selected, its
    /// network not given ([`Viewport::set_source`]).
    pub fn opening(&self) -> bool {
        self.stand_in.as_ref().is_some_and(|s| !s.sourced)
    }

    /// Whether an image being opened still waits for its large thumbnail.
    pub fn wants_stand_in(&self) -> bool {
        self.stand_in.as_ref().is_some_and(|s| s.texture.is_none())
    }

    /// The large thumbnail of the image being opened, drawn until its
    /// render is complete.
    pub fn set_stand_in(&mut self, texture: egui::TextureHandle) {
        if let Some(s) = &mut self.stand_in {
            s.texture = Some(texture);
        }
    }

    /// The size of the large thumbnail drawn for the image being opened,
    /// while it is.
    pub fn stand_in(&self) -> Option<[usize; 2]> {
        self.stand_in
            .as_ref()?
            .texture
            .as_ref()
            .map(egui::TextureHandle::size)
    }

    /// The part of the image (in the scaled image's pixels) and the scale
    /// the render of what "after" shows last asked for.
    pub fn rendered(&self) -> Option<(Region, f64)> {
        self.stats.rendered(self.shown()?.graph.id())
    }

    pub fn image_size(&self) -> Option<[u32; 2]> {
        self.after.size()
    }

    /// The graph shown, to bind its nodes to a store.
    pub fn graph(&self) -> Option<&Graph> {
        self.edited.as_ref().map(|e| &e.graph)
    }

    /// Changes the graph shown (a decision answered) and, when that went
    /// well, renders it again; `None` when no image is open.
    pub fn edit_graph<T>(
        &mut self,
        f: impl FnOnce(&mut Graph) -> Result<T, String>,
    ) -> Option<Result<T, String>> {
        let e = self.edited.as_mut()?;
        let done = f(&mut e.graph);
        if done.is_ok() {
            self.reshow();
        }
        Some(done)
    }

    /// Turns the image shown, and the "before" of a comparison, by giving
    /// their orientation steps the EXIF tag `to` (the file's orientation
    /// with the library's turns, `docs/design/library.md` L9): rendered
    /// again, nothing decoded. Whether anything changed; nothing does
    /// without an image open.
    pub fn set_orientation(&mut self, to: u8) -> bool {
        let Some(e) = &mut self.edited else {
            return false;
        };
        let changed = crate::templates::set_orientation(&mut e.graph, to).unwrap_or_else(|e| {
            log::warn!("viewport: {e}");
            false
        });
        if changed {
            self.reshow();
        }
        if let Some(opened) = &self.opened {
            let mut graph = (*opened.graph).clone();
            if crate::templates::set_orientation(&mut graph, to).unwrap_or(false)
                && let Ok(Some(shown)) = Shown::new(Arc::new(graph), opened.node, &opened.port)
            {
                self.opened = Some(shown);
                if self.camera_jpeg.is_none() {
                    self.before.show(self.opened.clone());
                }
            }
        }
        changed
    }

    /// Where the image was last drawn and at how many physical pixels
    /// per point (its last mapping's): the size a photo opened next is
    /// framed at ([`crate::warm::Book::follow_view`]).
    pub fn display(&self) -> Option<crate::warm::ViewSize> {
        self.state.mapping().map(|m| crate::warm::ViewSize {
            rect: m.rect,
            ppp: m.ppp,
        })
    }

    /// egui-pop's viewport state: its tiles, its last mapping, its hooks.
    pub fn state(&self) -> &ViewportState {
        &self.state
    }

    /// egui-pop's viewport state, to set hooks.
    pub fn state_mut(&mut self) -> &mut ViewportState {
        &mut self.state
    }

    /// Whether the pointer asked to leave the view since the last call
    /// (the darktable profile's double click on the image); the shell
    /// leaves the darkroom.
    pub fn take_leave(&mut self) -> bool {
        std::mem::take(&mut self.leave)
    }

    /// The values under the pointer, once they arrived.
    pub fn readout(&self) -> Option<&Readout> {
        self.readout.as_ref()
    }

    /// The float data of the view, before the display transform: the
    /// visible part of the image at the exact tiles' scale, rendered now
    /// (from the engine's cache once those tiles are on screen).
    pub fn scene(&self) -> Option<Image> {
        let m = self.state.mapping()?;
        let s = self.after.shown()?;
        let scale = exact_scale(&m);
        let v = m.visible()?;
        let size = scaled_size(m.image, scale);
        let x0 = (v[0] * scale).floor() as i64;
        let y0 = (v[1] * scale).floor() as i64;
        let x1 = ((v[2] * scale).ceil() as i64).min(size[0]);
        let y1 = ((v[3] * scale).ceil() as i64).min(size[1]);
        if x1 <= x0 || y1 <= y0 {
            return None;
        }
        let region = Region::new(x0, y0, (x1 - x0) as u32, (y1 - y0) as u32);
        self.engine
            .render_at(&s.graph, s.node, &s.port, region, scale)
            .ok()
    }

    /// Moves the view as a command does (through the viewport's
    /// `before_view` hook) and writes it into the store.
    pub fn zoom(&mut self, to: ZoomTo, store: &Mutex<Store>) {
        let mut store = store.lock().unwrap_or_else(PoisonError::into_inner);
        let mut view = view_of(&store);
        match to {
            ZoomTo::Fit => {
                self.state.propose(&mut view, View::fit());
            }
            ZoomTo::Fill => {
                let Some(m) = self.state.mapping() else {
                    return;
                };
                let [w, h] = m.image;
                if w <= 0.0 || h <= 0.0 {
                    return;
                }
                let zoom =
                    ((m.rect_px[2] - m.rect_px[0]) / w).max((m.rect_px[3] - m.rect_px[1]) / h);
                self.state
                    .propose(&mut view, View::at(zoom, [w / 2.0, h / 2.0]));
            }
            ZoomTo::Actual => {
                let to = match (self.state.mapping(), self.after.size()) {
                    (Some(m), _) => m.zoom_around(m.rect.center(), 1.0),
                    (None, Some([w, h])) => View::actual([f64::from(w) / 2.0, f64::from(h) / 2.0]),
                    (None, None) => return,
                };
                self.state.propose(&mut view, to);
            }
            ZoomTo::In => {
                self.state.zoom_in(&mut view);
            }
            ZoomTo::Out => {
                self.state.zoom_out(&mut view);
            }
        }
        write_view(&mut store, &view, None);
    }

    /// Takes one of egui-pop's canvas navigation commands (`view.fit`,
    /// `view.zoom_in`, `view.pan_left`, ...), as the image's own zoom
    /// commands do.
    pub fn navigate(&mut self, command: NavCommand, store: &Mutex<Store>) {
        let to = match command {
            NavCommand::Fit | NavCommand::FrameSelection => ZoomTo::Fit,
            NavCommand::ZoomIn => ZoomTo::In,
            NavCommand::ZoomOut => ZoomTo::Out,
            NavCommand::Zoom100 => ZoomTo::Actual,
            NavCommand::Hand => return,
            NavCommand::ZoomTo(percent) => {
                // A zoom control's step, around the view's centre.
                let Some(m) = self.state.mapping() else {
                    return;
                };
                let mut store = store.lock().unwrap_or_else(PoisonError::into_inner);
                let mut view = view_of(&store);
                let to = m.zoom_around(m.rect.center(), f64::from(percent) / 100.0);
                self.state.propose(&mut view, to);
                write_view(&mut store, &view, None);
                return;
            }
            NavCommand::Pan(dir) => {
                let Some(m) = self.state.mapping() else {
                    return;
                };
                // A tenth of the view, as the widget's arrows: the view
                // moves that way, so the image moves the other.
                let step = m.rect.size() * 0.1;
                let mut store = store.lock().unwrap_or_else(PoisonError::into_inner);
                let mut view = view_of(&store);
                self.state.propose(&mut view, m.panned(-dir.vec() * step));
                write_view(&mut store, &view, None);
                return;
            }
        };
        self.zoom(to, store);
    }

    /// What the viewport's window should be drawn in (sRGB, or a wider
    /// target for a wide-gamut preview); asked of egui-pop when drawn.
    pub fn set_wanted(&mut self, wanted: DisplayTarget) {
        self.wanted = wanted;
    }

    /// What the viewport's window wants to be drawn in.
    pub fn wanted(&self) -> DisplayTarget {
        self.wanted
    }

    /// Draws the viewport; reads and writes the view in `store`.
    /// Draws the large thumbnail of the image being opened, scaled to fit
    /// `rect`, until the render of what the viewport shows is complete
    /// (every exact tile on screen, none stale).
    #[expect(clippy::disallowed_methods, reason = "the viewport draws the image")]
    fn draw_stand_in(&mut self, ui: &Ui, rect: egui::Rect) {
        let Some(s) = &self.stand_in else { return };
        if s.sourced && self.state.tiles_complete() {
            self.stand_in = None;
            return;
        }
        let Some(texture) = &s.texture else { return };
        let [w, h] = texture.size().map(|v| v as f32);
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        let scale = (rect.width() / w).min(rect.height() / h);
        let at = egui::Rect::from_center_size(rect.center(), egui::vec2(w, h) * scale);
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, ui.visuals().extreme_bg_color);
        // Greyed when it cannot be opened now, as an offline photo's cell.
        let tint = if self.notice.as_ref().is_some_and(|n| n.greyed) {
            egui::Color32::from_gray(96)
        } else {
            egui::Color32::WHITE
        };
        painter.image(
            texture.id(),
            at,
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            tint,
        );
        crate::name_rect(ui.ctx(), "viewport.stand-in", at);
        // Its render comes on the render threads: look again.
        ui.ctx().request_repaint();
    }

    /// Draws the loader in the corner of the image being opened (its
    /// large thumbnail, its source once its stand-in is gone, or the
    /// display while nothing is drawn) while a sharper rendition of it is
    /// pending: asked of the photo-access layer, or its raw developed
    /// here ([`crate::renditions::loader`]). A photo that cannot open
    /// says its reason instead (the greyed notice).
    fn draw_loader(&self, ui: &mut Ui, rect: egui::Rect) {
        let Some(photo) = &self.photo else {
            return;
        };
        if self.notice.as_ref().is_some_and(|n| n.greyed) {
            return;
        }
        let (picture, shown) = match &self.stand_in {
            Some(s) => {
                let drawn = s.texture.as_ref().and_then(|t| {
                    let [w, h] = t.size().map(|v| v as f32);
                    (w > 0.0 && h > 0.0).then(|| {
                        let scale = (rect.width() / w).min(rect.height() / h);
                        egui::Rect::from_center_size(rect.center(), egui::vec2(w, h) * scale)
                    })
                });
                (drawn.unwrap_or(rect), drawn.map(|_| Rendition::Thumb1024))
            }
            None => (rect, self.edited.as_ref().map(|_| self.drawn)),
        };
        crate::renditions::loader(ui, picture, photo, shown, LOADER_ID);
    }

    /// Draws the photo's operation in the top end corner of the display:
    /// egui-pop's busy pip while it is written, its failed pip after,
    /// its words in the tooltip; no text on screen.
    fn draw_operation(&self, ui: &mut Ui, rect: egui::Rect) {
        use egui_pop::core::indicator::{Anchor, Indicator, Pip};
        let Some(op) = &self.operation else { return };
        let pip = if op.failed { Pip::Failed } else { Pip::Busy };
        Indicator::pip(pip)
            .id(OPERATION_ID)
            .name(op.words.clone())
            .tooltip(op.words.clone())
            .paint_at(ui, rect, Anchor::TopEnd);
    }

    /// Draws the notice of the image being opened, centred over `rect`:
    /// its icon, named by its words (accessible name and tooltip), and its
    /// bar while the work says how far it is.
    #[expect(
        clippy::disallowed_methods,
        reason = "over the image: the opening notice, centred on the image it stands for"
    )]
    fn draw_notice(&self, ui: &mut Ui, rect: egui::Rect) {
        use egui_pop::core::icon::{Icon, IconWidget, Size};
        let Some(n) = &self.notice else { return };
        let icon = egui_pop::core::icon::registry::resolve(n.icon, "viewport notice")
            .unwrap_or(Icon::Warning);
        let room = egui::Rect::from_center_size(rect.center(), egui::vec2(240.0, 96.0));
        ui.scope_builder(
            egui::UiBuilder::new()
                .max_rect(room)
                .layout(egui::Layout::top_down(egui::Align::Center)),
            |ui| {
                let r = ui.add(IconWidget::new(icon).size(Size::Panel).label(&n.name));
                crate::name_rect(ui.ctx(), NOTICE_TARGET, r.rect);
                if let Some(f) = n.fraction {
                    helios_ui::progress(ui, helios_ui::Progress::Row, &n.name, Some(f));
                }
            },
        );
        if n.fraction.is_some() {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(100));
        }
    }

    /// Declares the image's areas to egui-pop's area registry
    /// (`docs/design/panel-kinds.md`): the picture navigates (pan, zoom,
    /// the split), or edits while a path is being drawn on it; each
    /// handle of the selected shape edits the parameter it drags, named
    /// with its value in its hover card. The viewport keeps sensing the
    /// handles' drags (its overlays) and their cursor: each handle is
    /// declared through `egui_hud`'s `declare_handle`, which senses the
    /// hover alone over the overlay's hit target. Tab reaches each
    /// handle; once focused, `egui_hud`'s `handle_keys` reads its keys
    /// (arrows move a point, `+` and `-` step a size or an angle, Escape
    /// cancels, Delete removes a path's point): returned with the handle
    /// they ask of, applied by the caller.
    fn declare_areas(
        &self,
        ui: &mut Ui,
        response: &egui::Response,
        mapping: Option<&egui_pop::viewport::Mapping>,
        store: &Store,
    ) -> Vec<Asked> {
        let mut asked = Vec::new();
        let image = if crate::masks::tool(store) == "path" {
            AreaSpec::new("viewport.image", AreaKind::Edit)
        } else {
            AreaSpec::navigate("viewport.image")
        };
        areas::register(ui, response, image);
        let Some(m) = mapping else { return asked };
        let ctx = ui.ctx().clone();
        let locale = crate::i18n::locale(&ctx);
        for h in self
            .masks
            .handle_areas()
            .into_iter()
            .chain(self.plugin_tools.handle_areas())
        {
            let at = m.image_to_screen(h.at);
            if !response.rect.contains(at) {
                continue;
            }
            let id = ui.scope_id().with(&h.id);
            let entry = store.get(&h.path);
            let control = entry.map_or_else(
                || h.path.clone(),
                |e| crate::params::label(&ctx, &h.path, &e.descriptor),
            );
            let mut spec = AreaSpec::edit(h.id, control).path(h.path.clone());
            if let Some(e) = entry.filter(|e| matches!(e.value, Value::Float(_) | Value::Int(_))) {
                spec = spec.value(crate::params::shown_in(&locale, &e.descriptor, &e.value));
            }
            let r = helios_controls::render::declare_handle(ui, at, id, spec);
            if let Some(k) = h.path_keys {
                let Some(hud) = k.hud() else { continue };
                let params = helios_rack::tools::ParamsOf(&k.params);
                if let Some(keys) = helios_controls::render::handle_keys(ui, &r, &hud, &params) {
                    asked.push(Asked::Path(k, keys));
                } else if k.is_corner()
                    && r.has_focus()
                    && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Delete))
                {
                    asked.push(Asked::Remove(k));
                }
                continue;
            }
            let Some(k) = h.keys else { continue };
            let Some(th) = k.tool.handle(&k.handle) else {
                continue;
            };
            let params = helios_rack::tools::ParamsOf(&k.params);
            if let Some(keys) = helios_controls::render::handle_keys(ui, &r, &th.handle, &params) {
                asked.push(Asked::Tool(k, keys));
            }
        }
        asked
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "over the image: the viewport's own overlays, placed on the image"
    )]
    pub fn ui(&mut self, ui: &mut Ui, store: &Mutex<Store>) {
        // Asked of the window the viewport is in (the main one, or its
        // own once detached); egui-pop resolves it against the surface.
        let ctx = ui.ctx().clone();
        if egui_pop::viewport::display::wanted(&ctx) != self.wanted {
            egui_pop::viewport::display::want(&ctx, ctx.viewport_id(), self.wanted);
        }
        // The image is a canvas of egui-pop's navigation model: the
        // `view.*` commands (Ctrl+Plus, Ctrl+Minus, Shift+1, ...) come here
        // while the pointer is over it or it has the keyboard, as they go
        // to the node graph under the pointer.
        let canvas = egui::Id::unique(CANVAS);
        for command in egui_pop::core::canvas::take(&ctx, canvas) {
            match NavCommand::from_id(&command) {
                Some(NavCommand::Hand) => {
                    let on = egui_pop::viewport::navigation::hand(&ctx);
                    egui_pop::viewport::navigation::set_hand(&ctx, !on);
                }
                Some(c) => self.navigate(c, store),
                None => {}
            }
        }
        let (mut view, compare) = {
            let store = store.lock().unwrap_or_else(PoisonError::into_inner);
            let style = crate::mask_display::Style::of(&crate::theme::Extra::of(
                &crate::theme::Tokens::of(&ctx),
            ));
            self.follow_mask_display(&store, style);
            let pointer = ui.input(|i| i.pointer.hover_pos());
            self.masks.hook(self.state.hooks_mut());
            let leaves = {
                use egui_pop::viewport::gestures::{Gestures, ViewAction};
                let map = egui_pop::core::pointer::map(&ctx);
                let modifiers = ui.input(|i| i.modifiers);
                Gestures::from_map(&map)
                    .pointer
                    .double_click_action(egui::PointerButton::Primary, modifiers)
                    == ViewAction::Leave
            };
            self.masks.set_double_click_leaves(leaves);
            self.masks
                .set_primary_up(ui.input(|i| i.pointer.primary_released()));
            let hovered = self.masks.hovered();
            self.masks.prepare(
                self.edited.as_ref().map(|e| &e.graph),
                &store,
                self.state.mapping().as_ref(),
                pointer,
            );
            self.plugin_tools.prepare(
                &store,
                self.edited.as_ref().map(|e| &e.graph),
                self.masks.snaps(),
            );
            // The status line says a hovered handle's gestures: drawn
            // before the viewport, it shows them at the next frame.
            if self.masks.hovered() != hovered {
                ctx.request_repaint();
            }
            (view_of(&store), compare_of(&store))
        };
        let mut drawn = self.masks.drawn();
        drawn.extend(self.plugin_tools.drawn());
        let out = egui_pop::viewport::Viewport::new("helios.viewport")
            .source(&self.after)
            .before(&self.before)
            .overlays(&drawn)
            .compare(compare)
            .readout(true)
            .label("Image")
            .show(ui, &mut self.state, &mut view);
        if out.response.hovered() || out.response.has_focus() {
            egui_pop::core::canvas::mark_active(&ctx, canvas);
        }
        let rect = out.response.rect;
        crate::name_rect(ui.ctx(), "viewport.display", rect);
        self.draw_stand_in(ui, rect);
        self.draw_notice(ui, rect);
        self.draw_loader(ui, rect);
        self.draw_operation(ui, rect);
        if self.edited.is_none() && self.stand_in().is_none() && self.notice.is_none() {
            // Centred over the display, as the kit's secondary text.
            let text = crate::i18n::text(
                ui.ctx(),
                helios_core::Message::new("gui-viewport-no-image", "No image"),
            );
            ui.scope_builder(
                egui::UiBuilder::new()
                    .max_rect(rect)
                    .layout(egui::Layout::centered_and_justified(
                        egui::Direction::TopDown,
                    )),
                |ui| ui.muted(text),
            );
        }
        self.readout = out.readout;
        let mut store = store.lock().unwrap_or_else(PoisonError::into_inner);
        let asked = self.declare_areas(ui, &out.response, out.mapping.as_ref(), &store);
        for a in asked {
            match a {
                Asked::Tool(k, HandleKeys::Change(writes)) => k.apply(&writes, &mut store),
                Asked::Path(k, HandleKeys::Change(writes)) => {
                    let Some(to) = k.to(&writes) else { continue };
                    let move_ = crate::masks::Command::Move {
                        shape: Some(k.node.clone()),
                        handle: k.handle.clone(),
                        to,
                    };
                    if let Err(e) = self.mask(move_, Origin::User, &mut store) {
                        log::debug!("handle keys: {e}");
                    }
                }
                Asked::Remove(k) => {
                    let remove = crate::masks::Command::PointRemove { point: k.point() };
                    if let Err(e) = self.mask(remove, Origin::User, &mut store) {
                        log::debug!("handle keys: {e}");
                    }
                }
                Asked::Tool(_, HandleKeys::Cancel) | Asked::Path(_, HandleKeys::Cancel) => {
                    self.masks.cancel_drag(&mut store);
                    self.plugin_tools.cancel_drag(&mut store);
                }
            }
        }
        let now = ui.input(|i| i.time);
        self.masks.signals(&out.signals, &mut store, now);
        self.plugin_tools.signals(&out.signals, &mut store, now);
        if self.masks.take_left() {
            self.leave = true;
        }
        if let Some(m) = out.mapping {
            if out.response.clicked()
                && !self.masks.dragging()
                && !self.plugin_tools.dragging()
                && let Some(pos) = out.response.interact_pointer_pos()
                && self.masks.click(pos, &m, &mut store).is_some()
                && let Err(e) = self.mask(crate::masks::Command::Close, Origin::User, &mut store)
            {
                log::warn!("masks: {e}");
            }
            if let Some(at) = self.masks.take_double()
                && let Err(e) = self.mask(
                    crate::masks::Command::PointAdd { at },
                    Origin::User,
                    &mut store,
                )
            {
                log::warn!("masks: {e}");
            }
        }
        for signal in out.signals {
            match signal {
                Signal::View { view, phase, .. } => match phase {
                    Phase::Begin => {
                        if self.gesture.is_none() {
                            self.gesture = Some(store.begin_gesture(Origin::User, "pan the image"));
                        }
                    }
                    Phase::Update | Phase::Once => write_view(&mut store, &view, self.gesture),
                    Phase::End | Phase::Cancel => {
                        write_view(&mut store, &view, self.gesture);
                        if let Some(g) = self.gesture.take() {
                            store.end(g);
                        }
                    }
                },
                Signal::Compare {
                    compare: Compare::Split(t),
                    ..
                } => write(&mut store, SPLIT, Value::Float(f64::from(t)), None),
                Signal::Leave => self.leave = true,
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use egui_pop::viewport::display::{ColorSpace, TargetSource};
    use helios_photo::color;

    use super::*;

    /// A green of the working space outside the sRGB gamut (inside
    /// Rec.2020's).
    const WIDE_GREEN: [f32; 3] = [0.1, 0.6, 0.05];

    /// An encoded colour back to the working space: the transfer
    /// undone, then the target's primaries back to linear Rec.2020.
    fn back(target: &DisplayTarget, encoded: [f32; 3]) -> [f32; 3] {
        let linear =
            encoded.map(|v| f64::from(target.transfer.decode_at(v, target.sdr_white_nits)));
        let m = working_to(target.primaries).map(|row| row.map(f64::from));
        let inv = color::inverse(&m).expect("invertible");
        color::apply(&inv, linear).map(|v| v as f32)
    }

    fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
        (0..3).map(|i| (a[i] - b[i]).abs()).fold(0.0, f32::max)
    }

    #[test]
    fn a_wide_green_is_clipped_in_srgb() {
        let srgb = DisplayTarget::srgb();
        let m = display_stage(&srgb).matrix;
        // Outside sRGB: a negative red before the clamp.
        let red = m[0][0] * WIDE_GREEN[0] + m[0][1] * WIDE_GREEN[1] + m[0][2] * WIDE_GREEN[2];
        assert!(red < -0.1, "{red}");
        let shown = display_for(&srgb, WIDE_GREEN);
        assert!(shown[0].abs() < f32::EPSILON, "red clipped to 0: {shown:?}");
        assert!(
            distance(back(&srgb, shown), WIDE_GREEN) > 0.05,
            "sRGB cannot give the colour back"
        );
    }

    #[test]
    fn a_wide_green_is_kept_in_rec2020_gamma_2_2() {
        let wide = rec2020_gamma22();
        let shown = display_for(&wide, WIDE_GREEN);
        for (v, w) in shown.iter().zip(WIDE_GREEN) {
            assert!((v - w.powf(1.0 / 2.2)).abs() < 1e-5, "{shown:?}");
        }
        assert!(distance(back(&wide, shown), WIDE_GREEN) < 1e-4);
        // The Rec.2020 primaries themselves stay pure.
        assert!(distance(display_for(&wide, [0.0, 1.0, 0.0]), [0.0, 1.0, 0.0]) < 1e-4);
    }

    #[test]
    fn extended_srgb_keeps_the_colour_as_negatives() {
        let ext = DisplayTarget::for_color_space(
            ColorSpace::ExtendedSrgb,
            SurfaceFormat::Rgba16Float,
            4.0,
            TargetSource::Wsi,
        );
        assert!(ext.is_supported());
        let shown = display_for(&ext, WIDE_GREEN);
        assert!(shown[0] < 0.0, "{shown:?}");
        assert!(distance(back(&ext, shown), WIDE_GREEN) < 1e-4);
        // egui-pop's viewport hands this target to the transform as is.
        assert_eq!(HeliosDisplay.stage(&ext), display_stage(&ext));
    }

    #[test]
    fn srgb_white_and_black_are_unchanged() {
        assert_eq!(display([1.0, 1.0, 1.0]), [255, 255, 255]);
        assert_eq!(display([0.0, 0.0, 0.0]), [0, 0, 0]);
        assert_eq!(display([0.5, 0.5, 0.5]), [188, 188, 188]);
    }

    #[test]
    fn a_target_egui_pop_cannot_draw_falls_back_to_srgb() {
        // No surface colour space is Rec.2020 with a 2.2 power: egui-pop
        // draws sRGB instead, and so does the transform.
        let wide = rec2020_gamma22();
        assert!(!wide.is_supported());
        assert_eq!(
            HeliosDisplay.stage(&wide),
            display_stage(&DisplayTarget::srgb())
        );
    }
}
