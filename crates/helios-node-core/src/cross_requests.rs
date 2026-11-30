//! The requests one node may ask another over their bus link
//! (`docs/design/federated-bus.md`, slice F3): a closed list, each run on
//! the target node only when the target granted it to the asking node.
//!
//! - **A closed list.** [`REQUESTS`]: cancel a job running on the target
//!   ([`JOB_CANCEL`]), answer a decision waiting on it
//!   ([`DECISION_ANSWER`]). Nothing else is answered: any other request is
//!   refused ([`Code::Unknown`]), whatever the asker sends. [`GRANTED`]
//!   is the one question always answered: which of the list the asking
//!   node is granted, so its desktop shows a Cancel button only where it
//!   would work.
//! - **Grants on the target.** `nodes.grant.set {id, requests: [...]}`
//!   records on the known node's record (`grants.requests`, shown by
//!   `nodes.list`) the requests this node runs for it. They are read on
//!   the target when a request comes, never taken from the asker: the
//!   asker is the node at the other end of the authenticated link (its
//!   origin `node:<vault id>`, set by the link from the target's own
//!   record of the peer, `crate::bus_link`), not a field it writes.
//! - **Answers and refusals come back** over the link: the request's
//!   answer, or a refusal with its plain reason ([`Refusal`]): not
//!   granted, unknown request, target offline, job not found, decision
//!   already answered.
//! - **Who runs them.** The node registers what runs each request
//!   ([`Answerers`], the node binary: its jobs' cancel, its decision
//!   book); a request of the list with nothing registered for it is
//!   refused ([`Code::Unavailable`]).

use std::collections::HashMap;
use std::sync::Arc;

use serde_json::{Value, json};

/// Cancel a job running on the target node: `{id}`, the job's id there.
pub const JOB_CANCEL: &str = "helios.job.cancel";

/// Answer a decision waiting on the target node: `{node, values}`, the
/// decision node's name and its answer's parameters.
pub const DECISION_ANSWER: &str = "helios.decision.answer";

/// The requests a linked node may ask, granted one by one: the closed
/// list, with what each does.
pub const REQUESTS: &[(&str, &str)] = &[
    (JOB_CANCEL, "Cancel a job running on this node"),
    (DECISION_ANSWER, "Answer a decision waiting on this node"),
];

/// Which requests of [`REQUESTS`] the asking node is granted: always
/// answered, it tells the asker about itself only.
pub const GRANTED: &str = "helios.node.granted";

/// Whether `kind` is one of [`REQUESTS`].
pub fn is_request(kind: &str) -> bool {
    REQUESTS.iter().any(|(k, _)| *k == kind)
}

/// Why a request was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Code {
    /// The target did not grant the asking node this request.
    NotGranted,
    /// Not a request of the list.
    Unknown,
    /// No link to the target is up, or it did not answer in time.
    Offline,
    /// No running job (or no decision) of that id on the target.
    NotFound,
    /// The decision was answered already.
    Answered,
    /// A request of the list the target does not run (nothing registered).
    Unavailable,
    /// Its input is not what the request takes.
    Invalid,
}

impl Code {
    /// Its name on the wire.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NotGranted => "not_granted",
            Self::Unknown => "unknown_request",
            Self::Offline => "offline",
            Self::NotFound => "not_found",
            Self::Answered => "answered",
            Self::Unavailable => "unavailable",
            Self::Invalid => "invalid",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        [
            Self::NotGranted,
            Self::Unknown,
            Self::Offline,
            Self::NotFound,
            Self::Answered,
            Self::Unavailable,
            Self::Invalid,
        ]
        .into_iter()
        .find(|c| c.as_str() == text)
    }
}

/// A request refused: its code and a plain reason.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    pub code: Code,
    pub message: String,
}

impl Refusal {
    pub fn new(code: Code, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    /// The refusal as the link carries it: `<code>: <message>`.
    pub fn reason(&self) -> String {
        format!("{}: {}", self.code.as_str(), self.message)
    }

    /// A refusal read back from the link; a reason without a known code
    /// (the far bus's own) is kept whole, as [`Code::Unavailable`].
    pub fn from_reason(reason: &str) -> Self {
        reason
            .split_once(": ")
            .and_then(|(code, message)| Code::parse(code).map(|code| Self::new(code, message)))
            .unwrap_or_else(|| Self::new(Code::Unavailable, reason))
    }

    /// As JSON, for a command's answer: `{code, message}`.
    pub fn to_json(&self) -> Value {
        json!({ "code": self.code.as_str(), "message": self.message })
    }
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.reason())
    }
}

