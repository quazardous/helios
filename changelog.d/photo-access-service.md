kind: added

`helios photo get ID --rendition thumb.256|thumb.1024|original [--out FILE|-]` reads a photo's rendition from its node, through a stream ticket. The node's new photo-access layer answers each photo of a batched ask at once (ready, coming, or unavailable and why) from the best copy its drivers offer: the cache, then a local disk, then a mounted card, an unplugged card skipped for another copy.
