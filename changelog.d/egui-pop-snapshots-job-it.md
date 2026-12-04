kind: internal

Bench box: the `egui-pop-snapshots` job runs every test of egui-pop-gallery's one test executable, `it`, under nextest with `UPDATE_SNAPSHOTS=1`, so one run rewrites every gallery image (drag cursors and the window pages included, which the former module list missed). `filter=` narrows it to some tests, and the job returns the images that differ from the committed ones, their diffs and their list.
