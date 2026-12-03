kind: added

Photos have a position, read from the file's GPS block at import (a one-time background job fills in photos already in the Library). The Metadata section's Location row shows it and takes one typed in decimal degrees or degrees, minutes and seconds, set on every selected photo as one undoable step; a file read again never overwrites it. The search takes `gps:yes` and `gps:no`, and a position is private data, masked for agents not allowed private data.
