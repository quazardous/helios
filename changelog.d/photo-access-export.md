kind: changed

An export asks the photo-access layer for each photo's original, wherever its copy is (a disk, a card, the cache, another node), instead of opening a file it picked itself. A photo held only on another node is now exported: its original is fetched, two at a time, and cancelling the export cancels the fetch under way. A photo that cannot be read now fails alone with the layer's reason ("On Ann's card, unplugged", "On cloudy, offline"), the other photos exported.
