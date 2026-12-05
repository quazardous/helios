//! The layer's commands, for the CLI and agents: [`GET`] asks
//! `helios.photo.rendition.get` on the node's bus, as any consumer does,
//! and may wait for what comes and hand a file as a stream ticket, whose
//! bytes [`READ`] gives by chunks; [`CANCEL`] asks
//! `helios.photo.rendition.cancel`; [`VISIBLE`] says what a view shows
//! (`helios.photo.visible`), so the layer serves it first; [`PENDING`]
//! says which fetches are queued or running (`helios.photo.pending`), for
//! a view's cells. A [`GET`] answers, besides each
//! photo's answer, `from`: where each fetch still under way comes from
//! (a node's name), for a display to say it.

use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use serde_json::{Value, json};

use super::points::{
    Answers, Ask, CancelAsk, Cancelled, PendingAsk, PhotoPending, PhotoVisible, RenditionCancel,
    RenditionGet, Visible,
};
use super::service::{Service, Waited};
use super::{Answer, Handle, Purpose, Reason, Rendition, Ticket};
use crate::commands::{CommandSpec, Need, object};

/// Asks renditions of photos.
pub const GET: &str = "photo.get";
/// Reads a stream ticket's bytes.
pub const READ: &str = "photo.stream.read";
/// Cancels a fetch.
pub const CANCEL: &str = "photo.cancel";
/// Says what a view shows.
pub const VISIBLE: &str = "photo.visible";
/// Says which fetches are queued or running.
pub const PENDING: &str = "photo.pending";

/// The most a chunk carries.
pub const CHUNK_MAX: u64 = 4 << 20;
/// What a chunk carries when not said.
pub const CHUNK: u64 = 1 << 20;
/// The longest wait a [`GET`] may ask, in milliseconds.
pub const WAIT_MAX: u64 = 600_000;

/// Whether `id` is one of the layer's commands.
pub fn handles(id: &str) -> bool {
    [GET, READ, CANCEL, VISIBLE, PENDING].contains(&id)
}

