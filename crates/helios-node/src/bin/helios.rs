//! `helios`: the command line of Helios.
//!
//! ```text
//!     helios --version
//!
//!     helios inspect [--socket PATH|tcp://HOST:PORT --token-file FILE] state
//!     helios inspect [--socket PATH|tcp://HOST:PORT --token-file FILE] describe ENTITY
//!     helios inspect [--socket PATH|tcp://HOST:PORT --token-file FILE] events [--since SEQ]
//!     helios inspect [--socket PATH|tcp://HOST:PORT --token-file FILE] wait-event KIND [--since SEQ] [--timeout MS]
//!     helios inspect [--socket PATH|tcp://HOST:PORT --token-file FILE] wait-idle [--timeout MS]
//!
//!     helios control [--socket PATH|tcp://HOST:PORT --token-file FILE] render NODE [--port PORT] --region X,Y,W,H
//!     helios control [--socket PATH|tcp://HOST:PORT --token-file FILE] set-param NODE PARAM VALUE
//!     helios control [--socket PATH|tcp://HOST:PORT --token-file FILE] bypass NODE on|off
//!     helios control [--socket PATH|tcp://HOST:PORT --token-file FILE] load-source NODE PATH
//!     helios control [--socket PATH|tcp://HOST:PORT --token-file FILE] export NODE --format jpeg|png|tiff
//!                    [--quality Q] [--port PORT] [--region X,Y,W,H] [--set NODE.PARAM=VALUE]... --to PATH
//!     helios control [--socket PATH|tcp://HOST:PORT --token-file FILE] cancel JOB
//!     helios control [--socket PATH|tcp://HOST:PORT --token-file FILE] job-cancel ID
//!     helios control [--socket PATH|tcp://HOST:PORT --token-file FILE] import FOLDERS-OR-IMAGES...
//!     helios control [--socket PATH|tcp://HOST:PORT --token-file FILE] settings-get LAYER
//!     helios control [--socket PATH|tcp://HOST:PORT --token-file FILE] settings-set LAYER TOML-FILE|-
//!     helios control [--socket PATH|tcp://HOST:PORT --token-file FILE] pause | resume
//!     helios control [--socket PATH|tcp://HOST:PORT --token-file FILE] fault NODE compute|source-read
//!     helios control [--socket PATH|tcp://HOST:PORT --token-file FILE] calibrate-chart PICTURE X,Y X,Y X,Y X,Y
//!                    [--chart ID] [--exclude PATCH]... [--save [--profile-name NAME]]
//!     helios control [--socket PATH|tcp://HOST:PORT --token-file FILE] workflow-submit --format jpeg|png|tiff
//!                    [--quality Q] [--again] [--jobs N] --to DIR IMAGES...
//!     helios control [--socket PATH|tcp://HOST:PORT --token-file FILE] workflow-runs | workflow-items RUN [NODE] | workflow-forget RUN
//!                    | workflow-cancel RUN [ITEMS...] [--node NODE] | workflow-retry RUN [ITEMS...] [--node NODE]
//!                    | workflow-prioritize RUN top|bottom ITEMS... | workflow-pause RUN | workflow-resume RUN
//!     helios control [--socket PATH|tcp://HOST:PORT --token-file FILE] commands [FILTER] [--enabled]
//!     helios control [--socket PATH|tcp://HOST:PORT --token-file FILE] run ID [PARAMS-JSON]
//!
//!     helios sandbox new DIR [--network FILE] | start DIR | stop DIR | clean DIR
//!
//!     helios batch --network FILE --out DIR [--format jpeg|png|tiff] [--quality Q] [--jobs N]
//!                  [--name TEMPLATE] [--sidecar] [--vault FILE] [--again] [--source NAME]
//!                  [--node NAME] [--socket ADDR --control ADDR [--token-file FILE]] IMAGES...
//!
//!     helios import-darktable --vault FILE|--node ADDRESS FOLDERS-OR-IMAGES...
//!
//!     helios import --vault FILE|--node ADDRESS [--reference | --copy [--into DIR]] [--rename PATTERN]
//!                   [--layout day|month|year|flat] [--duplicates skip|keep|ask] [--no-signals] [--new] [--no-wait]
//!                   FOLDERS-CARDS-OR-FILES...
//!     helios stacks --vault FILE|--node ADDRESS list | create IMAGE... [--top IMAGE] | dissolve STACK
//!                   | expand STACK | collapse STACK | top STACK IMAGE
//!                   | suggest [IMAGE...] [--resolver NAME] [--window S] [--distance N]
//!                   | accept DECISION [--groups N,N...] | decline DECISION | decisions
//!
//!     helios commands [--vault FILE|--node ADDRESS] [--window W] [--filter F] [--enabled]
//!     helios run ID [--vault FILE|--node ADDRESS] [--param KEY=VALUE]... [--json PARAMS] [--request-id KEY]
//!                [--window W] [--scope node|window] [--no-wait]
//!     helios batch-run [--vault FILE|--node ADDRESS] --json '{"steps": [...]}' [--window W] [--request-id KEY]
//!     helios run [--vault FILE|--node ADDRESS] 'ID [KEY=VALUE]...' -- 'ID ...' [-- ...] | --file SCRIPT|-
//!                [--keep-going] [--json] [--window W] [--request-id KEY]
//!
//!     helios --reset [everything|caches|settings] [--vault FILE] [--photos DIR]... [--confirm RESET]
//!
//!     helios doctor display
//!     helios doctor ai
//!     helios doctor plugins [--vault FILE|--node ADDRESS]
//!
//!     helios report NAME[,NAME...] [--vault FILE|--node ADDRESS] [--json] [--limit N]
//!                   [--local] [--cross]
//!     helios report --list
//!
//!     helios photo get ID [--rendition thumb.256|thumb.1024|preview|original|stream]
//!                  [--out FILE|-] [--wait MS] [--vault FILE|--node ADDRESS]
//! ```
//!
//! `photo get` asks the node's photo-access layer for a rendition of
//! photo `ID` (its id in hex; `original` when not said), waits up to
//! `--wait` milliseconds (60 000 by default) for one that comes, and
//! reads its bytes through a stream ticket into `--out` (`-`, standard
//! output, by default): the same ask a desktop makes, so the node may
//! answer from its cache, a local disk or a card. Exit 0 with the bytes,
//! 1 when the photo is unavailable (why, on standard error) or still
//! coming, 2 on a usage error, 3 when no node can be reached.
//!
//! `report` checks a library from a shell, read-only
//! (`helios_node::report`): `summary`, `scan`, `folders`, `duplicates`
//! (`--local`, `--cross`: within this node, across nodes; both by
//! default), `offline`, `backup` (against the backup strategy),
//! `conflicts` and `unreadable`, read from
//! the node holding the library (found as for `import`, the default
//! library without `--vault`) through its read commands. Aligned tables
//! in the user's language (`helios_node::words`), or JSON with `--json`;
//! exit 0 when clean, 1 when a report found a problem, 2 on a usage
//! error, 3 when no node can be reached.
//!
//! `batch` applies a network to many images, each exported to a file in
//! `--out` (named by `--name`, `{stem}.{ext}` by default; a name already
//! taken gets `-1`, `-2`...). It submits them as a run of the workflow
//! level to its own node, started in a temporary sandbox, or to the node at
//! `--socket` and `--control`, and follows the run. With `--vault`, its own
//! node keeps the run in that vault: the same batch run again extends it
//! and writes nothing twice (`--again` starts a new run). `--sidecar`
//! applies each image's darktable XMP history on top of the network, and
//! with `--vault` keeps it there as a version with origin `import:xmp`,
//! with the sidecar's rating when the vault has none. It prints one JSON
//! line per image (`path`, `output`, `duration_ms`, `error`, `sidecar`) and
//! exits with 1 when an image failed (the others go on), 130 when
//! interrupted: Ctrl-C cancels the batch's images in the run and leaves no
//! partial file, or, with `--vault` and its own node, stops it to be
//! finished by the same batch run again. See `docs/cli.md`.
//!
//! `commands` lists the commands of the vault's node (or the one `--node`
//! names), a desktop's window commands included: each with its params'
//! schema, its scope, whether it can run in `--window` and why not.
//! `run` runs one by its id as the CLI (origin `cli`): `--param` sets one
//! param (its value read as JSON, else as text), `--json` gives them all.
//! Both print the node's answer; a refusal (params against the schema, a
//! greyed command's reason) goes to the standard error with exit code 1.
//! A command answering with a promise (an import by rule) is waited for,
//! its settled promise printed: exit 1 when it failed, 130 when
//! cancelled; `--no-wait` prints the promise at once.
//! With steps between `--`, or a script (`--file`, `-` for the standard
//! input, one step per line), `run` chains them as one `command.batch`
//! (`helios_node::chain`): one line per step (`--json`: one JSON object
//! per step), the first failed step stopping the rest unless
//! `--keep-going`; exit 1 when a step failed, 4 when the outcome is
//! unknown. Each step is keyed after the chain's `--request-id`, so the
//! same chain run again with it applies each step once.
//!
//! `calibrate-chart` measures a colour chart shot (a decoded picture or a
//! raw) and solves its correction, a dry run that writes nothing: the
//! four points are the centres of the chart's corner patches in the
//! picture's pixels, in any order; it prints the report (see
//! `docs/design/calibration.md`). With `--save` (a node started with
//! `--vault`), the result is kept as a calibration profile in the vault,
//! named `--profile-name` (the camera and the light otherwise), and the
//! report names its id; a raw the vault knows is measured with its
//! edit's raw-front parameters.
//!
//! `doctor display` says what the display offers the desktop: the session
//! (Wayland, X11 or none), on Wayland what the compositor's colour
//! management (`wp_color_management_v1`) supports, and what the viewport
//! draws there with the Wide-gamut preview setting on, and why, and what
//! each screen shows (its output's image description). It asks
//! the compositor only; the running desktop's debug bridge says what its
//! window actually resolved.
//!
//! `doctor ai` reports the AI models of this machine as JSON: each
//! provider (local or remote, reachable, where its key is), the routing
//! map with why a capability or a prompt is unavailable, and the local
//! runtime's health (see `docs/ai-models.md`).
//!
//! `doctor plugins` lists the plugin tools the running desktop refused
//! (plugin, tool, reason, when first seen), as JSON: it asks the desktop
//! holding the library (`--vault FILE`, else the default one) for them
//! (its `helios.plugins.refusals` command) and starts no node. With no
//! desktop holding it, it says so: the refusals are then unknown.
//!
//! `import-darktable` keeps a folder's darktable edits in a vault: every
//! image file, and a version per sidecar, duplicates (`IMG_0001_01.CR2.xmp`)
//! included; sidecars whose image is missing are kept in the vault as
//! they are, with their import report, and listed as orphans. One
//! JSON line per image and per orphan; exit 1 when a sidecar could not be
//! kept.
//!
//! `import` brings image files into a vault as a library operation (see
//! `helios_library::import`): referenced in place, or copied into the
//! library folder and renamed by a pattern, their sidecars along; exact
//! duplicates skipped, kept or listed for an answer; near-duplicate
//! signals measured. The node answers with a promise, waited for (its
//! progress on the standard error when that is a terminal): one JSON
//! line per file that failed, then the report; exit 1 when a file or the
//! import failed, 130 when interrupted (Ctrl-C cancels it before its
//! next file, a copy under way removed). `--no-wait` prints the promise
//! at once and leaves the import to the node. `stacks` lists, makes and dissolves stacks, and
//! asks for stack suggestions (`helios_library::stacks`), which apply
//! only once accepted. IMAGE is an image's id or a file the vault knows.
//!
//! `import`, `import-darktable` and `stacks` never open the vault: they
//! run on the node holding it (`helios_node::connect`), found through the
//! rendezvous file it keeps beside the vault, or named by `--node ADDRESS`
//! or `$HELIOS_NODE`. With no node holding the vault, the CLI starts one
//! (`helios-node --vault FILE --idle-exit SECONDS`, a minute, or
//! `$HELIOS_IDLE_EXIT` seconds), which exits once idle; several commands
//! at once share it. Exit code 3 when no node can be reached or started.
//!
//! The inspect socket defaults to `$HELIOS_SOCKET`, the control socket to
//! `$HELIOS_CONTROL_SOCKET`. Output is JSON. Exit codes: 0 answered, 1 the
//! node answered with an error (a wait that timed out prints what happened
//! instead), 2 wrong usage, 3 the node cannot be reached, 4 the request
//! was sent and no answer came: its outcome is unknown, so read the state
//! before running it again, or run it again with the key it was sent with.
//!
//! Every `control` request and every `run` carries a key (`--request-id
//! KEY`, else a new one, named after an exit code 4): sent again with the
//! same key, the node applies it once and answers `already_applied`.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use helios_core::{FaultKind, Params, Region, Value};
use helios_inspect::client::Client;
use helios_inspect::control::{ControlRequest, FileFormat, MoveTo, RunItem};
use helios_inspect::{Address, Request, request_at, rpc};
use helios_node::batch::{Options, Outcome};

