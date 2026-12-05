kind: internal

`cargo xtask bench-remote` no longer takes the shell's own names in a box command (`${1}`, `${?}`, `${arr[0]}`) for job parameters it must be given; a test pins that the real `lint` job needs none.
