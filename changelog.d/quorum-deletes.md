kind: changed

Deleting a photo now puts it in the Library trash: no file is touched and every copy stays, it can be restored, and the trash (20 GB by default, `library.trash.quota_gb`) purges its oldest photos when full, on Empty Trash, or before Helios gives up any copy of a live photo for room; a purge deletes every copy on every node. Removing copies of a photo that stays is checked against its copy quorum instead of refused on storage places.