/// The layer's commands.
pub fn specs() -> Vec<CommandSpec> {
    let renditions: Vec<&str> = Rendition::ALL.iter().map(|r| r.as_str()).collect();
    let ticket = || {
        (
            "ticket",
            json!({ "type": "string", "description": "the ticket an answer gave" }),
            true,
        )
    };
    vec![
        CommandSpec::new(GET, "Get renditions of photos", "Library")
            .needs(Need::Vault)
            .read_only()
            .params(object(&[
                (
                    "photos",
                    json!({ "type": "array", "items": { "type": "string" },
                            "description": "the photos' ids (hex)" }),
                    true,
                ),
                (
                    "rendition",
                    json!({ "type": "string", "enum": renditions }),
                    true,
                ),
                (
                    "purpose",
                    json!({ "type": "string", "enum": ["show", "near", "fill"],
                            "description": "how soon it is needed, `fill` when not given" }),
                    false,
                ),
                (
                    "view",
                    json!({ "type": "string",
                            "description": "the view whose cells ask (`library.grid`): a fetch not started is dropped once its photo leaves every view's sight (`photo.visible`)" }),
                    false,
                ),
                (
                    "wait",
                    json!({ "type": "integer", "minimum": 0, "maximum": WAIT_MAX,
                            "description": "milliseconds to wait for what comes, 0 when not given" }),
                    false,
                ),
                (
                    "stream",
                    json!({ "type": "boolean",
                            "description": "a ready file is answered as a stream ticket, read with `photo.stream.read`" }),
                    false,
                ),
                (
                    "cache_max",
                    json!({ "type": "number", "exclusiveMinimum": 0,
                            "description": "the limit of the originals fetched from other nodes, in GB (library.remote.cache_max), kept from now on" }),
                    false,
                ),
            ])),
        CommandSpec::new(READ, "Read a photo stream's bytes", "Library")
            .needs(Need::Vault)
            .read_only()
            .params(object(&[
                ticket(),
                (
                    "at",
                    json!({ "type": "integer", "minimum": 0, "description": "the first byte, 0 when not given" }),
                    false,
                ),
                (
                    "max",
                    json!({ "type": "integer", "minimum": 1, "maximum": CHUNK_MAX,
                            "description": format!("the most bytes to read, {CHUNK} when not given") }),
                    false,
                ),
            ])),
        CommandSpec::new(CANCEL, "Cancel a photo's fetch", "Library")
            .needs(Need::Vault)
            .params(object(&[ticket()])),
        CommandSpec::new(VISIBLE, "Say what a view of photos shows", "Library")
            .needs(Need::Vault)
            .read_only()
            .params(object(&[
                (
                    "view",
                    json!({ "type": "string", "description": "the view (`library.grid`)" }),
                    true,
                ),
                (
                    "ids",
                    json!({ "type": "array", "items": { "type": "string" },
                            "description": "the photos it shows now (hex ids), in its order; none: it shows nothing any more" }),
                    true,
                ),
                (
                    "ahead",
                    json!({ "type": "array", "items": { "type": "string" },
                            "description": "the next screen in the scroll direction, nearest first" }),
                    false,
                ),
                (
                    "direction",
                    json!({ "type": "string", "enum": ["still", "forward", "backward"],
                            "description": "the way it scrolled last, `still` when not given" }),
                    false,
                ),
            ])),
        CommandSpec::new(PENDING, "Say which photo fetches are queued or running", "Library")
            .needs(Need::Vault)
            .read_only()
            .params(object(&[
                (
                    "photos",
                    json!({ "type": "array", "items": { "type": "string" },
                            "description": "the photos (hex ids); none: every photo" }),
                    false,
                ),
                (
                    "rendition",
                    json!({ "type": "string", "enum": renditions,
                            "description": "the rendition; any when not given" }),
                    false,
                ),
            ])),
    ]
}

/// Runs command `id` of [`specs`] on `service`, asked by `origin`.
///
/// # Errors
/// Params it cannot read, an unknown stream, or an unknown command.
pub fn run(
    service: &Arc<Service>,
    id: &str,
    params: &Value,
    origin: &str,
) -> Result<Value, String> {
    let ticket = || {
        params["ticket"]
            .as_str()
            .map(|t| Ticket(t.to_string()))
            .ok_or("needs a `ticket`")
    };
    match id {
        GET => get(service, params, origin),
        READ => {
            let at = params["at"].as_u64().unwrap_or(0);
            let max = params["max"].as_u64().unwrap_or(CHUNK).clamp(1, CHUNK_MAX);
            let chunk = service.read(&ticket()?, at, usize::try_from(max).unwrap_or(1))?;
            Ok(json!({
                "data": base64::engine::general_purpose::STANDARD.encode(&chunk.bytes),
                "at": at,
                "total": chunk.total,
                "eof": chunk.eof,
            }))
        }
        VISIBLE => {
            let visible: Visible =
                serde_json::from_value(params.clone()).map_err(|e| format!("`{VISIBLE}`: {e}"))?;
            let dropped = service.hooks().alter::<PhotoVisible>(visible, 0).value;
            Ok(json!({ "dropped": dropped }))
        }
        PENDING => {
            let ask: PendingAsk =
                serde_json::from_value(params.clone()).map_err(|e| format!("`{PENDING}`: {e}"))?;
            let pending = service.hooks().alter::<PhotoPending>(ask, Vec::new()).value;
            Ok(json!({ "pending": pending }))
        }
        CANCEL => {
            let done = service
                .hooks()
                .alter::<RenditionCancel>(CancelAsk { ticket: ticket()? }, Cancelled::Unknown)
                .value;
            Ok(json!({ "cancelled": done }))
        }
        _ => Err(format!("no command `{id}` on the photo access layer")),
    }
}

