//! Where a file or a folder is, as one value ([`Place`]): the node it is
//! on, the volume it is on there, and its path. A location's stored key
//! stays one string, for the rows and the saved scopes that hold it:
//!
//! - this node's file: its absolute path (`/home/me/Photos/a.jpg`);
//! - another node's: `helios-node:<vault id>/<support>/<path>` ([`REMOTE`]),
//!   the support a volume id (`uuid:…`, the path inside the volume) or
//!   `node:<vault id>` for a file on no known volume there (the path then
//!   absolute on that node, hence the `//` in
//!   `helios-node:v/node:v//srv/photo`).
//!
//! The key is parsed once into a [`Place`] where it is read
//! ([`Place::parse`]) and written back from one ([`Place::key`]): nothing
//! else cuts it, and a node's key never meets a check meant for this
//! machine's paths.

/// The prefix of a place on another node: `helios-node:<vault id>/…`.
pub const REMOTE: &str = "helios-node:";

/// The support of another node's file on no known volume there.
pub const NODE_SUPPORT: &str = "node:";

/// A file or a folder: the node it is on (`None`: this one), the volume
/// it is on there (`None`: none known), and its path (absolute on this
/// node or on a node's own disk; inside the volume when it has one).
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Place {
    /// The vault id of the node it is on; `None` for this node.
    pub node: Option<String>,
    /// The volume it is on, when one is known (`uuid:…`).
    pub volume: Option<String>,
    /// Its path: inside the volume when there is one, else absolute on
    /// its node. Empty for a node's or a volume's root level.
    pub path: String,
}

impl Place {
    /// A place on this node, at an absolute path.
    pub fn local(path: impl Into<String>) -> Self {
        Self {
            node: None,
            volume: None,
            path: path.into(),
        }
    }

    /// A place on node `node`: on `volume` (a volume id, or the node's
    /// own support `node:<vault id>`: none) at `path`.
    pub fn remote(node: impl Into<String>, volume: Option<&str>, path: impl Into<String>) -> Self {
        let node = node.into();
        let volume = volume.filter(|v| !v.starts_with(NODE_SUPPORT) && !v.is_empty());
        Self {
            volume: volume.map(str::to_string),
            node: Some(node),
            path: path.into(),
        }
    }

    /// The place a stored key names. Every key parses: one not starting
    /// with [`REMOTE`] is this node's path. A partial key (a node's or a
    /// support's level, as the folders' counts give them) parses with an
    /// empty path.
    pub fn parse(key: &str) -> Self {
        let Some(rest) = key.strip_prefix(REMOTE) else {
            return Self::local(key);
        };
        let mut parts = rest.splitn(3, '/');
        let node = parts.next().unwrap_or_default();
        let support = parts.next().unwrap_or_default();
        let path = parts.next().unwrap_or_default();
        Self::remote(node, Some(support), path)
    }

    /// Its stored key: the inverse of [`Place::parse`] for a full key.
    pub fn key(&self) -> String {
        match &self.node {
            None => self.path.clone(),
            Some(node) => {
                let support = self
                    .volume
                    .clone()
                    .unwrap_or_else(|| format!("{NODE_SUPPORT}{node}"));
                format!("{REMOTE}{node}/{support}/{}", self.path)
            }
        }
    }

    /// Whether it is on another node.
    pub fn is_remote(&self) -> bool {
        self.node.is_some()
    }

    /// Whether it names a folder a scope can take: on this node an
    /// absolute path; on another node a path at all (inside its volume or
    /// on its disk).
    pub fn is_folder(&self) -> bool {
        match self.node {
            None => std::path::Path::new(&self.path).is_absolute(),
            Some(ref node) => !node.is_empty() && !self.path.is_empty(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_remote_key_parses_into_node_volume_and_path_and_back() {
        let on_volume = Place::parse("helios-node:26c3/uuid:55b9/M20/20231001");
        assert_eq!(
            on_volume,
            Place {
                node: Some("26c3".into()),
                volume: Some("uuid:55b9".into()),
                path: "M20/20231001".into(),
            }
        );
        assert_eq!(on_volume.key(), "helios-node:26c3/uuid:55b9/M20/20231001");
        // On no volume: the node's own support, the path absolute there.
        let bare = Place::parse("helios-node:26c3/node:26c3//red_leader/nas/photo");
        assert_eq!(
            bare,
            Place {
                node: Some("26c3".into()),
                volume: None,
                path: "/red_leader/nas/photo".into(),
            }
        );
        assert_eq!(
            bare.key(),
            "helios-node:26c3/node:26c3//red_leader/nas/photo"
        );
        assert!(on_volume.is_folder() && bare.is_folder());
    }

    #[test]
    fn a_local_key_is_its_path_and_partial_keys_have_no_path() {
        let local = Place::parse("/home/me/Photos");
        assert_eq!(local, Place::local("/home/me/Photos"));
        assert_eq!(local.key(), "/home/me/Photos");
        assert!(local.is_folder() && !local.is_remote());
        assert!(!Place::parse("Photos").is_folder(), "relative: no folder");
        // The levels the folders' counts climb through.
        for level in [
            "helios-node:26c3",
            "helios-node:26c3/",
            "helios-node:26c3/uuid:55b9",
            "helios-node:26c3/node:26c3/",
        ] {
            let p = Place::parse(level);
            assert_eq!((p.node.as_deref(), p.path.as_str()), (Some("26c3"), ""));
            assert!(!p.is_folder(), "{level}");
        }
    }
}
