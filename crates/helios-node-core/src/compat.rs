//! Whether two linked nodes understand each other: what each says it
//! speaks (`nodes.hello`, and the bus link's handshake,
//! `crate::bus_link`), compared ([`compat`]).
//!
//! - **Bus points.** A crossable point both nodes declare with another
//!   **major** version is incompatible: the two mean different payloads
//!   by it. Its entries are not crossed, refused with a plain reason
//!   ([`PointClash::reason`]), while the rest of the link stays up. A
//!   different minor is fine (changes are additive), and a point one
//!   side only declares is fine too.
//! - **The application.** Another Helios major or minor is a warning: the
//!   other node is [`Compat::Behind`] (older than this one) or
//!   [`Compat::Ahead`] (newer). A patch apart is the same release line.
//!
//! The outcome is kept on the known node's record ([`KEY`], as
//! [`Compat::record`] writes it): refreshed at each hello (pairing, ping)
//! and each time a bus link opens. Compatible, the key is left out.

use helios_vault::{Store, Vault};
use serde_json::{Value, json};

/// The key of a known node's record keeping its compatibility.
pub const KEY: &str = "compat";

/// A point both nodes declare at another major version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PointClash {
    /// The point's id.
    pub point: String,
    /// Its version on this node.
    pub here: String,
    /// Its version on the other node.
    pub there: String,
}

impl PointClash {
    /// Why its entries are not crossed, in plain words:
    /// "incompatible: helios.photo.x v2 here, v1 there".
    pub fn reason(&self) -> String {
        format!(
            "incompatible: {} v{} here, v{} there",
            self.point, self.here, self.there
        )
    }
}

/// How two nodes compare ([`compat`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Compat {
    /// Nothing to say.
    Ok,
    /// The other node runs an older Helios (another major or minor).
    Behind { own: String, peer: String },
    /// The other node runs a newer Helios.
    Ahead { own: String, peer: String },
    /// Points both declare at another major: those are not crossed.
    Incompatible {
        points: Vec<PointClash>,
        own: String,
        peer: String,
    },
}

/// A version's major and minor: `2`, `"2"`, `"2.1"`, `"0.99.3"`,
/// `"0.99.3-dev"`. None when it says none.
fn major_minor(version: &Value) -> Option<(u64, u64)> {
    if let Some(n) = version.as_u64() {
        return Some((n, 0));
    }
    let text = version.as_str()?.trim();
    let text = text.strip_prefix('v').unwrap_or(text);
    let mut parts = text.split(['.', '-', '+']);
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next().and_then(|m| m.parse().ok()).unwrap_or(0);
    Some((major, minor))
}

