//! The LAN announce: how nodes find each other again on a home network
//! when their IP changes (a new DHCP lease, another Wi-Fi).
//!
//! - A node that listens for other nodes (its TLS port) announces the
//!   DNS-SD service [`SERVICE`] over `mDNS`, its TXT record carrying its
//!   vault id ([`TXT_ID`]) and its certificate fingerprint ([`TXT_KEY`])
//!   only: never a pairing token nor any secret. The announce says "I am
//!   here", nothing more: trust still comes from the pinned key.
//! - Every node browses for the service. One whose fingerprint is a known
//!   node's pinned key adds the address it answers at to that node's
//!   hints (`crate::nodes::add_hint`), which pings then try. An unknown
//!   fingerprint is ignored: pairing is unchanged.
//! - On by default; a node's config turns it off (`[lan] discovery =
//!   false`, [`Plan::of`]): then nothing is announced nor browsed.
//! - Quiet: a hint is written, and logged, only when the list changes;
//!   an announce heard again changes nothing.
//!
//! `mDNS` is the pure-Rust `mdns-sd` crate: no Avahi or Bonjour needed.

use std::net::IpAddr;
use std::sync::Arc;

use helios_inspect::reach::Reach;
use helios_vault::{Store, Vault};
use mdns_sd::{ServiceDaemon, ServiceEvent, ServiceInfo};

/// The environment variable that turns discovery off over any config
/// (`off`, `false` or `0`): the workspace sets it for every process cargo
/// runs (`.cargo/config.toml`), so test nodes never announce on the
/// real LAN. A value already in the environment wins over it.
pub const ENV: &str = "HELIOS_LAN_DISCOVERY";

/// Whether [`ENV`]'s value `value` turns discovery off.
pub fn env_says_off(value: Option<&str>) -> bool {
    value.is_some_and(|v| matches!(v.trim(), "off" | "false" | "0"))
}

/// The DNS-SD service type a node announces.
pub const SERVICE: &str = "_helios._tcp.local.";

/// The TXT key carrying the node's vault id.
pub const TXT_ID: &str = "id";

/// The TXT key carrying the node's certificate fingerprint (its key).
pub const TXT_KEY: &str = "fp";

/// How many of an announce's addresses become hints: a multi-homed node
/// (wired and Wi-Fi) is not let push every other hint out.
pub const ADDRESSES_PER_ANNOUNCE: usize = 2;

/// What a node announces: its vault id, its certificate fingerprint and
/// its TLS port.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Announce {
    pub vault_id: String,
    pub fingerprint: String,
    pub port: u16,
}

impl Announce {
    /// This node's announce, for its TLS port `port`.
    ///
    /// # Errors
    /// Its identity or certificate cannot be had.
    pub fn of<S: Store>(vault: &Vault<S>, port: u16) -> Result<Self, String> {
        let identity = crate::nodes::identity(vault)?;
        Ok(Announce {
            vault_id: identity["vault_id"]
                .as_str()
                .unwrap_or_default()
                .to_string(),
            fingerprint: crate::tls::certificate(vault)?.fingerprint,
            port,
        })
    }

    /// The TXT record: the vault id and the fingerprint, nothing else.
    pub fn txt(&self) -> Vec<(&'static str, String)> {
        vec![
            (TXT_ID, self.vault_id.clone()),
            (TXT_KEY, self.fingerprint.clone()),
        ]
    }

    /// The DNS-SD instance name: `helios-` and the vault id's start.
    pub fn instance(&self) -> String {
        let short: String = self.vault_id.chars().take(16).collect();
        format!("helios-{short}")
    }
}

/// What a node does on the LAN, from its config.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Plan {
    /// Discovery is off: nothing announced, nothing browsed.
    Off,
    /// Browse for known nodes, and announce this one when it listens
    /// (`Some` TLS port).
    On { port: Option<u16> },
}

impl Plan {
    /// The plan for a node whose config turns discovery `on` (the
    /// default) and that serves TLS on `port`, if it does.
    pub fn of(on: bool, port: Option<u16>) -> Self {
        if on { Plan::On { port } } else { Plan::Off }
    }

    /// Whether this plan announces the node.
    pub fn announces(&self) -> bool {
        matches!(self, Plan::On { port: Some(_) })
    }
}

/// A service a browse resolved: the fingerprint in its TXT record, its
/// port and its addresses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Heard {
    pub fingerprint: String,
    pub port: u16,
    pub addresses: Vec<IpAddr>,
}

/// Takes an announce heard on the LAN: when its fingerprint is a known
/// node's pinned key, its addresses become that node's hints. Whether a
/// known node's list changed (it is written, and logged, only then). An
/// unknown fingerprint, or this node's own, changes nothing.
pub fn heard<S: Store>(vault: &Vault<S>, heard: &Heard) -> bool {
    if heard.fingerprint.is_empty() || heard.port == 0 {
        return false;
    }
    let Ok(known) = vault.known_nodes() else {
        return false;
    };
    let Some((id, mut doc)) = known
        .into_iter()
        .find(|(_, d)| d["fingerprint"].as_str() == Some(heard.fingerprint.as_str()))
    else {
        return false;
    };
    let mut changed = Vec::new();
    for ip in usable(&heard.addresses) {
        let address = Reach::Tls {
            host: ip.to_string(),
            port: heard.port,
        }
        .to_string();
        if crate::nodes::add_hint(&mut doc, &address) {
            changed.push(address);
        }
    }
    if changed.is_empty() {
        return false;
    }
    match vault.set_known_node(&id, Some(&doc)) {
        Ok(()) => {
            log::info!(
                target: "helios::node",
                "node {id} announced itself on the LAN at {}, kept as a hint",
                changed.join(", ")
            );
            true
        }
        Err(e) => {
            log::warn!(target: "helios::node", "node {id}: LAN hint not kept: {e}");
            false
        }
    }
}

