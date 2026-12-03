kind: fixed

The image viewport's render threads end with their viewport: dropping it now waits for the render in flight instead of leaving the thread running. A render still compiling a GPU shader when the process exited could crash the process at exit (seen as a calibration test killed by SIGSEGV after it passed).
