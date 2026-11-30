kind: internal

The no-widgets rule now also forbids hand painting (painters, hand-sized rects and the painter's drawing calls) in every Helios UI crate: helios-gui, helios-ui, helios-storage-ui, helios-rack and helios-feature-host share one Clippy rule, kept identical by `cargo xtask check`. Existing sites carry a narrow `#[expect]`: a to-do naming the egui-pop part that replaces them, or a permanent reason for drawing over the image.
