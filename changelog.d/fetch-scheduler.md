kind: changed

The Library's thumbnails come in the order you look at them. The grid tells the photo-access layer which photos it shows, and the layer fetches those first, then the next screen in the direction you scroll, then the rest. Photos that scrolled away before their fetch started wait their turn instead of holding up the ones on screen; a fetch already under way still finishes and is kept. The same photo asked by two views is fetched once. This applies to photos on this computer and on other nodes alike, and the time to fill the first screen is now written to the log.
