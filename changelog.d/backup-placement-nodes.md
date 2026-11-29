kind: added

Backups reach across paired nodes: with a backup strategy made of rules, a photo on the desktop gets its copy on a NAS node's backup disk, sent over the node link, verified on the NAS and counted on both sides; a protected NAS disk is chosen before a second desktop disk. An offline node's disks are never written to: the copy goes to another disk, or the shortfall is reported, and the NAS copy follows once it is back. A copy on an offline node keeps counting for 30 days after its last check, and the backup report says where it relies on one.
