kind: fixed
release: patch

Photos held on another node show their thumbnails again after that node moves to this version. Moving its caches into `.cache/helios` left the thumbnails it had published still recorded at their old place, so it answered that it knew no copy of them, and the Library showed a placeholder with a warning badge instead.