/// What runs one request on this node: its input, its answer or why not.
pub type Handler = Arc<dyn Fn(&Value) -> Result<Value, Refusal> + Send + Sync>;

/// What runs each request of [`REQUESTS`] on this node.
#[derive(Clone, Default)]
pub struct Answerers {
    handlers: HashMap<&'static str, Handler>,
}

impl std::fmt::Debug for Answerers {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut kinds: Vec<&str> = self.handlers.keys().copied().collect();
        kinds.sort_unstable();
        f.debug_struct("Answerers").field("kinds", &kinds).finish()
    }
}

impl Answerers {
    /// Runs `kind` with `handler`.
    ///
    /// # Panics
    /// `kind` is not one of [`REQUESTS`]: the list is closed.
    #[must_use]
    pub fn on(
        mut self,
        kind: &str,
        handler: impl Fn(&Value) -> Result<Value, Refusal> + Send + Sync + 'static,
    ) -> Self {
        let kind = REQUESTS
            .iter()
            .map(|(k, _)| *k)
            .find(|k| *k == kind)
            .unwrap_or_else(|| panic!("`{kind}` is not a request of the closed list"));
        self.handlers.insert(kind, Arc::new(handler));
        self
    }

    /// The requests something here runs.
    pub fn kinds(&self) -> Vec<&'static str> {
        let mut kinds: Vec<&str> = self.handlers.keys().copied().collect();
        kinds.sort_unstable();
        kinds
    }

    /// Runs `kind` for a node granted `granted`, its input the JSON text
    /// `input`: the target's whole check, in order: [`GRANTED`] always
    /// answered; not of the list; not granted; nothing to run it; an
    /// input that is not JSON; then what runs it.
    ///
    /// # Errors
    /// The refusal, with its plain reason.
    pub fn answer(&self, granted: &[String], kind: &str, input: &str) -> Result<Value, Refusal> {
        if kind == GRANTED {
            return Ok(json!({ "requests": granted }));
        }
        if !is_request(kind) {
            return Err(Refusal::new(
                Code::Unknown,
                format!("`{kind}` is not a request a linked node may ask"),
            ));
        }
        if !granted.iter().any(|g| g == kind) {
            return Err(Refusal::new(
                Code::NotGranted,
                format!("this node did not grant the asking node `{kind}`"),
            ));
        }
        let Some(handler) = self.handlers.get(kind) else {
            return Err(Refusal::new(
                Code::Unavailable,
                format!("this node does not run `{kind}`"),
            ));
        };
        let input: Value = if input.trim().is_empty() {
            json!({})
        } else {
            serde_json::from_str(input)
                .map_err(|e| Refusal::new(Code::Invalid, format!("its input is not JSON: {e}")))?
        };
        handler(&input)
    }
}

/// The requests a known node's record grants it (`grants.requests`), the
/// ones of the list only.
pub fn granted_on(doc: &Value) -> Vec<String> {
    doc["grants"]["requests"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|k| is_request(k))
        .map(str::to_string)
        .collect()
}

/// The requests this vault's node grants the node of vault `vault_id`,
/// read from its known node's record now; none for a node not known.
pub fn granted_to<S: helios_vault::Store>(
    vault: &helios_vault::Vault<S>,
    vault_id: &str,
) -> Vec<String> {
    if vault_id.is_empty() {
        return Vec::new();
    }
    vault
        .known_nodes()
        .ok()
        .into_iter()
        .flatten()
        .find(|(_, doc)| doc["vault_id"] == vault_id)
        .map(|(_, doc)| granted_on(&doc))
        .unwrap_or_default()
}

