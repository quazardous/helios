kind: added

A darktable import brings each photo's position: from the darktable library (`latitude`, `longitude`, `altitude`) and from darktable sidecars (`exif:GPSLatitude`, `exif:GPSLongitude`, `exif:GPSAltitude`, in the `45,30.123N` form darktable writes). A position is written only where the photo has none, so one you set is never overwritten, and one out of range is left out.
