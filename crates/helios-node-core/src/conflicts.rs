//! The library's conflicts as decisions (`docs/design/sync.md`, "Conflicts
//! as decisions"): two nodes wrote one document apart, the rule picked a
//! winner (the later write), and both sides wait in `shared/conflicts`
//! for the person to see. Nothing pops up: each conflict is a decision in
//! the Decisions panel, its default the winner the rule chose.
//!
//! - [`decisions`] lists them: the field (a photo's rating, an album, a
//!   rule…), the two values with their node and time, the winner, and the
//!   group of similar decisions (`field:rating`, `album`…). A conflict a
//!   later write has settled since (made after seeing the winner) is no
//!   longer listed;
//! - [`resolve`] answers one: keeping the winner forgets the conflict;
//!   keeping the other side writes its value again, as a new write of
//!   this node, which then replicates and settles the conflict on the
//!   other nodes too;
//! - [`accept_group`] keeps the winner of every decision of a group at
//!   once ("keep the latest for all rating conflicts").

use helios_vault::shared::{
    ALBUM, CONFLICTS, DOCS, FIELD, FIELDS, NODE, RULE, STACK, SUPPORT, Stamp,
};
use helios_vault::{ImageId, Store, Vault};
use serde_json::{Value, json};

use crate::commands::{CommandSpec, Need, object};

/// Lists the conflicts waiting, as decisions.
pub const LIST: &str = "nodes.conflicts";
/// Answers one: keeps the winner, or writes the other side again.
pub const RESOLVE: &str = "nodes.conflicts.resolve";
/// Keeps the winner of every decision of a group.
pub const ACCEPT_GROUP: &str = "nodes.conflicts.accept";

/// The commands of this module.
pub const IDS: &[&str] = &[LIST, RESOLVE, ACCEPT_GROUP];

/// Which side a decision keeps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Keep {
    /// The side the rule chose (the later write): the default.
    Winner,
    /// The other side, written again as a new write.
    Other,
}

impl Keep {
    /// `winner` or `other`.
    ///
    /// # Errors
    /// Another word.
    pub fn parse(text: &str) -> Result<Self, String> {
        match text {
            "winner" => Ok(Self::Winner),
            "other" => Ok(Self::Other),
            other => Err(format!("`{other}` is not a side (winner, other)")),
        }
    }
}

/// The group of similar decisions a conflict belongs to: `field:<name>`
/// for a photo's field, the kind for the others.
fn group_of(kind: &str, key: &str) -> String {
    if kind == FIELD
        && let Some((_, field)) = key.split_once('\t')
    {
        return format!("{FIELD}:{field}");
    }
    kind.to_string()
}

/// A side of a conflict as a decision shows it: its value, the node that
/// wrote it (its vault id and, when known, its name) and when.
fn side(names: &Value, side: &Value) -> Value {
    let writer = side["writer"].as_str().unwrap_or_default();
    json!({
        "value": side["value"],
        "node": writer,
        "name": names[writer].as_str().unwrap_or(writer),
        "at": side["at"],
    })
}

/// Whether a later write to the conflict's document, made after its
/// winner, settled it: the document's last write is neither side and
/// beats the winner.
fn settled(conflict: &Value, current: Option<&Value>) -> bool {
    let (Some(current), Some(winner)) =
        (current.and_then(Stamp::of), Stamp::of(&conflict["winner"]))
    else {
        return false;
    };
    let same = |s: &Value| {
        s["writer"].as_str() == Some(current.writer) && s["seq"].as_u64() == Some(current.seq)
    };
    !same(&conflict["winner"]) && !same(&conflict["loser"]) && current.wins(&winner)
}

/// The conflicts waiting, as decisions, oldest key first: each with its
/// `id`, `kind`, `key`, the `photo` and `field` of a field's, its `group`,
/// the `winner` and the `other` side (value, node, name, time), and
/// `default`, the side the rule keeps (`winner`).
///
/// # Errors
/// The vault's.
pub fn decisions<S: Store>(vault: &Vault<S>) -> Result<Vec<Value>, String> {
    let names: serde_json::Map<String, Value> = crate::members::all(vault)?
        .into_iter()
        .filter_map(|(id, d)| Some((id, json!(d["name"].as_str()?))))
        .collect();
    let names = Value::Object(names);
    let docs: std::collections::BTreeMap<String, Value> =
        vault.shared_documents(DOCS)?.into_iter().collect();
    let mut out = Vec::new();
    for (id, c) in vault.shared_documents(CONFLICTS)? {
        let kind = c["kind"].as_str().unwrap_or_default();
        let key = c["key"].as_str().unwrap_or_default();
        if settled(&c, docs.get(&format!("{kind}\t{key}"))) {
            continue;
        }
        let mut d = json!({
            "id": id,
            "kind": kind,
            "key": key,
            "group": group_of(kind, key),
            "winner": side(&names, &c["winner"]),
            "other": side(&names, &c["loser"]),
            "default": "winner",
            "seen_at": c["seen_at"],
        });
        if kind == FIELD
            && let Some((photo, field)) = key.split_once('\t')
        {
            d["photo"] = json!(photo);
            d["field"] = json!(field);
        }
        out.push(d);
    }
    Ok(out)
}