/// A version as told: its number or text.
fn told(version: &Value) -> String {
    match version {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// Compares this node's crossable points and Helios version with the
/// other node's (each point `{point, version}`, as `nodes.hello`'s
/// `crossable` lists them): incompatible when a point both declare
/// differs in its major, else behind or ahead when the Helios major or
/// minor differs, else fine. A version that cannot be read compares as
/// fine: an older node that says none is not blamed for it.
pub fn compat(
    own_points: &[Value],
    peer_points: &[Value],
    own_version: &str,
    peer_version: &str,
) -> Compat {
    let mut points: Vec<PointClash> = own_points
        .iter()
        .filter_map(|mine| {
            let id = mine["point"].as_str()?;
            let theirs = peer_points.iter().find(|p| p["point"] == id)?;
            let (here, there) = (
                major_minor(&mine["version"])?,
                major_minor(&theirs["version"])?,
            );
            (here.0 != there.0).then(|| PointClash {
                point: id.to_string(),
                here: told(&mine["version"]),
                there: told(&theirs["version"]),
            })
        })
        .collect();
    points.sort_by(|a, b| a.point.cmp(&b.point));
    points.dedup_by(|a, b| a.point == b.point);
    let (own, peer) = (own_version.to_string(), peer_version.to_string());
    if !points.is_empty() {
        return Compat::Incompatible { points, own, peer };
    }
    let (Some(mine), Some(theirs)) = (
        major_minor(&json!(own_version)),
        major_minor(&json!(peer_version)),
    ) else {
        return Compat::Ok;
    };
    match theirs.cmp(&mine) {
        std::cmp::Ordering::Less => Compat::Behind { own, peer },
        std::cmp::Ordering::Greater => Compat::Ahead { own, peer },
        std::cmp::Ordering::Equal => Compat::Ok,
    }
}

impl Compat {
    /// Its state's name: `ok`, `behind`, `ahead`, `incompatible`.
    pub fn state(&self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Behind { .. } => "behind",
            Self::Ahead { .. } => "ahead",
            Self::Incompatible { .. } => "incompatible",
        }
    }

    /// The points not crossed.
    pub fn clashes(&self) -> &[PointClash] {
        match self {
            Self::Incompatible { points, .. } => points,
            _ => &[],
        }
    }

    /// What a known node's record keeps ([`KEY`]): `{state, own, peer,
    /// points: [{point, here, there, reason}]}`; None when compatible.
    pub fn record(&self) -> Option<Value> {
        let (own, peer) = match self {
            Self::Ok => return None,
            Self::Behind { own, peer }
            | Self::Ahead { own, peer }
            | Self::Incompatible { own, peer, .. } => (own, peer),
        };
        let points: Vec<Value> = self
            .clashes()
            .iter()
            .map(|c| {
                json!({
                    "point": c.point,
                    "here": c.here,
                    "there": c.there,
                    "reason": c.reason(),
                })
            })
            .collect();
        Some(json!({
            "state": self.state(),
            "own": own,
            "peer": peer,
            "points": points,
        }))
    }

    /// Writes it on a known node's record `doc` ([`KEY`]; left out when
    /// compatible).
    pub fn apply(&self, doc: &mut Value) {
        match self.record() {
            Some(record) => doc[KEY] = record,
            None => {
                if let Some(fields) = doc.as_object_mut() {
                    fields.remove(KEY);
                }
            }
        }
    }
}

/// This node's Helios version.
pub const OWN_VERSION: &str = env!("CARGO_PKG_VERSION");

/// What the other node `peer` says it speaks (`version`, `crossable`, as
/// `nodes.hello` and the bus link's handshake carry them) compared with
/// this node's points `own_points`.
pub fn of_hello(own_points: &[Value], peer: &Value) -> Compat {
    let points = peer["crossable"].as_array().map_or(&[][..], Vec::as_slice);
    compat(
        own_points,
        points,
        OWN_VERSION,
        peer["version"].as_str().unwrap_or_default(),
    )
}

/// Refreshes the known node `id`'s version, crossable points and
/// compatibility from what it said (`peer`, a hello or a handshake line),
/// written only when one of them changed. A line that says no version (a
/// node older than this check) changes nothing. Logged when it turns
/// incompatible or out of date.
///
/// # Errors
/// The vault could not be read or written.
pub fn note<S: Store>(
    vault: &Vault<S>,
    id: &str,
    own_points: &[Value],
    peer: &Value,
) -> Result<Compat, String> {
    let found = of_hello(own_points, peer);
    if peer["version"].as_str().is_none_or(str::is_empty) {
        return Ok(found);
    }
    let Some(mut doc) = vault.known_node(id)? else {
        return Ok(found);
    };
    let before = doc.clone();
    doc["version"] = peer["version"].clone();
    if let Some(points) = peer.get("crossable") {
        doc["crossable"] = points.clone();
    }
    found.apply(&mut doc);
    if doc != before {
        said(id, &before, &found);
        vault.set_known_node(id, Some(&doc))?;
    }
    Ok(found)
}

/// Logs a change of the known node `id`'s compatibility (`before`, its
/// record before): the reason of each point not crossed.
pub fn said(id: &str, before: &Value, now: &Compat) {
    if before[KEY]["state"].as_str().unwrap_or("ok") == now.state() {
        return;
    }
    match now {
        Compat::Ok => log::info!(target: "helios::node", "node {id}: compatible again"),
        Compat::Behind { own, peer } | Compat::Ahead { own, peer } => log::warn!(
            target: "helios::node",
            "node {id}: out of date: it runs {peer}, this node runs {own}"
        ),
        Compat::Incompatible { points, .. } => {
            for clash in points {
                log::warn!(target: "helios::node", "node {id}: {}: not crossed", clash.reason());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn points(list: &[(&str, Value)]) -> Vec<Value> {
        list.iter()
            .map(|(p, v)| json!({ "point": p, "version": v, "private": false }))
            .collect()
    }

    #[test]
    fn the_same_point_versions_and_release_say_nothing() {
        let both = points(&[("a.x", json!(1)), ("a.y", json!(2))]);
        assert_eq!(compat(&both, &both, "0.99.3", "0.99.3"), Compat::Ok);
        // A patch apart is the same release line.
        assert_eq!(compat(&both, &both, "0.99.3", "0.99.2"), Compat::Ok);
        assert_eq!(Compat::Ok.record(), None);
    }

    #[test]
    fn a_minor_apart_or_a_point_on_one_side_only_is_fine() {
        let here = points(&[("a.x", json!("2.1")), ("a.only-here", json!(1))]);
        let there = points(&[("a.x", json!("2.0")), ("a.only-there", json!(5))]);
        assert_eq!(compat(&here, &there, "1.0.0", "1.0.0"), Compat::Ok);
    }

    #[test]
    fn a_major_apart_on_a_shared_point_is_incompatible_with_its_reason() {
        let here = points(&[("helios.photo.x", json!(2)), ("a.y", json!(1))]);
        let there = points(&[("helios.photo.x", json!(1)), ("a.y", json!(1))]);
        let found = compat(&here, &there, "0.99.3", "0.99.3");
        assert_eq!(found.state(), "incompatible");
        assert_eq!(found.clashes().len(), 1);
        assert_eq!(
            found.clashes()[0].reason(),
            "incompatible: helios.photo.x v2 here, v1 there"
        );
        let record = found.record().unwrap();
        assert_eq!(record["points"][0]["point"], "helios.photo.x");
        // Incompatible wins over a release gap.
        let found = compat(&here, &there, "0.100.0", "0.99.3");
        assert_eq!(found.state(), "incompatible");
    }

    #[test]
    fn a_release_apart_is_behind_or_ahead() {
        let none = Vec::new();
        assert_eq!(
            compat(&none, &none, "0.99.3", "0.98.9"),
            Compat::Behind {
                own: "0.99.3".into(),
                peer: "0.98.9".into()
            }
        );
        assert_eq!(compat(&none, &none, "0.99.3", "1.0.0").state(), "ahead");
        assert_eq!(compat(&none, &none, "0.99.3", "0.100.0").state(), "ahead");
        // A node that says no version is not blamed.
        assert_eq!(compat(&none, &none, "0.99.3", ""), Compat::Ok);
    }

    #[test]
    fn a_noted_record_keeps_the_state_and_drops_it_once_compatible() {
        let vault = Vault::new(helios_vault::MemoryStore::default());
        vault
            .set_known_node("node-nas", Some(&json!({ "vault_id": "v-nas" })))
            .unwrap();
        let own = points(&[("a.x", json!(2))]);
        let old = json!({ "version": OWN_VERSION, "crossable": points(&[("a.x", json!(1))]) });
        let found = note(&vault, "node-nas", &own, &old).unwrap();
        assert_eq!(found.state(), "incompatible");
        let doc = vault.known_node("node-nas").unwrap().unwrap();
        assert_eq!(doc[KEY]["state"], "incompatible", "{doc}");
        assert_eq!(doc["vault_id"], "v-nas");
        let new = json!({ "version": OWN_VERSION, "crossable": own });
        assert_eq!(note(&vault, "node-nas", &own, &new).unwrap(), Compat::Ok);
        let doc = vault.known_node("node-nas").unwrap().unwrap();
        assert!(doc.get(KEY).is_none(), "{doc}");
        // A line with no version (an older node) changes nothing.
        note(&vault, "node-nas", &own, &json!({})).unwrap();
        assert_eq!(vault.known_node("node-nas").unwrap().unwrap(), doc);
    }
}
