kind: fixed

A recent phone JPEG (Ultra HDR, as a Pixel writes it) no longer shows a grey thumbnail at the wrong shape: the thumbnail is read from the photo's own picture, never from the gain map or another image the file stores after it, and an Exif thumbnail with bands is not taken for the photo. Thumbnails made badly before are made again once, in the background. A new "Regenerate Thumbnails" entry in the photo menu and the command palette makes the selected photos' thumbnails again from their files, their cells showing their loading state meanwhile.
