kind: internal

GUI tests start faster: the theme parser, the translation catalogues, egui and the icon and font crates build optimized in test builds, and the built-in themes are parsed once per process. A shell's construction went from about 1.5 s to 0.5 s.