fn get(service: &Arc<Service>, params: &Value, origin: &str) -> Result<Value, String> {
    let photos: Vec<String> =
        serde_json::from_value(params["photos"].clone()).map_err(|e| format!("`photos`: {e}"))?;
    let rendition = params["rendition"]
        .as_str()
        .and_then(Rendition::parse)
        .ok_or("`rendition` names no rendition")?;
    let purpose: Purpose = match params.get("purpose") {
        Some(p) if !p.is_null() => {
            serde_json::from_value(p.clone()).map_err(|e| format!("`purpose`: {e}"))?
        }
        _ => Purpose::default(),
    };
    let wait = Duration::from_millis(params["wait"].as_u64().unwrap_or(0).min(WAIT_MAX));
    let stream = params["stream"].as_bool().unwrap_or(false);
    if let (Some(gb), Some(caches)) = (params["cache_max"].as_f64(), service.caches()) {
        caches.set_originals_limit(crate::shared::cache_max_bytes(gb));
    }
    let ask = Ask {
        photos: photos.clone(),
        rendition,
        purpose,
        asker: origin.to_string(),
        view: params["view"].as_str().map(str::to_string),
    };
    let mut answers = service
        .hooks()
        .alter::<RenditionGet>(ask, Answers::default())
        .value;
    // An answer for a photo not asked is refused: a wrong photo shown,
    // then rated or deleted, is worse than none.
    for stray in answers.keep_asked(&photos) {
        log::warn!(
            target: "helios::node",
            "photo access: refused an answer for {stray}, not asked by {origin} (asked: {})",
            photos.join(", ")
        );
    }
    // Where each fetch still under way comes from: a node's name.
    let mut from = serde_json::Map::new();
    for (photo, answer) in &mut answers.answers {
        if let Answer::Coming { ticket } = answer
            && !wait.is_zero()
        {
            match service.wait(ticket, wait) {
                Waited::Ended(ended) => *answer = ended,
                Waited::Cancelled => {
                    *answer = Answer::Unavailable {
                        reason: Reason::FetchFailed {
                            driver: "photo access".into(),
                            detail: "cancelled".into(),
                        },
                    };
                }
                // Put back before it started: asked again when wanted.
                Waited::Dropped => {
                    *answer = Answer::Unavailable {
                        reason: Reason::Queued,
                    };
                }
                Waited::Running | Waited::Unknown => {}
            }
        }
        if let Answer::Coming { ticket } = answer
            && let Some(source) = service.from(ticket)
        {
            from.insert(photo.clone(), json!(source));
        }
        if stream
            && let Answer::Ready { handle } = answer
            && let Handle::Path { path } = handle
        {
            *handle = Handle::Stream {
                driver: "node".into(),
                ticket: service.stream(path.clone()),
            };
        }
    }
    let mut value = serde_json::to_value(&answers).map_err(|e| e.to_string())?;
    value["from"] = Value::Object(from);
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn its_commands_are_declared_with_their_params() {
        let ids: Vec<String> = specs().into_iter().map(|s| s.id.clone()).collect();
        assert_eq!(ids, [GET, READ, CANCEL, VISIBLE, PENDING]);
        assert!(ids.iter().all(|id| handles(id)));
        assert!(!handles("photo.other"));
        let get = specs().remove(0);
        crate::commands::validate(
            &get.params,
            &json!({ "photos": ["ab"], "rendition": "thumb.1024", "purpose": "show",
                     "wait": 1000, "stream": true }),
        )
        .unwrap();
        assert!(
            crate::commands::validate(&get.params, &json!({ "photos": ["ab"], "rendition": "x" }))
                .is_err()
        );
        let pending = specs().remove(4);
        crate::commands::validate(
            &pending.params,
            &json!({ "photos": ["ab"], "rendition": "thumb.256" }),
        )
        .unwrap();
        crate::commands::validate(&pending.params, &json!({})).unwrap();
    }
}