/// The request list a grant names, checked: each one of [`REQUESTS`].
///
/// # Errors
/// One is not of the list, or the value is not a list of names.
pub fn checked_grant(requests: &Value) -> Result<Vec<String>, String> {
    let Some(list) = requests.as_array() else {
        return Err("`requests` is a list of request names".into());
    };
    let mut out = Vec::new();
    for r in list {
        let Some(kind) = r.as_str() else {
            return Err("`requests` is a list of request names".into());
        };
        if !is_request(kind) {
            return Err(format!(
                "`{kind}` is not a request a linked node may ask; the list: {}",
                REQUESTS
                    .iter()
                    .map(|(k, _)| *k)
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        if !out.iter().any(|o| o == kind) {
            out.push(kind.to_string());
        }
    }
    Ok(out)
}

/// The [`JOB_CANCEL`] handler over a node's jobs: its job `id` cancelled,
/// [`Code::NotFound`] when no running job has it.
pub fn job_cancel(jobs: helios_core::jobs::Jobs) -> impl Fn(&Value) -> Result<Value, Refusal> {
    move |input| {
        let Some(id) = input["id"].as_str().filter(|s| !s.is_empty()) else {
            return Err(Refusal::new(Code::Invalid, "`id`: the job's id"));
        };
        jobs.cancel(id)
            .map(|()| json!({ "cancelling": id }))
            .map_err(|e| Refusal::new(Code::NotFound, e))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answerers() -> Answerers {
        Answerers::default().on(JOB_CANCEL, |input| {
            if input["id"] == "import-1" {
                Ok(json!({ "cancelling": "import-1" }))
            } else {
                Err(Refusal::new(Code::NotFound, "no running job"))
            }
        })
    }

    #[test]
    fn a_request_runs_only_when_granted_and_of_the_list() {
        let a = answerers();
        let none: Vec<String> = Vec::new();
        let cancel = vec![JOB_CANCEL.to_string()];
        let input = r#"{"id":"import-1"}"#;
        // Not granted.
        let refused = a.answer(&none, JOB_CANCEL, input).unwrap_err();
        assert_eq!(refused.code, Code::NotGranted);
        // Granted.
        assert_eq!(
            a.answer(&cancel, JOB_CANCEL, input).unwrap()["cancelling"],
            "import-1"
        );
        // The handler's own refusal comes back.
        let refused = a.answer(&cancel, JOB_CANCEL, r#"{"id":"x"}"#).unwrap_err();
        assert_eq!(refused.code, Code::NotFound);
        // Outside the list: refused, even "granted".
        let claimed = vec!["helios.library.delete".to_string()];
        let refused = a
            .answer(&claimed, "helios.library.delete", "{}")
            .unwrap_err();
        assert_eq!(refused.code, Code::Unknown);
        // Of the list, granted, nothing runs it here.
        let decision = vec![DECISION_ANSWER.to_string()];
        let refused = a.answer(&decision, DECISION_ANSWER, "{}").unwrap_err();
        assert_eq!(refused.code, Code::Unavailable);
        // Bad input.
        let refused = a.answer(&cancel, JOB_CANCEL, "not json").unwrap_err();
        assert_eq!(refused.code, Code::Invalid);
        // What is granted is always answered.
        assert_eq!(
            a.answer(&cancel, GRANTED, "").unwrap(),
            json!({ "requests": [JOB_CANCEL] })
        );
    }

    #[test]
    fn a_grant_names_requests_of_the_list_only_and_a_refusal_reads_back() {
        assert_eq!(
            checked_grant(&json!([JOB_CANCEL, JOB_CANCEL])).unwrap(),
            [JOB_CANCEL]
        );
        assert!(checked_grant(&json!(["nodes.remove"])).is_err());
        assert!(checked_grant(&json!("helios.job.cancel")).is_err());
        // A record naming something else keeps the list's ones only.
        let doc = json!({ "grants": { "requests": [JOB_CANCEL, "nodes.remove", 3] } });
        assert_eq!(granted_on(&doc), [JOB_CANCEL]);
        assert!(granted_on(&json!({})).is_empty());
        let refusal = Refusal::new(Code::Answered, "the decision `d` was answered already");
        assert_eq!(Refusal::from_reason(&refusal.reason()), refusal);
        assert_eq!(
            Refusal::from_reason("a far bus reason").code,
            Code::Unavailable
        );
    }

    #[test]
    #[should_panic(expected = "closed list")]
    fn nothing_outside_the_list_can_be_registered() {
        let _ = Answerers::default().on("nodes.remove", |_| Ok(json!({})));
    }
}
