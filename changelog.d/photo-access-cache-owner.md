kind: changed

A library's caches (thumbnails, and the thumbnails and originals fetched from other nodes) now live in `.cache/helios/` beside the catalogue, a folder that holds nothing else and can be deleted while Helios is stopped; the first start moves them from `.helios/` once, safely if cut halfway. The originals' size limit is kept by one owner that never evicts a file still being written or one just handed out to be opened.
