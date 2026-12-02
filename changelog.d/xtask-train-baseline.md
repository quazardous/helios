kind: internal

`cargo xtask gate`: a red train first looks at `next`'s own result on the red job and stops with "next is red on <job>: fix next first" when `next` is red too, blaming nobody; a train or a gate removes its box target under the name the box gives it (`target/gate_train-…`); `manifest check` and `cargo xtask check` refuse a Benchfile job without an `about` or with one over the box's 120 characters.
