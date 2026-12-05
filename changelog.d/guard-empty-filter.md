kind: internal

A box test job whose filter matches no test ("no tests to run") is now a red that names the job and the pull requests that asked for it. The gate no longer reruns the whole crate and calls the job flaky. `cargo xtask manifest check` refuses such a filter before the gate, by reading the crate's test names from its sources, and a unit test checks that every registry guard's filter matches a test.
