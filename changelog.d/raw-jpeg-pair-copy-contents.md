kind: added

A backup rule can say which files of a RAW+JPEG pair each of its levels copies: every file (the default), the RAW only, or the JPEG only, set apart for the minimum and the target (`contents` in the rule). A JPEG-only photo's JPEG is always copied, being its only original. A card is now judged safe to format by each photo's own rule: it stays unsafe while any file that rule asks for is short of its copies, and a JPEG the rule asks no copy of counts as kept by its Library copy, counted apart on the card (`kept_single`).