/// Prints a line on stdout, as `println!` does, but a closed stdout (a
/// reader gone, `| head`, a broken pipe) is not a panic: the line is lost.
macro_rules! out {
    ($($arg:tt)*) => {{
        let mut out = std::io::stdout().lock();
        let _ = writeln!(out, $($arg)*);
        let _ = out.flush();
    }};
}

const USAGE: &str = "usage:
  helios --version
  helios --reset [everything|caches|settings] [--vault FILE] [--photos DIR]... [--confirm RESET]
  helios inspect [--socket PATH|tcp://HOST:PORT --token-file FILE] state
  helios inspect [--socket PATH|tcp://HOST:PORT --token-file FILE] describe ENTITY
  helios inspect [--socket PATH|tcp://HOST:PORT --token-file FILE] events [--since SEQ]
  helios inspect [--socket PATH|tcp://HOST:PORT --token-file FILE] wait-event KIND [--since SEQ] [--timeout MS]
  helios inspect [--socket PATH|tcp://HOST:PORT --token-file FILE] wait-idle [--timeout MS]
  helios control [--socket PATH|tcp://HOST:PORT --token-file FILE] render NODE [--port PORT] --region X,Y,W,H
  helios control [--socket PATH|tcp://HOST:PORT --token-file FILE] set-param NODE PARAM VALUE
  helios control [--socket PATH|tcp://HOST:PORT --token-file FILE] bypass NODE on|off
  helios control [--socket PATH|tcp://HOST:PORT --token-file FILE] load-source NODE PATH
  helios control [--socket PATH|tcp://HOST:PORT --token-file FILE] export NODE --format jpeg|png|tiff
                 [--quality Q] [--port PORT] [--region X,Y,W,H] [--set NODE.PARAM=VALUE]... --to PATH
  helios control [--socket PATH|tcp://HOST:PORT --token-file FILE] cancel JOB
  helios control [--socket PATH|tcp://HOST:PORT --token-file FILE] job-cancel ID
  helios control [--socket PATH|tcp://HOST:PORT --token-file FILE] import FOLDERS-OR-IMAGES...
  helios control [--socket PATH|tcp://HOST:PORT --token-file FILE] settings-get LAYER
  helios control [--socket PATH|tcp://HOST:PORT --token-file FILE] settings-set LAYER TOML-FILE|-
  helios control [--socket PATH|tcp://HOST:PORT --token-file FILE] pause | resume
  helios control [--socket PATH|tcp://HOST:PORT --token-file FILE] fault NODE compute|source-read
  helios control [--socket PATH|tcp://HOST:PORT --token-file FILE] calibrate-chart PICTURE X,Y X,Y X,Y X,Y
                 [--chart ID] [--exclude PATCH]... [--save [--profile-name NAME]]
  helios control [--socket PATH|tcp://HOST:PORT --token-file FILE] workflow-submit --format jpeg|png|tiff
                 [--quality Q] [--again] [--jobs N] --to DIR IMAGES...
  helios control [--socket PATH|tcp://HOST:PORT --token-file FILE] workflow-runs | workflow-items RUN [NODE] | workflow-forget RUN
                 | workflow-cancel RUN [ITEMS...] [--node NODE] | workflow-retry RUN [ITEMS...] [--node NODE]
                 | workflow-prioritize RUN top|bottom ITEMS... | workflow-pause RUN | workflow-resume RUN
  helios control [--socket PATH|tcp://HOST:PORT --token-file FILE] commands [FILTER] [--enabled]
  helios control [--socket PATH|tcp://HOST:PORT --token-file FILE] run ID [PARAMS-JSON]
  helios sandbox new DIR [--network FILE] | start DIR | stop DIR | clean DIR
  helios batch --network FILE --out DIR [--format jpeg|png|tiff] [--quality Q] [--jobs N]
               [--name TEMPLATE] [--sidecar] [--vault FILE] [--again] [--source NAME]
               [--node NAME] [--socket ADDR --control ADDR [--token-file FILE]] IMAGES...
  helios import-darktable --vault FILE|--node ADDRESS FOLDERS-OR-IMAGES...
  helios import --vault FILE|--node ADDRESS [--reference | --copy [--into DIR]] [--rename PATTERN]
                [--layout day|month|year|flat] [--duplicates skip|keep|ask] [--no-signals] [--new] [--no-wait]
                FOLDERS-CARDS-OR-FILES...
  helios stacks --vault FILE|--node ADDRESS list | create IMAGE... [--top IMAGE] | dissolve STACK
                | expand STACK | collapse STACK | top STACK IMAGE
                | suggest [IMAGE...] [--resolver NAME] [--window S] [--distance N]
                | accept DECISION [--groups N,N...] | decline DECISION | decisions
  helios commands --vault FILE|--node ADDRESS [--window W] [--filter F] [--enabled]
  helios run ID --vault FILE|--node ADDRESS [--param KEY=VALUE]... [--json PARAMS]
             [--window W] [--scope node|window] [--no-wait]
  helios batch-run --vault FILE|--node ADDRESS --json '{\"steps\": [{\"id\": ID, \"params\": {...}}, ...]}'
             [--window W] [--request-id KEY]
  helios run --vault FILE|--node ADDRESS 'ID [KEY=VALUE]...' -- 'ID ...' [-- ...] | --file SCRIPT|-
             [--keep-going] [--json] [--window W] [--request-id KEY]
  helios doctor display
  helios doctor ai
  helios doctor plugins [--vault FILE|--node ADDRESS]
  helios report NAME[,NAME...] [--vault FILE|--node ADDRESS] [--json] [--limit N]
                [--local] [--cross]
  helios report --list
  helios photo get ID [--rendition thumb.256|thumb.1024|preview|original|stream]
                   [--out FILE|-] [--wait MS] [--vault FILE|--node ADDRESS]";

fn usage(error: &str) -> ExitCode {
    eprintln!("helios: {error}\n{USAGE}");
    ExitCode::from(2)
}

fn number(value: Option<String>, flag: &str) -> Result<u64, String> {
    value
        .ok_or(format!("{flag} needs a value"))?
        .parse()
        .map_err(|_| format!("{flag} needs a number"))
}

/// `X,Y,W,H`.
fn region(text: &str) -> Result<Region, String> {
    let parts: Vec<&str> = text.split(',').collect();
    let bad = || format!("--region takes X,Y,W,H, got `{text}`");
    if parts.len() != 4 {
        return Err(bad());
    }
    Ok(Region::new(
        parts[0].trim().parse().map_err(|_| bad())?,
        parts[1].trim().parse().map_err(|_| bad())?,
        parts[2].trim().parse().map_err(|_| bad())?,
        parts[3].trim().parse().map_err(|_| bad())?,
    ))
}

/// A parameter value typed on the command line: a number, true or false, or a choice.
fn value(text: &str) -> Value {
    match text {
        "true" => Value::Bool(true),
        "false" => Value::Bool(false),
        _ => text
            .parse()
            .map_or_else(|_| Value::Choice(text.into()), Value::Float),
    }
}

/// `jpeg`, `png` or `tiff`.
fn file_format(text: &str) -> Result<FileFormat, String> {
    match text {
        "jpeg" | "jpg" => Ok(FileFormat::Jpeg),
        "png" => Ok(FileFormat::Png),
        "tiff" | "tif" => Ok(FileFormat::Tiff),
        other => Err(format!("unknown format `{other}`: jpeg, png or tiff")),
    }
}

/// A path the node can use wherever it runs from.
/// A point `X,Y` in pixels.
fn point(text: &str) -> Result<[f64; 2], String> {
    let bad = || format!("`{text}` is not a point X,Y");
    let (x, y) = text.split_once(',').ok_or_else(bad)?;
    let x: f64 = x.trim().parse().map_err(|_| bad())?;
    let y: f64 = y.trim().parse().map_err(|_| bad())?;
    if x.is_finite() && y.is_finite() {
        Ok([x, y])
    } else {
        Err(bad())
    }
}

fn absolute(path: &str) -> Result<PathBuf, String> {
    std::path::absolute(path).map_err(|e| format!("{path}: {e}"))
}

/// The items a `workflow-*` verb names: ids (`path:…`) as given, files
/// made absolute; none for every item of the run.
fn run_items(words: &[&str]) -> Result<Option<Vec<String>>, String> {
    if words.is_empty() {
        return Ok(None);
    }
    words
        .iter()
        .map(|w| {
            if w.starts_with("path:") {
                Ok((*w).to_string())
            } else {
                absolute(w).map(|p| p.to_string_lossy().into_owned())
            }
        })
        .collect::<Result<_, _>>()
        .map(Some)
}

/// `NODE.PARAM=VALUE`: the node name may hold dots, the parameter not.
fn setting(text: &str) -> Result<(String, String, String), String> {
    let bad = || format!("--set takes NODE.PARAM=VALUE, got `{text}`");
    let (target, v) = text.split_once('=').ok_or_else(bad)?;
    let (node, param) = target.rsplit_once('.').ok_or_else(bad)?;
    if node.is_empty() || param.is_empty() {
        return Err(bad());
    }
    Ok((node.into(), param.into(), v.into()))
}

/// A request, serialized for its endpoint.
struct Call {
    socket: Address,
    body: serde_json::Value,
}

fn parse(args: Vec<String>) -> Result<Call, String> {
    let mut args = args.into_iter();
    let command = args.next().ok_or("no command")?;
    let (env, what) = match command.as_str() {
        "inspect" => ("HELIOS_SOCKET", "inspect"),
        "control" => ("HELIOS_CONTROL_SOCKET", "control"),
        other => return Err(format!("unknown command `{other}`")),
    };
    let mut socket = std::env::var(env).ok();
    let mut token = std::env::var("HELIOS_TOKEN").ok();
    let mut words = Vec::new();
    let (mut since, mut timeout) = (0, 10_000);
    let (mut port, mut area) = ("output".to_string(), None);
    let (mut format, mut quality, mut to) = (None, None, None);
    let mut again = false;
    let mut enabled_only = false;
    let mut at = None;
    let mut jobs = None;
    let mut sets: BTreeMap<String, Params> = BTreeMap::new();
    let (mut chart, mut exclude) = (None, Vec::new());
    let (mut save, mut profile_name) = (false, None);
    let mut request_id = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--socket" => {
                socket = Some(
                    args.next()
                        .ok_or("--socket needs a path or tcp:// address")?,
                );
            }
            "--token-file" => {
                let file = args.next().ok_or("--token-file needs a path")?;
                token = Some(
                    std::fs::read_to_string(&file)
                        .map_err(|e| format!("cannot read {file}: {e}"))?
                        .trim()
                        .to_string(),
                );
            }
            "--since" => since = number(args.next(), "--since")?,
            "--timeout" => timeout = number(args.next(), "--timeout")?,
            "--port" => port = args.next().ok_or("--port needs a name")?,
            "--format" => {
                format = Some(file_format(
                    &args.next().ok_or("--format needs jpeg, png or tiff")?,
                )?);
            }
            "--quality" => {
                let q = number(args.next(), "--quality")?;
                quality = Some(
                    u8::try_from(q)
                        .ok()
                        .filter(|q| (1..=100).contains(q))
                        .ok_or("--quality takes 1 to 100")?,
                );
            }
            "--to" => to = Some(absolute(&args.next().ok_or("--to needs a path")?)?),
            "--again" => again = true,
            "--enabled" => enabled_only = true,
            "--node" => at = Some(args.next().ok_or("--node needs a node name")?),
            "--jobs" => {
                jobs = Some(usize::try_from(number(args.next(), "--jobs")?).unwrap_or(usize::MAX));
            }
            "--set" => {
                let (node, param, v) =
                    setting(&args.next().ok_or("--set needs NODE.PARAM=VALUE")?)?;
                sets.entry(node).or_default().set(&param, value(&v));
            }
            "--region" => area = Some(region(&args.next().ok_or("--region needs X,Y,W,H")?)?),
            "--chart" => chart = Some(args.next().ok_or("--chart needs a chart id")?),
            "--exclude" => exclude.push(args.next().ok_or("--exclude needs a patch name")?),
            "--save" => save = true,
            "--profile-name" => {
                profile_name = Some(args.next().ok_or("--profile-name needs a name")?);
            }
            "--request-id" => request_id = Some(args.next().ok_or("--request-id needs a key")?),
            _ => words.push(arg),
        }
    }
    let socket = socket.ok_or(format!("no socket: pass --socket PATH or set {env}"))?;
    let socket = Address::parse(&socket, token)?;
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let body = if what == "inspect" {
        let request = match words.as_slice() {
            ["state"] => Request::State,
            ["describe", entity] => Request::Describe {
                entity: entity.to_string(),
            },
            ["events"] => Request::Events { since },
            ["wait-event", kind] => Request::WaitEvent {
                kind: kind.to_string(),
                since,
                timeout_ms: timeout,
            },
            ["wait-idle"] => Request::WaitIdle {
                timeout_ms: timeout,
            },
            [] => return Err("inspect needs a request".into()),
            other => return Err(format!("unknown request `{}`", other.join(" "))),
        };
        serde_json::to_value(request)
    } else {
        let request = match words.as_slice() {
            ["render", node] => ControlRequest::Render {
                node: node.to_string(),
                port,
                region: area.ok_or("render needs --region X,Y,W,H")?,
            },
            ["load-source", node, path] => ControlRequest::LoadSource {
                node: node.to_string(),
                path: absolute(path)?,
            },
            ["export", node] => ControlRequest::Export {
                node: node.to_string(),
                port,
                region: area,
                path: to.ok_or("export needs --to PATH")?,
                format: format.ok_or("export needs --format jpeg|png|tiff")?,
                quality,
                params: sets,
                batch: None,
                as_mask: false,
            },
            ["set-param", node, param, v] => ControlRequest::SetParam {
                node: node.to_string(),
                param: param.to_string(),
                value: value(v),
            },
            ["bypass", node, on] => ControlRequest::NodeBypass {
                node: node.to_string(),
                on: match *on {
                    "on" => true,
                    "off" => false,
                    other => return Err(format!("bypass takes on or off, not `{other}`")),
                },
            },
            ["cancel", job] => ControlRequest::Cancel {
                job: job
                    .parse()
                    .map_err(|_| format!("`{job}` is not a job id"))?,
            },
            ["job-cancel", id] => ControlRequest::JobCancel { id: id.to_string() },
            ["pause"] => ControlRequest::Pause,
            ["resume"] => ControlRequest::Resume,
            ["fault", node, kind] => ControlRequest::Fault {
                node: node.to_string(),
                kind: match *kind {
                    "compute" => FaultKind::Compute,
                    "source-read" => FaultKind::SourceRead,
                    other => {
                        return Err(format!("unknown fault `{other}`: compute or source-read"));
                    }
                },
            },
            ["decisions"] => ControlRequest::Decisions,
            ["decision-resolve"] => ControlRequest::DecisionResolve,
            ["decision-accept", node] => ControlRequest::DecisionAccept {
                node: node.to_string(),
                option: 0,
                who: "user".into(),
            },
            ["decision-accept", node, option] => ControlRequest::DecisionAccept {
                node: node.to_string(),
                option: option
                    .parse()
                    .map_err(|_| format!("`{option}` is not an option number"))?,
                who: "user".into(),
            },
            ["decision-decide", node, param, v] => ControlRequest::DecisionDecide {
                node: node.to_string(),
                values: helios_core::Params::new().with(param, value(v)),
                who: "user".into(),
            },
            ["decision-reask", node] => ControlRequest::DecisionReask {
                node: node.to_string(),
            },
            ["workflow-submit", images @ ..] if !images.is_empty() => {
                ControlRequest::WorkflowSubmit {
                    title: None,
                    items: images
                        .iter()
                        .map(|i| {
                            // A library photo (`image:` and its hash) as it is.
                            if i.starts_with("image:") {
                                Ok(RunItem::Path(PathBuf::from(i)))
                            } else {
                                absolute(i).map(RunItem::Path)
                            }
                        })
                        .collect::<Result<_, _>>()?,
                    out: to.ok_or("workflow-submit needs --to DIR")?,
                    format: format.ok_or("workflow-submit needs --format jpeg|png|tiff")?,
                    quality,
                    name: "{stem}.{ext}".into(),
                    node: None,
                    source: None,
                    again,
                    concurrency: jobs,
                }
            }
            ["calibrate-chart", path, a, b, c, d] => ControlRequest::CalibrateChart {
                path: Some(absolute(path)?),
                image: None,
                corners: [point(a)?, point(b)?, point(c)?, point(d)?],
                chart: chart.clone(),
                exclude: exclude.clone(),
                dry_run: !save,
                save,
                name: profile_name.clone(),
            },
            ["import", paths @ ..] if !paths.is_empty() => ControlRequest::LibraryImport {
                paths: paths
                    .iter()
                    .copied()
                    .map(absolute)
                    .collect::<Result<_, _>>()?,
                copy: false,
                into: None,
                rename: None,
                layout: None,
                duplicates: None,
                signals: None,
            },
            ["settings-get", layer] => ControlRequest::SettingsLayerGet {
                layer: layer.to_string(),
            },
            ["settings-set", layer, file] => ControlRequest::SettingsLayerSet {
                layer: layer.to_string(),
                text: if *file == "-" {
                    std::io::read_to_string(std::io::stdin())
                        .map_err(|e| format!("the standard input: {e}"))?
                } else {
                    std::fs::read_to_string(file).map_err(|e| format!("{file}: {e}"))?
                },
            },
            ["workflow-runs"] => ControlRequest::WorkflowRuns,
            ["workflow-items", run] => ControlRequest::WorkflowItems {
                run: run.to_string(),
                node: None,
                state: None,
                offset: 0,
                limit: 100,
            },
            ["workflow-items", run, node] => ControlRequest::WorkflowItems {
                run: run.to_string(),
                node: Some(node.to_string()),
                state: None,
                offset: 0,
                limit: 100,
            },
            ["workflow-forget", run] => ControlRequest::WorkflowForget {
                run: run.to_string(),
            },
            ["workflow-cancel", run, items @ ..] => ControlRequest::WorkflowCancel {
                run: run.to_string(),
                items: run_items(items)?,
                node: at,
            },
            ["workflow-retry", run, items @ ..] => ControlRequest::WorkflowRetry {
                run: run.to_string(),
                items: run_items(items)?,
                node: at,
            },
            ["workflow-prioritize", run, to, items @ ..] if !items.is_empty() => {
                ControlRequest::WorkflowPrioritize {
                    run: run.to_string(),
                    items: run_items(items)?.unwrap_or_default(),
                    to: match *to {
                        "top" => MoveTo::Top,
                        "bottom" => MoveTo::Bottom,
                        other => {
                            return Err(format!(
                                "workflow-prioritize takes top or bottom, not `{other}`"
                            ));
                        }
                    },
                }
            }
            ["workflow-pause", run] => ControlRequest::WorkflowPause {
                run: run.to_string(),
            },
            ["workflow-resume", run] => ControlRequest::WorkflowResume {
                run: run.to_string(),
            },
            ["commands"] => ControlRequest::CommandsList {
                filter: None,
                enabled_only,
            },
            ["commands", filter] => ControlRequest::CommandsList {
                filter: Some(filter.to_string()),
                enabled_only,
            },
            ["run", id] => ControlRequest::CommandRun {
                id: id.to_string(),
                params: serde_json::json!({}),
                origin: "cli".into(),
            },
            ["run", id, params] => ControlRequest::CommandRun {
                id: id.to_string(),
                params: serde_json::from_str(params)
                    .map_err(|e| format!("run takes its params as JSON: {e}"))?,
                origin: "cli".into(),
            },
            [] => return Err("control needs an action".into()),
            other => return Err(format!("unknown action `{}`", other.join(" "))),
        };
        serde_json::to_value(request)
    };
    let mut body = body.expect("requests always serialize");
    // A control request carries a key: sent again with it after an
    // unknown outcome, the node applies it once.
    if what == "control" {
        let key = request_id.unwrap_or_else(helios_inspect::request_ids::new_request_id);
        body["_meta"] = serde_json::json!({ "request_id": key });
    } else if request_id.is_some() {
        return Err("--request-id is for control requests".into());
    }
    Ok(Call { socket, body })
}

/// The `helios-node` executable next to this one.
fn node_bin() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|exe| {
            exe.parent()
                .map(|d| d.join(format!("helios-node{}", std::env::consts::EXE_SUFFIX)))
        })
        .unwrap_or_else(|| PathBuf::from("helios-node"))
}

/// The options of `helios batch`.
fn batch_options(args: &[String]) -> Result<Options, String> {
    let mut args = args.iter().cloned();
    let mut options = Options {
        network: None,
        out: PathBuf::new(),
        format: FileFormat::Jpeg,
        quality: 92,
        jobs: 2,
        name: "{stem}.{ext}".into(),
        sidecar: false,
        vault: None,
        source: None,
        node: None,
        attach: None,
        again: false,
        images: Vec::new(),
    };
    let (mut out, mut socket, mut control) = (None, None, None);
    let mut token = std::env::var("HELIOS_TOKEN").ok();
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or(format!("{arg} needs a value"));
        match arg.as_str() {
            "--network" => options.network = Some(PathBuf::from(value()?)),
            "--out" => out = Some(PathBuf::from(value()?)),
            "--format" => options.format = file_format(&value()?)?,
            "--quality" => {
                options.quality = u8::try_from(number(Some(value()?), "--quality")?)
                    .ok()
                    .filter(|q| (1..=100).contains(q))
                    .ok_or("--quality takes 1 to 100")?;
            }
            "--jobs" => {
                options.jobs = usize::try_from(number(Some(value()?), "--jobs")?)
                    .ok()
                    .filter(|n| *n > 0)
                    .ok_or("--jobs takes a number above 0")?;
            }
            "--name" => options.name = value()?,
            "--sidecar" => options.sidecar = true,
            "--again" => options.again = true,
            "--vault" => options.vault = Some(PathBuf::from(value()?)),
            "--source" => options.source = Some(value()?),
            "--node" => options.node = Some(value()?),
            "--socket" => socket = Some(value()?),
            "--control" => control = Some(value()?),
            "--token-file" => {
                let file = value()?;
                token = Some(
                    std::fs::read_to_string(&file)
                        .map_err(|e| format!("cannot read {file}: {e}"))?
                        .trim()
                        .to_string(),
                );
            }
            flag if flag.starts_with("--") => return Err(format!("unknown option `{flag}`")),
            _ => options.images.push(PathBuf::from(arg)),
        }
    }
    options.out = out.ok_or("batch needs --out DIR")?;
    options.attach = match (socket, control) {
        (Some(s), Some(c)) => Some((
            Address::parse(&s, token.clone())?,
            Address::parse(&c, token)?,
        )),
        (None, None) => None,
        _ => return Err("attaching to a node needs both --socket and --control".into()),
    };
    if options.attach.is_none() && options.network.is_none() {
        return Err("batch needs --network FILE".into());
    }
    if options.images.is_empty() {
        return Err("batch needs images".into());
    }
    Ok(options)
}

/// `helios batch`: see the module documentation.
fn batch(args: &[String]) -> ExitCode {
    let options = match batch_options(args) {
        Ok(o) => o,
        Err(e) => return usage(&e),
    };
    let interrupted = Arc::new(AtomicBool::new(false));
    #[cfg(unix)]
    for signal in [signal_hook::consts::SIGINT, signal_hook::consts::SIGTERM] {
        if let Err(e) = signal_hook::flag::register(signal, interrupted.clone()) {
            eprintln!("helios: cannot watch for interrupts: {e}");
            return ExitCode::from(1);
        }
    }
    let mut out = std::io::stdout();
    let emit = |line: &serde_json::Value| {
        // A closed stdout must not stop the batch.
        let _ = writeln!(out, "{line}");
        let _ = out.flush();
    };
    match helios_node::batch::run(&options, &node_bin(), &interrupted, emit) {
        Ok(Outcome::Done) => ExitCode::SUCCESS,
        Ok(Outcome::Failed) => ExitCode::from(1),
        Ok(Outcome::Interrupted) => ExitCode::from(130),
        Err(e) => {
            eprintln!("helios: {e}");
            ExitCode::from(if e.key == helios_node::batch::UNREACHABLE {
                3
            } else {
                1
            })
        }
    }
}

/// A client of the node holding `vault` (or of the node `--node` or
/// `HELIOS_NODE` names), started on the vault when none holds it: the
/// CLI never opens the vault itself. Exit code 3 when it cannot.
fn vault_client(vault: Option<&std::path::Path>, node: Option<&str>) -> Result<Client, ExitCode> {
    match helios_node::connect::connect(vault, node, &node_bin(), "cli") {
        Ok(connected) => Ok(connected.client),
        Err(e) => {
            eprintln!("helios: {e}");
            Err(ExitCode::from(3))
        }
    }
}

/// Runs `method` on the node and waits for its answer; with `interrupt`,
/// Ctrl-C or SIGTERM asks the node to stop the call (`$/cancel`).
fn on_node(
    client: &Client,
    method: &str,
    params: serde_json::Value,
    interrupt: bool,
) -> Result<serde_json::Value, rpc::Error> {
    on_node_keyed(client, method, params, interrupt, None)
}

/// As [`on_node`], the call keyed `request_id` when given: sent again
/// with it, the node applies it once.
fn on_node_keyed(
    client: &Client,
    method: &str,
    params: serde_json::Value,
    interrupt: bool,
    request_id: Option<&str>,
) -> Result<serde_json::Value, rpc::Error> {
    let pending = match request_id {
        Some(key) => client.call_keyed(method, params, key),
        None => client.call(method, params),
    };
    if !interrupt {
        return pending.wait();
    }
    let interrupted = interrupt_flag();
    let mut asked = false;
    loop {
        if let Some(answer) = pending.wait_timeout(std::time::Duration::from_millis(100)) {
            return answer;
        }
        if !asked && interrupted.load(std::sync::atomic::Ordering::SeqCst) {
            client.cancel(&pending);
            asked = true;
        }
    }
}

/// Set once Ctrl-C or SIGTERM is heard.
fn interrupt_flag() -> Arc<AtomicBool> {
    let interrupted = Arc::new(AtomicBool::new(false));
    #[cfg(unix)]
    for signal in [signal_hook::consts::SIGINT, signal_hook::consts::SIGTERM] {
        if let Err(e) = signal_hook::flag::register(signal, interrupted.clone()) {
            eprintln!("helios: cannot watch for interrupts: {e}");
        }
    }
    interrupted
}

/// How a settled promise ends the command: 0 done, 130 cancelled, 1
/// failed.
fn settled_code(promise: &serde_json::Value) -> ExitCode {
    match promise["state"].as_str() {
        Some("done") => ExitCode::SUCCESS,
        Some("cancelled") => ExitCode::from(130),
        _ => ExitCode::from(1),
    }
}

/// Whether `promise` is still to settle (`pending` or `running`).
fn unsettled(promise: &serde_json::Value) -> bool {
    matches!(promise["state"].as_str(), Some("pending" | "running"))
}

/// One progress line of a running promise: its label, `done/total` and
/// its note.
fn progress_text(promise: &serde_json::Value) -> String {
    use std::fmt::Write as _;
    let mut text = promise["label"].as_str().unwrap_or("Working").to_string();
    if let Some(done) = promise["done"].as_u64() {
        let _ = match promise["total"].as_u64() {
            Some(total) => write!(text, ": {done}/{total}"),
            None => write!(text, ": {done}"),
        };
    }
    if let Some(note) = promise["note"].as_str().filter(|n| !n.is_empty()) {
        text.push(' ');
        text.push_str(note);
    }
    text
}

/// Waits for promise `id` to settle (`promises.wait`) and answers it
/// settled. On a terminal, its progress is shown on stderr. Ctrl-C asks
/// the node to cancel it (`promises.cancel`) and the wait goes on until
/// it settles `cancelled`.
fn settle(client: &Client, id: &serde_json::Value) -> Result<serde_json::Value, String> {
    use std::sync::atomic::Ordering;
    let progress = std::io::IsTerminal::is_terminal(&std::io::stderr());
    let timeout_ms = if progress { 500 } else { 600_000 };
    let interrupted = interrupt_flag();
    let mut cancelled = false;
    let mut shown = false;
    let settled = loop {
        let pending = client.call(
            "promises.wait",
            serde_json::json!({ "id": id, "timeout_ms": timeout_ms }),
        );
        let answer = loop {
            if let Some(answer) = pending.wait_timeout(std::time::Duration::from_millis(100)) {
                break answer;
            }
            if !cancelled && interrupted.load(Ordering::SeqCst) {
                client.cancel(&pending);
            }
        };
        if !cancelled && interrupted.load(Ordering::SeqCst) {
            // Ctrl-C: the import stops before its next file, a copy
            // under way removed; the files done stay imported.
            cancelled = true;
            on_node(
                client,
                "promises.cancel",
                serde_json::json!({ "id": id }),
                false,
            )
            .map_err(|e| e.message)?;
            continue;
        }
        let answer = answer.map_err(|e| e.message)?;
        if answer["settled"] == true {
            break answer["promise"].clone();
        }
        if progress {
            eprint!("\r\x1b[2K{}", progress_text(&answer["promise"]));
            shown = true;
        }
    };
    if shown {
        eprint!("\r\x1b[2K");
    }
    Ok(settled)
}

/// Prints one JSON line.
fn line(value: &serde_json::Value) {
    let mut out = std::io::stdout();
    let _ = writeln!(out, "{value}");
    let _ = out.flush();
}

/// A path given on the command line, made absolute for the node.
fn absolute_text(text: &str) -> Result<String, String> {
    std::path::absolute(text)
        .map(|p| p.display().to_string())
        .map_err(|e| format!("{text}: {e}"))
}

/// `helios import-darktable --vault FILE PATH...`: see
/// `helios_node::darktable::import`, run by the vault's node
/// (`library.importDarktable`).
fn import_darktable(args: &[String]) -> ExitCode {
    let (mut vault, mut node) = (None, None);
    let mut paths = Vec::new();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--vault" | "--node" => match args.next() {
                Some(v) if arg == "--vault" => vault = Some(PathBuf::from(v)),
                Some(v) => node = Some(v.clone()),
                None => return usage(&format!("{arg} needs a value")),
            },
            flag if flag.starts_with("--") => return usage(&format!("unknown option `{flag}`")),
            _ => match absolute_text(arg) {
                Ok(path) => paths.push(path),
                Err(e) => return usage(&e),
            },
        }
    }
    if vault.is_none() && helios_node::connect::explicit(node.as_deref()).is_none() {
        return usage("import-darktable needs --vault FILE");
    }
    if paths.is_empty() {
        return usage("import-darktable needs folders or images");
    }
    let client = match vault_client(vault.as_deref(), node.as_deref()) {
        Ok(c) => c,
        Err(code) => return code,
    };
    match on_node(
        &client,
        "library.importDarktable",
        serde_json::json!({ "paths": paths }),
        false,
    ) {
        Ok(answer) => {
            for file in answer["files"].as_array().into_iter().flatten() {
                line(file);
            }
            for w in answer["warnings"].as_array().into_iter().flatten() {
                eprintln!(
                    "helios import-darktable: {}: {}",
                    w["path"].as_str().unwrap_or_default(),
                    w["warning"].as_str().unwrap_or_default()
                );
            }
            if answer["kept"] == true {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(1)
            }
        }
        Err(e) => {
            eprintln!("helios: {}", e.message);
            ExitCode::from(1)
        }
    }
}

/// What `helios import` was asked: the vault, the node,
/// `library.import`'s params, and whether to wait for the outcome.
struct ImportArgs {
    vault: Option<PathBuf>,
    node: Option<String>,
    params: serde_json::Value,
    wait: bool,
}

/// The options of `helios import`. One folder or card is imported by
/// rule (`all`, or `new` with `--new`); several sources, or files, as
/// the rule's items.
fn import_options(args: &[String]) -> Result<ImportArgs, String> {
    let (mut vault, mut node) = (None, None);
    let (mut wait, mut new) = (true, false);
    let mut sources = Vec::new();
    let mut params = serde_json::Map::new();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or(format!("{arg} needs a value"));
        match arg.as_str() {
            "--vault" => vault = Some(PathBuf::from(value()?)),
            "--node" => node = Some(value()?.clone()),
            "--copy" => {
                params.insert("copy".into(), true.into());
            }
            "--reference" => {
                params.insert("copy".into(), false.into());
            }
            "--into" => {
                params.insert("into".into(), absolute_text(value()?)?.into());
                params.insert("copy".into(), true.into());
            }
            "--rename" => {
                let pattern = value()?;
                helios_library::rename::Pattern::parse(pattern)?;
                params.insert("rename".into(), pattern.clone().into());
            }
            "--layout" => {
                let layout = value()?;
                helios_library::import::Layout::parse(layout)?;
                params.insert("layout".into(), layout.clone().into());
            }
            "--duplicates" => {
                let duplicates = value()?;
                helios_library::import::Duplicates::parse(duplicates)?;
                params.insert("duplicates".into(), duplicates.clone().into());
            }
            "--no-signals" => {
                params.insert("signals".into(), false.into());
            }
            // Waiting is the default; `--wait` is kept for scripts.
            "--wait" => wait = true,
            "--no-wait" => wait = false,
            "--new" => new = true,
            flag if flag.starts_with("--") => return Err(format!("unknown option `{flag}`")),
            _ => sources.push(serde_json::Value::from(absolute_text(arg)?)),
        }
    }
    if sources.is_empty() {
        return Err("import needs folders, cards or files".into());
    }
    if vault.is_none() && helios_node::connect::explicit(node.as_deref()).is_none() {
        return Err("import needs --vault FILE".into());
    }
    let one_place = match sources.as_slice() {
        [one] => one
            .as_str()
            .is_some_and(|s| std::path::Path::new(s).is_dir()),
        _ => false,
    };
    if one_place {
        params.insert("source".into(), sources.remove(0));
        params.insert("rule".into(), if new { "new" } else { "all" }.into());
    } else {
        if new {
            params.insert("duplicates".into(), "skip".into());
        }
        params.insert("rule".into(), serde_json::json!({ "items": sources }));
    }
    Ok(ImportArgs {
        vault,
        node,
        params: serde_json::Value::Object(params),
        wait,
    })
}

/// `helios import`: see `helios_library::import`, run by the vault's node
/// (`library.import`), which answers with a promise. It waits for the
/// promise to settle (its progress on stderr, on a terminal), then
/// prints the files that failed and `{"report": ...}`. With `--no-wait`
/// the promise is printed at once and the import goes on in the node.
fn import(args: &[String]) -> ExitCode {
    let ImportArgs {
        vault,
        node,
        params,
        wait,
    } = match import_options(args) {
        Ok(p) => p,
        Err(e) => return usage(&e),
    };
    let client = match vault_client(vault.as_deref(), node.as_deref()) {
        Ok(c) => c,
        Err(code) => return code,
    };
    let promise = match on_node(&client, "library.import", params, false) {
        Ok(answer) => answer["promise"].clone(),
        Err(e) => {
            eprintln!("helios: {}", e.message);
            return ExitCode::from(1);
        }
    };
    if !wait {
        line(&serde_json::json!({ "promise": promise }));
        return ExitCode::SUCCESS;
    }
    let settled = match settle(&client, &promise["id"]) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("helios: {e}");
            return ExitCode::from(1);
        }
    };
    let id = &promise["id"];
    let result = &settled["result"];
    for file in result["failed"].as_array().into_iter().flatten() {
        line(file);
    }
    match settled["state"].as_str() {
        Some("done") => {
            let report = &result["report"];
            line(&serde_json::json!({
                "report": report, "promise": id, "history": result["history"],
            }));
            if report["failed"].as_u64().unwrap_or(0) == 0 {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(1)
            }
        }
        Some("cancelled") => {
            line(&serde_json::json!({ "promise": settled }));
            ExitCode::from(130)
        }
        _ => {
            eprintln!(
                "helios: import failed: {}",
                settled["reason"].as_str().unwrap_or("unknown")
            );
            ExitCode::from(1)
        }
    }
}

/// An image named on the command line: its id, or a file (made absolute
/// for the node, which knows it).
fn image_named(text: &str) -> Result<String, String> {
    if helios_vault::ImageId::from_hex(text).is_ok() {
        return Ok(text.to_string());
    }
    absolute_text(text)
}

/// The options of `helios stacks`.
#[derive(Default)]
struct StacksArgs {
    vault: Option<PathBuf>,
    node: Option<String>,
    words: Vec<String>,
    top: Option<String>,
    resolver: Option<String>,
    groups: Option<Vec<usize>>,
    window: Option<f64>,
    distance: Option<u32>,
}

fn stacks_args(args: &[String]) -> Result<StacksArgs, String> {
    let mut parsed = StacksArgs::default();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or(format!("{arg} needs a value"));
        match arg.as_str() {
            "--vault" => parsed.vault = Some(PathBuf::from(value()?)),
            "--node" => parsed.node = Some(value()?.clone()),
            "--top" => parsed.top = Some(value()?.clone()),
            "--resolver" => parsed.resolver = Some(value()?.clone()),
            "--window" => {
                parsed.window = Some(
                    value()?
                        .parse()
                        .map_err(|_| "--window takes seconds".to_string())?,
                );
            }
            "--distance" => {
                parsed.distance = Some(
                    value()?
                        .parse()
                        .map_err(|_| "--distance takes a number of bits".to_string())?,
                );
            }
            "--groups" => {
                parsed.groups = Some(
                    value()?
                        .split(',')
                        .map(|g| g.trim().parse::<usize>())
                        .collect::<Result<Vec<_>, _>>()
                        .map_err(|_| "--groups takes numbers: 0,2".to_string())?,
                );
            }
            flag if flag.starts_with("--") => return Err(format!("unknown option `{flag}`")),
            _ => parsed.words.push(arg.clone()),
        }
    }
    Ok(parsed)
}

/// `helios stacks`: see the module documentation; each run by the
/// vault's node (`library.stacks.*`), the answer's value printed.
fn stacks(args: &[String]) -> ExitCode {
    use serde_json::json;
    let parsed = match stacks_args(args) {
        Ok(p) => p,
        Err(e) => return usage(&e),
    };
    if parsed.vault.is_none() && helios_node::connect::explicit(parsed.node.as_deref()).is_none() {
        return usage("stacks needs --vault FILE");
    }
    let images = |names: &[&str]| -> Result<Vec<String>, String> {
        names.iter().map(|n| image_named(n)).collect()
    };
    let words: Vec<&str> = parsed.words.iter().map(String::as_str).collect();
    let call: Result<(&str, serde_json::Value, &str), String> = match words.as_slice() {
        ["list"] => Ok(("library.stacks.list", json!({}), "stacks")),
        ["create", members @ ..] if !members.is_empty() => images(members).and_then(|ids| {
            let top = parsed.top.as_deref().map(image_named).transpose()?;
            Ok((
                "library.stacks.create",
                json!({ "images": ids, "top": top }),
                "stack",
            ))
        }),
        ["dissolve", id] => Ok(("library.stacks.dissolve", json!({ "stack": id }), "stack")),
        ["expand", id] => Ok((
            "library.stacks.expand",
            json!({ "stack": id, "expanded": true }),
            "stack",
        )),
        ["collapse", id] => Ok((
            "library.stacks.expand",
            json!({ "stack": id, "expanded": false }),
            "stack",
        )),
        ["top", id, image] => image_named(image).map(|image| {
            (
                "library.stacks.top",
                json!({ "stack": id, "image": image }),
                "stack",
            )
        }),
        ["suggest", selection @ ..] => images(selection).map(|ids| {
            (
                "library.stacks.suggest",
                json!({ "images": ids, "resolver": parsed.resolver,
                        "window": parsed.window, "distance": parsed.distance }),
                "decision",
            )
        }),
        ["accept", id] => Ok((
            "library.stacks.accept",
            json!({ "decision": id, "groups": parsed.groups }),
            "decision",
        )),
        ["decline", id] => Ok((
            "library.stacks.decline",
            json!({ "decision": id }),
            "decision",
        )),
        ["decisions"] => Ok(("library.stacks.decisions", json!({}), "decisions")),
        _ => {
            return usage(
                "stacks takes: list | create IMAGE... | dissolve STACK | expand STACK | collapse STACK | top STACK IMAGE | suggest [IMAGE...] | accept DECISION | decline DECISION | decisions",
            );
        }
    };
    let (method, params, field) = match call {
        Ok(call) => call,
        Err(e) => {
            eprintln!("helios: {e}");
            return ExitCode::from(1);
        }
    };
    let client = match vault_client(parsed.vault.as_deref(), parsed.node.as_deref()) {
        Ok(c) => c,
        Err(code) => return code,
    };
    match on_node(&client, method, params, false) {
        Ok(answer) => {
            out!(
                "{}",
                serde_json::to_string_pretty(&answer[field]).expect("JSON values serialize")
            );
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("helios: {}", e.message);
            ExitCode::from(1)
        }
    }
}

/// The options of `helios commands` and `helios run`.
#[derive(Default)]
struct CommandArgs {
    vault: Option<PathBuf>,
    node: Option<String>,
    window: Option<String>,
    filter: Option<String>,
    scope: Option<String>,
    enabled: bool,
    json: Option<serde_json::Value>,
    params: serde_json::Map<String, serde_json::Value>,
    words: Vec<String>,
    request_id: Option<String>,
    /// `helios run` answers a promise at once, unsettled (`--no-wait`).
    no_wait: bool,
}

fn command_args(args: &[String]) -> Result<CommandArgs, String> {
    let mut parsed = CommandArgs::default();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let mut value = || args.next().cloned().ok_or(format!("{arg} needs a value"));
        match arg.as_str() {
            "--vault" => parsed.vault = Some(PathBuf::from(value()?)),
            "--node" => parsed.node = Some(value()?),
            "--window" => parsed.window = Some(value()?),
            "--filter" => parsed.filter = Some(value()?),
            "--scope" => parsed.scope = Some(value()?),
            "--request-id" => parsed.request_id = Some(value()?),
            "--enabled" => parsed.enabled = true,
            "--no-wait" => parsed.no_wait = true,
            "--json" => {
                let params: serde_json::Value = serde_json::from_str(&value()?)
                    .map_err(|e| format!("--json takes a JSON object: {e}"))?;
                if !params.is_object() {
                    return Err("--json takes a JSON object".into());
                }
                parsed.json = Some(params);
            }
            "--param" => {
                let pair = value()?;
                let (key, text) = pair.split_once('=').ok_or("--param takes KEY=VALUE")?;
                // A number, a boolean, an object... else the text itself.
                let value = serde_json::from_str(text)
                    .unwrap_or_else(|_| serde_json::Value::String(text.to_string()));
                parsed.params.insert(key.to_string(), value);
            }
            flag if flag.starts_with("--") => return Err(format!("unknown option `{flag}`")),
            _ => parsed.words.push(arg.clone()),
        }
    }
    Ok(parsed)
}

/// `helios commands` and `helios run`: the vault's node lists or runs
/// its commands (`commands.list`, `command.run`), the answer printed.
fn commands(verb: &str, args: &[String]) -> ExitCode {
    use serde_json::json;
    let parsed = match command_args(args) {
        Ok(p) => p,
        Err(e) => return usage(&e),
    };
    if parsed.vault.is_none() && helios_node::connect::explicit(parsed.node.as_deref()).is_none() {
        return usage(&format!("{verb} needs --vault FILE or --node ADDRESS"));
    }
    let (method, params) = match (verb, parsed.words.as_slice()) {
        ("commands", []) => (
            "commands.list",
            json!({ "window": parsed.window, "filter": parsed.filter,
                    "enabled_only": parsed.enabled }),
        ),
        ("run", [id]) => {
            let mut params = parsed.json.clone().unwrap_or_else(|| json!({}));
            for (key, value) in &parsed.params {
                params[key] = value.clone();
            }
            let mut call = json!({ "id": id, "params": params, "origin": "cli" });
            for (key, value) in [("window", &parsed.window), ("scope", &parsed.scope)] {
                if let Some(value) = value {
                    call[key] = json!(value);
                }
            }
            ("command.run", call)
        }
        ("batch-run", []) => {
            let Some(mut batch) = parsed.json.clone() else {
                return usage("batch-run takes --json '{\"steps\": [...]}'");
            };
            batch["origin"] = json!("cli");
            if let Some(window) = &parsed.window {
                batch["window"] = json!(window);
            }
            ("command.batch", batch)
        }
        ("batch-run", _) => return usage("batch-run takes no words: its steps go in --json"),
        ("commands", _) => return usage("commands takes no words, only options"),
        _ => return usage("run takes one command id"),
    };
    let mut params = params;
    if let Some(fields) = params.as_object_mut() {
        fields.retain(|_, v| !v.is_null());
    }
    let client = match vault_client(parsed.vault.as_deref(), parsed.node.as_deref()) {
        Ok(c) => c,
        Err(code) => return code,
    };
    // A run carries a key: sent again with it after an unknown outcome,
    // the node applies it once.
    let key = (method != "commands.list").then(|| {
        parsed
            .request_id
            .clone()
            .unwrap_or_else(helios_inspect::request_ids::new_request_id)
    });
    match on_node_keyed(&client, method, params, key.is_some(), key.as_deref()) {
        Ok(mut answer) => {
            // A command answering with a promise (an import by rule) is
            // waited for, its settled promise printed in its place.
            if method == "command.run" && !parsed.no_wait && unsettled(&answer["promise"]) {
                match settle(&client, &answer["promise"]["id"]) {
                    Ok(settled) => answer["promise"] = settled,
                    Err(e) => {
                        eprintln!("helios: {e}");
                        return ExitCode::from(1);
                    }
                }
                out!(
                    "{}",
                    serde_json::to_string_pretty(&answer).expect("JSON values serialize")
                );
                return settled_code(&answer["promise"]);
            }
            out!(
                "{}",
                serde_json::to_string_pretty(&answer).expect("JSON values serialize")
            );
            // A batch with a failed step, its results printed.
            if answer["failed"].as_u64().is_some_and(|n| n > 0) && method == "command.batch" {
                return ExitCode::from(1);
            }
            ExitCode::SUCCESS
        }
        Err(e) if e.code == rpc::code::OUTCOME_UNKNOWN => {
            eprintln!("helios: {}", e.message);
            resend_hint(key.as_deref());
            ExitCode::from(4)
        }
        Err(e) => {
            eprintln!("helios: {}", e.message);
            ExitCode::from(1)
        }
    }
}

/// Whether `helios run`'s words are a chain: steps between `--`, or a
/// script (`--file`).
fn is_chain(args: &[String]) -> bool {
    args.iter().any(|a| a == "--" || a == "--file")
}

/// The options and steps of a chain (`helios run STEP -- STEP…`).
#[derive(Default)]
struct ChainArgs {
    vault: Option<PathBuf>,
    node: Option<String>,
    window: Option<String>,
    request_id: Option<String>,
    file: Option<String>,
    keep_going: bool,
    json_lines: bool,
    groups: Vec<Vec<String>>,
}

fn chain_args(args: &[String]) -> Result<ChainArgs, String> {
    let mut parsed = ChainArgs {
        groups: vec![Vec::new()],
        ..ChainArgs::default()
    };
    let mut words = args.iter();
    while let Some(arg) = words.next() {
        let mut value = || words.next().cloned().ok_or(format!("{arg} needs a value"));
        match arg.as_str() {
            "--" => parsed.groups.push(Vec::new()),
            "--vault" => parsed.vault = Some(PathBuf::from(value()?)),
            "--node" => parsed.node = Some(value()?),
            "--window" => parsed.window = Some(value()?),
            "--request-id" => parsed.request_id = Some(value()?),
            "--file" => parsed.file = Some(value()?),
            "--keep-going" => parsed.keep_going = true,
            "--json" => parsed.json_lines = true,
            flag if flag.starts_with("--") => return Err(format!("unknown option `{flag}`")),
            _ => parsed
                .groups
                .last_mut()
                .expect("one group")
                .push(arg.clone()),
        }
    }
    Ok(parsed)
}

/// A chain's steps: from its words, or its script.
fn chain_steps(parsed: &ChainArgs) -> Result<Vec<helios_node::chain::Step>, String> {
    use helios_node::chain;
    let steps = match &parsed.file {
        Some(_) if parsed.groups.iter().any(|g| !g.is_empty()) => {
            return Err("run takes its steps as words or from --file, not both".into());
        }
        Some(path) => {
            let text = if path == "-" {
                let mut text = String::new();
                std::io::Read::read_to_string(&mut std::io::stdin(), &mut text).map(|_| text)
            } else {
                std::fs::read_to_string(path)
            };
            chain::script(&text.map_err(|e| format!("cannot read {path}: {e}"))?)?
        }
        None => chain::from_words(&parsed.groups)?,
    };
    if steps.is_empty() {
        return Err("run's script holds no step".into());
    }
    if steps.len() > helios_inspect::batch::MAX_STEPS {
        return Err(format!(
            "run takes at most {} steps",
            helios_inspect::batch::MAX_STEPS
        ));
    }
    Ok(steps)
}

/// `helios run STEP -- STEP…` or `helios run --file SCRIPT|-`: the steps
/// run in order as one `command.batch` (`helios_node::chain`), one line
/// per step. Exit 1 when a step failed, 4 when the outcome is unknown,
/// 130 when interrupted.
fn run_chain(args: &[String]) -> ExitCode {
    use helios_node::chain;
    let parsed = match chain_args(args) {
        Ok(p) => p,
        Err(e) => return usage(&e),
    };
    if parsed.vault.is_none() && helios_node::connect::explicit(parsed.node.as_deref()).is_none() {
        return usage("run needs --vault FILE or --node ADDRESS");
    }
    let steps = match chain_steps(&parsed) {
        Ok(s) => s,
        Err(e) => return usage(&e),
    };
    let key = parsed
        .request_id
        .clone()
        .unwrap_or_else(helios_inspect::request_ids::new_request_id);
    if key.is_empty() || key.len() > chain::LONGEST_KEY {
        return usage(&format!(
            "--request-id takes 1 to {} bytes",
            chain::LONGEST_KEY
        ));
    }
    let mut batch = chain::batch(&steps, parsed.keep_going, Some(&key));
    if let Some(window) = &parsed.window {
        batch["window"] = serde_json::json!(window);
    }
    let client = match vault_client(parsed.vault.as_deref(), parsed.node.as_deref()) {
        Ok(c) => c,
        Err(code) => return code,
    };
    // The steps are keyed, not the batch: run again with the same key,
    // the steps that ran answer `already_applied` and the others run.
    let answer = match on_node(&client, helios_inspect::batch::METHOD, batch, true) {
        Ok(answer) => answer,
        Err(e) if e.code == rpc::code::OUTCOME_UNKNOWN => {
            eprintln!("helios: {}", e.message);
            eprintln!(
                "helios: or run the same steps again with --request-id {key}: the steps that ran answer \"already_applied\" and are not applied twice"
            );
            return ExitCode::from(4);
        }
        Err(e) => {
            eprintln!("helios: {}", e.message);
            return ExitCode::from(1);
        }
    };
    let mut out = std::io::stdout().lock();
    for (n, result) in answer["steps"].as_array().into_iter().flatten().enumerate() {
        let line = if parsed.json_lines {
            chain::json_line(n + 1, result)
        } else {
            chain::human_line(n + 1, result)
        };
        let _ = writeln!(out, "{line}");
    }
    if !parsed.json_lines {
        let _ = writeln!(
            out,
            "{} ran, {} failed, {} skipped",
            answer["ran"], answer["failed"], answer["skipped"]
        );
    }
    if answer["cancelled"] == true {
        ExitCode::from(130)
    } else if answer["failed"].as_u64().is_some_and(|n| n > 0) {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}

/// `helios sandbox new DIR [--network FILE] | start DIR | stop DIR | clean DIR`.
fn sandbox(args: &[String]) -> ExitCode {
    use helios_node::sandbox;

    let node_bin = node_bin();
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = match words.as_slice() {
        ["new", dir] => sandbox::create(dir.as_ref(), None)
            .map(|s| serde_json::to_value(s).expect("state serializes")),
        ["new", dir, "--network", file] => std::fs::read_to_string(file)
            .map_err(|e| format!("cannot read {file}: {e}"))
            .and_then(|network| sandbox::create(dir.as_ref(), Some(&network)))
            .map(|s| serde_json::to_value(s).expect("state serializes")),
        ["start", dir] => sandbox::start(dir.as_ref(), &node_bin)
            .map(|s| serde_json::to_value(s).expect("state serializes")),
        ["stop", dir] => {
            sandbox::stop(dir.as_ref()).map(|ran| serde_json::json!({ "stopped": ran }))
        }
        ["clean", dir] => {
            sandbox::clean(dir.as_ref()).map(|()| serde_json::json!({ "removed": dir }))
        }
        _ => {
            return usage(
                "sandbox takes: new DIR [--network FILE] | start DIR | stop DIR | clean DIR",
            );
        }
    };
    match result {
        Ok(answer) => {
            out!(
                "{}",
                serde_json::to_string_pretty(&answer).expect("JSON values serialize")
            );
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("helios: {e}");
            ExitCode::from(1)
        }
    }
}

/// `helios doctor display`: what the display offers, as JSON; `helios
/// doctor ai`: the AI report.
fn doctor(args: &[String]) -> ExitCode {
    match args {
        [what] if what == "display" => {
            let offer = helios_display::probe();
            let screens = helios_display::screens();
            let report = serde_json::json!({
                "session": offer.session,
                "color_management": offer.color_management,
                "error": offer.error,
                "viewport": helios_display::drawn(&offer),
                "screens": screens.as_ref().ok().map(|all| all
                    .iter()
                    .map(|s| serde_json::json!({ "description": s, "shows": s.shows() }))
                    .collect::<Vec<_>>()),
                "screens_error": screens.err(),
            });
            out!(
                "{}",
                serde_json::to_string_pretty(&report).expect("JSON values serialize")
            );
            ExitCode::SUCCESS
        }
        [what] if what == "ai" => {
            match helios_ai::Ai::open(helios_ai::store::Paths::default_for_user()) {
                Ok(ai) => {
                    out!(
                        "{}",
                        serde_json::to_string_pretty(&ai.doctor()).expect("JSON values serialize")
                    );
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("helios: the AI service: {e}");
                    ExitCode::from(1)
                }
            }
        }
        [what, rest @ ..] if what == "plugins" => doctor_plugins(rest),
        _ => usage("doctor takes `display`, `ai` or `plugins`"),
    }
}

/// `helios report`: read-only reports on a library, from its node.
fn report(args: &[String]) -> ExitCode {
    use helios_node::report;
    let words = helios_node::words::Words::from_env(|n| std::env::var(n).ok());
    let (mut vault, mut node, mut json, mut list, mut limit) = (None, None, false, false, 50);
    let (mut local, mut cross) = (false, false);
    let mut names = None;
    let mut words_in = args.iter();
    while let Some(word) = words_in.next() {
        match word.as_str() {
            "--vault" => match words_in.next() {
                Some(v) => vault = Some(PathBuf::from(v)),
                None => return usage("--vault takes a FILE"),
            },
            "--node" => match words_in.next() {
                Some(n) => node = Some(n.clone()),
                None => return usage("--node takes an ADDRESS"),
            },
            "--json" => json = true,
            "--list" => list = true,
            "--local" => local = true,
            "--cross" => cross = true,
            "--limit" => match number(words_in.next().cloned(), "--limit") {
                Ok(n) if n > 0 => limit = usize::try_from(n).unwrap_or(usize::MAX),
                Ok(_) => return usage("--limit needs a number above 0"),
                Err(e) => return usage(&e),
            },
            other if other.starts_with("--") => {
                return usage(&format!("report: unknown option `{other}`"));
            }
            other if names.is_none() => names = Some(other.to_string()),
            other => return usage(&format!("report: one list of names, got `{other}` too")),
        }
    }
    if list {
        for line in report::list(&words) {
            out!("{line}");
        }
        return ExitCode::SUCCESS;
    }
    let asked = match report::parse(names.as_deref().unwrap_or_default()) {
        Ok(asked) => asked,
        Err(m) => return usage(&words.text(&m)),
    };
    let vault = match vault {
        Some(v) => Some(v),
        None if helios_node::connect::explicit(node.as_deref()).is_some() => None,
        None => helios_node_core::reset::Places::from_env(|n| std::env::var(n).ok(), None)
            .map(|p| p.data.join("library.db")),
    };
    let client = match vault_client(vault.as_deref(), node.as_deref()) {
        Ok(c) => c,
        Err(code) => return code,
    };
    // Both or neither: every duplicate.
    let scope = match (local, cross) {
        (true, false) => report::Scope::Local,
        (false, true) => report::Scope::Cross,
        _ => report::Scope::All,
    };
    let options = report::Options { scope, limit };
    let facts: report::Facts = report::needs(&asked)
        .into_iter()
        .map(|command| {
            let call = serde_json::json!({ "id": command, "origin": "cli",
                                           "params": report::params_of(command, &options) });
            let answer = client
                .call("command.run", call)
                .wait()
                .map_err(|e| e.message);
            (command, answer)
        })
        .collect();
    let built = report::run(&asked, &facts, &words, limit);
    if json {
        out!(
            "{}",
            serde_json::to_string_pretty(&built.json).expect("JSON values serialize")
        );
    } else {
        for line in &built.text {
            out!("{line}");
        }
    }
    if built.problem {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}

/// The desktop's command answering its plugin tool refusals.
const REFUSALS_COMMAND: &str = "helios.plugins.refusals";

/// What `doctor plugins` says with no desktop to ask.
const NO_DESKTOP: &str = "no desktop running: plugin refusals unknown";

/// `helios doctor plugins`: the running desktop's plugin tool refusals.
fn doctor_plugins(args: &[String]) -> ExitCode {
    let (mut vault, mut node) = (None, None);
    let mut words = args.iter();
    while let Some(word) = words.next() {
        match word.as_str() {
            "--vault" => match words.next() {
                Some(v) => vault = Some(PathBuf::from(v)),
                None => return usage("--vault takes a FILE"),
            },
            "--node" => match words.next() {
                Some(n) => node = Some(n.clone()),
                None => return usage("--node takes an ADDRESS"),
            },
            other => return usage(&format!("doctor plugins: unknown `{other}`")),
        }
    }
    let answer = desktop_client(vault, node.as_deref()).and_then(|client| {
        client
            .call(
                "command.run",
                serde_json::json!({ "id": REFUSALS_COMMAND, "origin": "cli", "params": {} }),
            )
            .wait()
            .ok()
    });
    out!(
        "{}",
        serde_json::to_string_pretty(&plugins_report(answer.as_ref()))
            .expect("JSON values serialize")
    );
    ExitCode::SUCCESS
}

/// A client of the desktop holding the library (`vault`, else the
/// default one), or of the endpoint `node` names: found through its
/// rendezvous file, none started. `None` when none answers.
fn desktop_client(vault: Option<PathBuf>, node: Option<&str>) -> Option<Client> {
    if let Some(address) = helios_node::connect::explicit(node) {
        let token = std::env::var(helios_node::connect::TOKEN_ENV).ok();
        let address = Address::parse(&address, token).ok()?;
        return Client::connect(&address).ok().map(|c| c.with_origin("cli"));
    }
    let library = match vault {
        Some(v) => std::path::absolute(&v).unwrap_or(v),
        None => helios_node_core::reset::Places::from_env(|n| std::env::var(n).ok(), None)?
            .data
            .join("library.db"),
    };
    let files = helios_inspect::discovery::files(&library);
    let rendezvous = helios_inspect::discovery::Rendezvous::read(&files.rendezvous).ok()??;
    let client = Client::connect(&rendezvous.address().ok()?).ok()?;
    Some(client.with_origin("cli"))
}

/// `doctor plugins`' report from the desktop's answer: its refusals, or
/// [`NO_DESKTOP`] when no desktop answered (none running, or a node
/// without a window).
fn plugins_report(answer: Option<&serde_json::Value>) -> serde_json::Value {
    match answer
        .and_then(|a| a.get("refusals"))
        .and_then(|r| r.as_array())
    {
        Some(refusals) => {
            let lines: Vec<String> = refusals
                .iter()
                .map(|r| {
                    let text = |k: &str| r[k].as_str().unwrap_or("?").to_owned();
                    format!(
                        "plugin `{}`, tool `{}`: {} (since {})",
                        text("plugin"),
                        text("tool"),
                        text("reason"),
                        text("at")
                    )
                })
                .collect();
            serde_json::json!({ "desktop": true, "refusals": refusals, "said": lines })
        }
        None => serde_json::json!({ "desktop": false, "refusals": null, "said": [NO_DESKTOP] }),
    }
}

/// After an unknown outcome, says how to send the request again safely:
/// with its key, which the node applies once.
fn resend_hint(request_id: Option<&str>) {
    if let Some(key) = request_id {
        eprintln!(
            "helios: or send it again with --request-id {key}: the node applies it once and answers \"already_applied\" if it ran"
        );
    }
}

/// The options of `helios photo get`.
struct PhotoArgs {
    photo: String,
    rendition: String,
    out: String,
    wait: u64,
    vault: Option<PathBuf>,
    node: Option<String>,
}

fn photo_args(args: &[String]) -> Result<PhotoArgs, String> {
    let mut words = Vec::new();
    let (mut rendition, mut out, mut wait) = ("original".to_string(), "-".to_string(), 60_000);
    let (mut vault, mut node) = (None, None);
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or(format!("{arg} needs a value"));
        match arg.as_str() {
            "--rendition" => rendition.clone_from(value()?),
            "--out" => out.clone_from(value()?),
            "--wait" => wait = number(Some(value()?.clone()), "--wait")?,
            "--vault" => vault = Some(PathBuf::from(value()?)),
            "--node" => node = Some(value()?.clone()),
            flag if flag.starts_with("--") => return Err(format!("unknown option `{flag}`")),
            _ => words.push(arg.clone()),
        }
    }
    let [verb, photo] = words.as_slice() else {
        return Err("photo takes: get ID".into());
    };
    if verb != "get" {
        return Err(format!("unknown photo verb `{verb}`: photo takes get"));
    }
    helios_vault::ImageId::from_hex(photo).map_err(|e| format!("`{photo}`: {e}"))?;
    if helios_node_core::photo_access::Rendition::parse(&rendition).is_none() {
        return Err(format!(
            "unknown rendition `{rendition}`: thumb.256, thumb.1024, preview, original or stream"
        ));
    }
    Ok(PhotoArgs {
        photo: photo.clone(),
        rendition,
        out,
        wait: wait.min(helios_node_core::photo_access::command::WAIT_MAX),
        vault,
        node,
    })
}

/// `helios photo get`: see the module documentation.
fn photo(args: &[String]) -> ExitCode {
    use base64::Engine as _;
    use helios_node_core::photo_access::command;
    use serde_json::json;
    let parsed = match photo_args(args) {
        Ok(p) => p,
        Err(e) => return usage(&e),
    };
    let client = match vault_client(parsed.vault.as_deref(), parsed.node.as_deref()) {
        Ok(c) => c,
        Err(code) => return code,
    };
    let fail = |e: String| {
        eprintln!("helios: {e}");
        ExitCode::from(1)
    };
    let params = json!({ "photos": [parsed.photo], "rendition": parsed.rendition,
                         "purpose": "show", "wait": parsed.wait, "stream": true });
    let answer = match on_node(&client, command::GET, params, true) {
        Ok(a) => a,
        Err(e) => return fail(e.message),
    };
    let answer = &answer["answers"][&parsed.photo];
    match answer["answer"].as_str() {
        Some("ready") => {}
        Some("coming") => {
            return fail(format!(
                "{}: still coming after {} ms (ticket {})",
                parsed.photo, parsed.wait, answer["ticket"]
            ));
        }
        _ => {
            let words = helios_node::words::Words::from_env(|n| std::env::var(n).ok());
            let said = serde_json::from_value::<helios_node_core::photo_access::Reason>(
                answer["reason"].clone(),
            )
            .map_or_else(|_| answer.to_string(), |r| words.text(&r.message()));
            return fail(format!("{}: {said}", parsed.photo));
        }
    }
    let Some(ticket) = answer["handle"]["ticket"].as_str() else {
        return fail(format!("{}: no stream in {answer}", parsed.photo));
    };
    let mut sink: Box<dyn Write> = if parsed.out == "-" {
        Box::new(std::io::stdout().lock())
    } else {
        match std::fs::File::create(&parsed.out) {
            Ok(f) => Box::new(std::io::BufWriter::new(f)),
            Err(e) => return fail(format!("{}: {e}", parsed.out)),
        }
    };
    let mut at = 0u64;
    loop {
        let chunk = match on_node(
            &client,
            command::READ,
            json!({ "ticket": ticket, "at": at }),
            true,
        ) {
            Ok(c) => c,
            Err(e) => return fail(e.message),
        };
        let bytes = match base64::engine::general_purpose::STANDARD
            .decode(chunk["data"].as_str().unwrap_or_default())
        {
            Ok(b) => b,
            Err(e) => return fail(format!("a chunk that is not base64: {e}")),
        };
        if let Err(e) = sink.write_all(&bytes) {
            return fail(format!("{}: {e}", parsed.out));
        }
        at += bytes.len() as u64;
        if chunk["eof"] == true || bytes.is_empty() {
            break;
        }
    }
    match sink.flush() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => fail(format!("{}: {e}", parsed.out)),
    }
}

fn main() -> ExitCode {
    helios_node::logger::install(log::LevelFilter::Warn);
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let [flag] = args.as_slice()
        && (flag == "--version" || flag == "-V")
    {
        out!("helios {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    if args.first().is_some_and(|a| a == "--reset") {
        let stdin = std::io::stdin();
        let terminal = std::io::IsTerminal::is_terminal(&stdin);
        let code = helios_node::reset_cli::run(
            &args[1..],
            |name| std::env::var(name).ok(),
            terminal,
            &mut stdin.lock(),
            &mut std::io::stdout(),
        );
        return ExitCode::from(code);
    }
    if args.first().is_some_and(|a| a == "sandbox") {
        return sandbox(&args[1..]);
    }
    if args.first().is_some_and(|a| a == "batch") {
        return batch(&args[1..]);
    }
    if args.first().is_some_and(|a| a == "import-darktable") {
        return import_darktable(&args[1..]);
    }
    if args.first().is_some_and(|a| a == "import") {
        return import(&args[1..]);
    }
    if args.first().is_some_and(|a| a == "stacks") {
        return stacks(&args[1..]);
    }
    if args.first().is_some_and(|a| a == "run") && is_chain(&args[1..]) {
        return run_chain(&args[1..]);
    }
    if let Some(verb) = args
        .first()
        .filter(|a| ["commands", "run", "batch-run"].contains(&a.as_str()))
    {
        return commands(verb, &args[1..]);
    }
    if args.first().is_some_and(|a| a == "doctor") {
        return doctor(&args[1..]);
    }
    if args.first().is_some_and(|a| a == "report") {
        return report(&args[1..]);
    }
    if args.first().is_some_and(|a| a == "photo") {
        return photo(&args[1..]);
    }
    let call = match parse(args) {
        Ok(c) => c,
        Err(e) => return usage(&e),
    };
    match request_at(&call.socket, &call.body) {
        Ok(answer) => {
            out!(
                "{}",
                serde_json::to_string_pretty(&answer).expect("JSON values serialize")
            );
            if answer["ok"] == true {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(1)
            }
        }
        Err(e) if helios_inspect::unanswered(&e) => {
            eprintln!(
                "helios: outcome unknown at the node at {}: {e}",
                call.socket
            );
            resend_hint(call.body["_meta"]["request_id"].as_str());
            ExitCode::from(4)
        }
        Err(e) => {
            eprintln!("helios: cannot reach the node at {}: {e}", call.socket);
            ExitCode::from(3)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn doctor_plugins_lists_the_desktop_s_refusals() {
        let answer = json!({ "refusals": [{ "plugin": "org.example.spot", "tool": "ring",
            "reason": "kind `custom` is not drawn by Helios", "at": "2026-11-25T10:00:00Z" }] });
        let report = plugins_report(Some(&answer));
        assert_eq!(report["desktop"], true);
        assert_eq!(report["refusals"], answer["refusals"]);
        assert_eq!(
            report["said"],
            json!([
                "plugin `org.example.spot`, tool `ring`: kind `custom` is not drawn by Helios (since 2026-11-25T10:00:00Z)"
            ])
        );
        let none = plugins_report(Some(&json!({ "refusals": [] })));
        assert_eq!(none["refusals"], json!([]));
        assert_eq!(none["said"], json!([]));
    }

    #[test]
    fn doctor_plugins_says_when_no_desktop_answers() {
        for answer in [None, Some(json!({ "ok": false }))] {
            let report = plugins_report(answer.as_ref());
            assert_eq!(report["desktop"], false);
            assert_eq!(report["refusals"], serde_json::Value::Null);
            assert_eq!(
                report["said"],
                json!(["no desktop running: plugin refusals unknown"])
            );
        }
    }

    #[test]
    fn a_running_promise_shows_its_progress() {
        let p = json!({ "label": "Import photos", "state": "running",
                        "done": 3, "total": 10, "note": "a.jpg" });
        assert_eq!(progress_text(&p), "Import photos: 3/10 a.jpg");
        let p = json!({ "label": "Import photos", "state": "running", "done": 3 });
        assert_eq!(progress_text(&p), "Import photos: 3");
        assert_eq!(progress_text(&json!({ "state": "pending" })), "Working");
    }

    #[test]
    fn a_promise_is_settled_once_done_failed_or_cancelled() {
        assert!(unsettled(&json!({ "state": "pending" })));
        assert!(unsettled(&json!({ "state": "running" })));
        for state in ["done", "failed", "cancelled"] {
            assert!(!unsettled(&json!({ "state": state })), "{state}");
        }
        assert!(!unsettled(&serde_json::Value::Null));
        assert_eq!(settled_code(&json!({ "state": "done" })), ExitCode::SUCCESS);
        assert_eq!(
            settled_code(&json!({ "state": "cancelled" })),
            ExitCode::from(130)
        );
        assert_eq!(
            settled_code(&json!({ "state": "failed" })),
            ExitCode::from(1)
        );
    }
}
