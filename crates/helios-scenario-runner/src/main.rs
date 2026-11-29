//! Helios's scenarios run live: egui-pop's scenario command line
//! (`egui_pop_test::scenario::live::cli`), built in this workspace so the
//! box's `scenarios` and `journey` jobs need no other checkout. A crate of
//! its own, not an example of helios-gui: an example builds with
//! helios-gui's dev-dependencies, whose features changed the release build
//! of helios-gui itself, so the box built the desktop twice. It drives a `helios-gui` already running with its agent
//! socket on (`EGUI_POP_AGENT_SOCKET`) and writable (`HELIOS_AGENT_PRESET=scenario+private`),
//! the runner paired by the token Helios issued at start: `--token`,
//! `--token-file`, else `EGUI_POP_AGENT_TOKEN` or
//! `EGUI_POP_AGENT_TOKEN_FILE`, as given to helios-gui; see docs/gui.md,
//! "Agents".
//!
//! ```text
//! scenarios --socket PATH [--out DIR] [--var NAME=VALUE]... [--shot CAPABILITY ARGS_JSON]
//!           [--deadline-ms N] [--connect-ms N] [--token TOKEN | --token-file PATH] FILE_OR_DIR...
//! ```

#[cfg(unix)]
fn main() {
    std::process::exit(egui_pop_test::scenario::live::cli::main(
        std::env::args().skip(1).collect(),
    ));
}

#[cfg(not(unix))]
fn main() {
    eprintln!("live scenarios need a Unix socket");
    std::process::exit(2);
}