/// The addresses of an announce worth dialing, best first: IPv4 ones,
/// then IPv6 ones not link-local (those need an interface to be told),
/// at most [`ADDRESSES_PER_ANNOUNCE`].
fn usable(addresses: &[IpAddr]) -> Vec<IpAddr> {
    let mut v4: Vec<IpAddr> = addresses.iter().copied().filter(IpAddr::is_ipv4).collect();
    let mut v6: Vec<IpAddr> = addresses
        .iter()
        .copied()
        .filter(|ip| match ip {
            IpAddr::V6(v6) => !v6.is_unicast_link_local() && !v6.is_unspecified(),
            IpAddr::V4(_) => false,
        })
        .collect();
    v4.sort();
    v6.sort();
    v4.into_iter()
        .chain(v6)
        .filter(|ip| !ip.is_unspecified())
        .take(ADDRESSES_PER_ANNOUNCE)
        .collect()
}

/// The LAN announce and browse, running while it is kept: dropping it
/// withdraws the announce and stops browsing.
pub struct Lan {
    daemon: ServiceDaemon,
    announced: Option<String>,
}

impl Lan {
    /// Starts `plan` for `vault`: browses for known nodes on a thread of
    /// its own, and announces this node when it listens. `None` for
    /// [`Plan::Off`].
    ///
    /// # Errors
    /// `mDNS` cannot start (no network interface, a socket refused), or the
    /// announce cannot be made.
    pub fn start<S: Store + Send + 'static>(
        vault: Arc<Vault<S>>,
        plan: &Plan,
    ) -> Result<Option<Self>, String> {
        let Plan::On { port } = plan else {
            return Ok(None);
        };
        let daemon = ServiceDaemon::new().map_err(|e| format!("mDNS: {e}"))?;
        let own = match port {
            Some(port) => Some(Announce::of(&vault, *port)?),
            None => None,
        };
        let announced = match &own {
            Some(own) => {
                let txt = own.txt();
                let txt: Vec<(&str, &str)> = txt.iter().map(|(k, v)| (*k, v.as_str())).collect();
                let instance = own.instance();
                let info = ServiceInfo::new(
                    SERVICE,
                    &instance,
                    &format!("{instance}.local."),
                    "",
                    own.port,
                    &txt[..],
                )
                .map_err(|e| format!("mDNS announce: {e}"))?
                .enable_addr_auto();
                let fullname = info.get_fullname().to_string();
                daemon
                    .register(info)
                    .map_err(|e| format!("mDNS announce: {e}"))?;
                log::info!(
                    target: "helios::node",
                    "announced on the LAN as {instance} ({SERVICE}, port {})",
                    own.port
                );
                Some(fullname)
            }
            None => None,
        };
        let events = daemon
            .browse(SERVICE)
            .map_err(|e| format!("mDNS browse: {e}"))?;
        let own_key = own.map(|o| o.fingerprint);
        std::thread::Builder::new()
            .name("helios-lan".into())
            .spawn(move || {
                // Ends when the daemon stops (the `Lan` dropped).
                while let Ok(event) = events.recv() {
                    let ServiceEvent::ServiceResolved(found) = event else {
                        continue;
                    };
                    let Some(key) = found.get_property_val_str(TXT_KEY) else {
                        continue;
                    };
                    if own_key.as_deref() == Some(key) {
                        continue;
                    }
                    heard(
                        &vault,
                        &Heard {
                            fingerprint: key.to_string(),
                            port: found.port,
                            addresses: found
                                .addresses
                                .iter()
                                .map(mdns_sd::ScopedIp::to_ip_addr)
                                .collect(),
                        },
                    );
                }
            })
            .map_err(|e| format!("mDNS browse thread: {e}"))?;
        Ok(Some(Lan { daemon, announced }))
    }

    /// Whether this node is announced.
    pub fn announced(&self) -> bool {
        self.announced.is_some()
    }
}

impl Drop for Lan {
    fn drop(&mut self) {
        if let Some(fullname) = &self.announced {
            let _ = self.daemon.unregister(fullname);
        }
        let _ = self.daemon.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_txt_record_carries_the_id_and_the_key_only() {
        let own = Announce {
            vault_id: "v".repeat(32),
            fingerprint: "f".repeat(64),
            port: 7879,
        };
        let txt = own.txt();
        let keys: Vec<&str> = txt.iter().map(|(k, _)| *k).collect();
        assert_eq!(keys, [TXT_ID, TXT_KEY]);
        assert_eq!(own.instance(), format!("helios-{}", "v".repeat(16)));
    }

    #[test]
    fn with_discovery_off_nothing_is_announced_nor_started() {
        assert_eq!(Plan::of(false, Some(7879)), Plan::Off);
        assert!(!Plan::of(false, Some(7879)).announces());
        assert!(Plan::of(true, Some(7879)).announces());
        assert!(!Plan::of(true, None).announces());
        let vault = Arc::new(Vault::new(helios_vault::MemoryStore::default()));
        assert!(Lan::start(vault, &Plan::Off).unwrap().is_none());
    }

    #[test]
    fn link_local_ipv6_is_no_hint_and_ipv4_comes_first() {
        let ips: Vec<IpAddr> = ["fe80::1", "2001:db8::7", "192.168.1.9", "10.0.0.4"]
            .iter()
            .map(|s| s.parse().unwrap())
            .collect();
        let got: Vec<String> = usable(&ips).iter().map(ToString::to_string).collect();
        assert_eq!(got, ["10.0.0.4", "192.168.1.9"]);
    }
}