/// Answers the decision `id`: keeps the winner (the conflict is
/// forgotten), or writes the other side's value again as a new write of
/// this node, published at once, so it replicates. Answers what it did.
///
/// # Errors
/// No such conflict; a kind whose other side cannot be written again (a
/// photo record, a copy, a member: they are not a person's choice).
pub fn resolve<S: Store>(vault: &Vault<S>, id: &str, keep: Keep) -> Result<Value, String> {
    let conflict = vault
        .shared_documents(CONFLICTS)?
        .into_iter()
        .find(|(k, _)| k == id)
        .map(|(_, d)| d)
        .ok_or_else(|| format!("no conflict `{id}`"))?;
    let kind = conflict["kind"].as_str().unwrap_or_default();
    let key = conflict["key"].as_str().unwrap_or_default();
    if keep == Keep::Other {
        let value = &conflict["loser"]["value"];
        match kind {
            FIELD => {
                let (image, field) = key
                    .split_once('\t')
                    .ok_or_else(|| format!("a field key without a field: `{key}`"))?;
                if !FIELDS.contains(&field) {
                    return Err(format!("`{field}` does not replicate"));
                }
                let image = ImageId::from_hex(image)?;
                let command = if value.is_null() {
                    helios_vault::fields::Command::clear(image, field)
                } else {
                    helios_vault::fields::Command::set(image, field, value.clone())
                };
                vault.apply(&[command], "user", None, crate::shared::now_secs())?;
            }
            ALBUM | STACK | SUPPORT | RULE | NODE => {
                crate::shared::write_back(vault, kind, key, value)?;
            }
            other => return Err(format!("a `{other}` conflict keeps its winner")),
        }
    }
    vault.shared_transaction(|tx| tx.set(CONFLICTS, id, None))?;
    if keep == Keep::Other {
        crate::shared::publish(vault)?;
    }
    Ok(json!({
        "id": id,
        "kept": if keep == Keep::Winner { "winner" } else { "other" },
    }))
}

/// Keeps the winner of every decision of `group` (as [`decisions`] names
/// it): the number answered.
///
/// # Errors
/// The vault's.
pub fn accept_group<S: Store>(vault: &Vault<S>, group: &str) -> Result<usize, String> {
    let ids: Vec<String> = vault
        .shared_documents(CONFLICTS)?
        .into_iter()
        .filter(|(_, c)| {
            group_of(
                c["kind"].as_str().unwrap_or_default(),
                c["key"].as_str().unwrap_or_default(),
            ) == group
        })
        .map(|(id, _)| id)
        .collect();
    vault.shared_transaction(|tx| {
        for id in &ids {
            tx.set(CONFLICTS, id, None)?;
        }
        Ok(())
    })?;
    Ok(ids.len())
}

/// The commands' specs.
pub fn specs() -> Vec<CommandSpec> {
    let spec = |id: &str, label: &str| CommandSpec::new(id, label, "Nodes").needs(Need::Vault);
    vec![
        spec(LIST, "List the library's conflicts, as decisions")
            .params(object(&[]))
            .read_only(),
        spec(RESOLVE, "Answer a library conflict: keep the winner or the other side").params(
            object(&[
                (
                    "id",
                    json!({ "type": "string", "minLength": 1,
                            "description": "the decision's id (`nodes.conflicts`)" }),
                    true,
                ),
                (
                    "keep",
                    json!({ "type": "string", "enum": ["winner", "other"],
                            "description": "the side kept: the rule's winner (the default) \
                                            or the other, written again" }),
                    false,
                ),
            ]),
        ),
        spec(
            ACCEPT_GROUP,
            "Keep the winner of every library conflict of a group",
        )
        .params(object(&[(
            "group",
            json!({ "type": "string", "minLength": 1,
                    "description": "the group (`field:rating`, `album`…), as `nodes.conflicts` names it" }),
            true,
        )])),
    ]
}

/// Runs command `id` on `vault`.
///
/// # Errors
/// The vault's, and a bad parameter.
pub fn run<S: Store>(vault: &Vault<S>, id: &str, params: &Value) -> Result<Value, String> {
    let text = |name: &str| params[name].as_str().unwrap_or_default();
    match id {
        LIST => Ok(json!({ "decisions": decisions(vault)? })),
        RESOLVE => {
            let keep = match params["keep"].as_str() {
                Some(k) => Keep::parse(k)?,
                None => Keep::Winner,
            };
            resolve(vault, text("id"), keep)
        }
        ACCEPT_GROUP => Ok(json!({ "accepted": accept_group(vault, text("group"))? })),
        other => Err(format!("no command `{other}` here")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fields_conflicts_group_by_field_the_others_by_kind() {
        assert_eq!(group_of(FIELD, "abc\trating"), "field:rating");
        assert_eq!(group_of(ALBUM, "42"), "album");
        assert_eq!(Keep::parse("other"), Ok(Keep::Other));
        assert!(Keep::parse("both").is_err());
    }

    #[test]
    fn a_later_write_that_saw_the_winner_settles_the_conflict() {
        let conflict = json!({
            "winner": { "writer": "b", "seq": 2, "at": 200 },
            "loser": { "writer": "a", "seq": 3, "at": 100 },
        });
        let winner = json!({ "writer": "b", "seq": 2, "at": 200 });
        assert!(!settled(&conflict, Some(&winner)));
        let later = json!({ "writer": "a", "seq": 4, "at": 300 });
        assert!(settled(&conflict, Some(&later)));
        assert!(!settled(&conflict, None));
    }
}
