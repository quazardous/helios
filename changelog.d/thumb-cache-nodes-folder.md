kind: fixed

The desktop's thumbnail cache no longer treats the node's folder of fetched thumbnails (`nodes/`, beside its own) as its own. It counted those thumbnails against its size limit, evicted them, and deleted the partial file of a fetch in flight, so thumbnails fetched from other nodes could vanish or arrive truncated without a word. The cache now lists only its own folders, and a file it fails to remove, or a fetched thumbnail the node fails to keep, is logged.
