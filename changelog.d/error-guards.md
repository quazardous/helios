kind: internal

Guards against errors shown outside the notice router. `cargo xtask error-sites` (run by `cargo xtask lint`, so by pr-lint and CI) counts, per file, the toasts built by hand, badges carrying a computed message, `text_tone(Tone::Danger, …)` lines, `colored_label` calls and `status.danger` used to colour text; its allowlist (`xtask/allow/error-sites.toml`) can only go down. Clippy refuses `Ui::colored_label` in the developer tools too, and `Toasts::notify` / `notify_in` in the UI crates: the notice router keeps the one exception.
