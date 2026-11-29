kind: changed

Changes to the same module now amend the photo's open undo step, as in darktable: dragging the exposure several times in a row is one Ctrl+Z, and a drag after another kind of change stays its own step under its own name. Another module, an undo, a workspace change or leaving the photo seals the step, and the new Commit command (`photo.commit`) seals it by hand. A value typed into a parameter's field stays an undo step of its own. The history rebuilt after a restart keeps the same steps.
