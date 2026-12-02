kind: changed

In the Library's sources, a node that cannot be reached keeps its node icon with a small offline mark on it ("Offline" under the pointer), instead of its icon being replaced. The details view's thumbnails are drawn by egui-pop as pictures that leave clicks to their row, and the filters kept as text (recent filters, the filter in force) are written by egui-pop's filter, quoted values included (`tag:"New York"`).
