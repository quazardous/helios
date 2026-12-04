kind: changed

The Library's thumbnails come through the photo-access layer: on a cache miss the grid asks the node for each photo's thumbnail wherever its copy is (a disk here, a card, another node), by batches, instead of reading a path noted when the Library was shown. A photo with no thumbnail now says why on its cell, with the layer's symbol and words: its node offline, its card unplugged, its file unreadable, rather than the file type's placeholder alone. A photo held only on another node gets its thumbnail as soon as its cell asks, not after the next exchange with that node.
