//! The Settings app's Storage and Backup pages, declared for its manifest
//! (the desktop places them in its own): the volume table, the backup
//! strategy and the backup wizard, each read and written through the
//! commands of [`crate::admin`].

use egui_pop::api::admin::model::Field;
use egui_pop::api::admin::model::hooks::{Hook, Problem};
use egui_pop::api::admin::model::{
    Action, Clauses as _, Confirmation, Detail, FieldKind, Records, RowField, SectionBuilder,
    Status, Tone, Wizard,
};
use helios_core::Message;
use serde_json::{Value as Json, json};

/// The backup wizard's id: "Set up backups…" on the Backup scope's
/// strategy opens it.
pub const BACKUP_WIZARD: &str = "backup.setup";

/// The backup wizard: how many copies, on which disks, one off site
/// (asked only for two copies or more), when they are made; a summary,
/// then `library.setUpBackups` with the choices.
pub fn backup_wizard(t: &dyn Fn(Message) -> String) -> Wizard {
    use crate::admin::SET_UP_STRATEGY as SET_UP_STRATEGY_COMMAND;
    let field = |key: &str, title: Message, kind| Field::draft(BACKUP_WIZARD, key, &t(title), kind);
    let copies = (1..=5).fold(
        field(
            "copies",
            Message::new("gui-backup-wizard-copies", "Copies of each photo"),
            FieldKind::Choice,
        ),
        |f, n| f.choice(json!(n), &n.to_string()),
    );
    Wizard::new(
        BACKUP_WIZARD,
        &t(Message::new("gui-backup-wizard", "Set up backups")),
        SET_UP_STRATEGY_COMMAND,
    )
    .description(&t(Message::new(
        "gui-backup-wizard-about",
        "Helios keeps verified copies of every photo on your backup disks: choose how many, where, and when.",
    )))
    .step(
        "copies",
        &t(Message::new("gui-backup-wizard-step-copies", "Copies")),
        |s| {
            s.description(&t(Message::new(
                "gui-backup-wizard-copies-about",
                "Each copy is on a different disk, besides the photo in the library. Two copies survive a disk failing.",
            )))
            .field(copies.default_value(json!(2)));
        },
    )
    .step(
        "destination",
        &t(Message::new("gui-backup-wizard-step-destination", "Disks")),
        |s| {
            s.field(
                field(
                    "destination",
                    Message::new("gui-backup-wizard-destination", "Copy to"),
                    FieldKind::Choice,
                )
                .choice(
                    json!("storage"),
                    &t(Message::new(
                        "gui-backup-wizard-destination-storage",
                        "Any storage place",
                    )),
                )
                .required()
                .help(&t(Message::new(
                    "gui-backup-wizard-destination-help",
                    "Mark a disk as storage on Storage › Volumes; one disk per copy.",
                ))),
            );
        },
    )
    .step(
        "off-site",
        &t(Message::new("gui-backup-wizard-step-off-site", "Off site")),
        |s| {
            s.field(
                field(
                    "offSite",
                    Message::new(
                        "gui-backup-wizard-off-site",
                        "Keep one of the copies off site",
                    ),
                    FieldKind::Toggle,
                )
                .default_value(json!(false))
                .help(&t(Message::new(
                    "gui-backup-wizard-off-site-help",
                    "A disk kept elsewhere survives a fire or a theft: mark it off site on Storage › Volumes.",
                ))),
            );
        },
    )
    .when("form.copies != '1'")
    .step(
        "when",
        &t(Message::new("gui-backup-wizard-step-when", "When")),
        |s| {
            s.description(&t(Message::new(
                "gui-backup-wizard-when-about",
                "Back up now on the Backup page makes copies at any time.",
            )))
            .field(
                field(
                    "onImport",
                    Message::new("gui-backup-wizard-on-import", "After each import"),
                    FieldKind::Toggle,
                )
                .default_value(json!(true)),
            )
            .field(
                field(
                    "onConnect",
                    Message::new(
                        "gui-backup-wizard-on-connect",
                        "When a backup disk is plugged in",
                    ),
                    FieldKind::Toggle,
                )
                .default_value(json!(true)),
            );
        },
    )
    .verb(&t(Message::new("gui-backup-wizard-finish", "Use this strategy")))
}

/// The Storage scope's volume table: every volume known
/// (`library.volumes`), toned by its state: its name edited in place, a
/// toggle per role, the off-site and RAID flags, its space as a meter,
/// when and where it was last seen, and its actions ("Mark this disk…"
/// and "Forget…" ask first).
pub fn volumes_section(
    s: &mut SectionBuilder<'_>,
    t: &dyn Fn(Message) -> String,
    forget_volume: &str,
) {
    use crate::admin::{
        MARK_VOLUME as MARK_VOLUME_COMMAND, VOLUME_ROLE as VOLUME_ROLE_COMMAND,
        VOLUME_SET as VOLUME_SET_COMMAND, VOLUMES as VOLUMES_COMMAND,
    };
    use helios_storage::Role;
    s.description(&t(Message::new(
        "gui-storage-intro",
        "The disks Helios has seen. Name them and say what each is for: Helios writes only to library, archive, backup and scratch disks.",
    )));
    s.status(Status::command(
        "volumes-summary",
        &t(Message::new("gui-settings-volumes-seen", "Volumes")),
        VOLUMES_COMMAND,
        "/summary",
    ));
    let volume = json!({ "volume": "${row.id}" });
    let set = |key: &str| json!({ "volume": "${row.id}", key: "${value}" });
    let mut table = Records::command("volumes", "", VOLUMES_COMMAND, "/volumes", "id")
        .column("name", &t(Message::new("gui-settings-volume-name", "Name")))
        .column(
            "stateText",
            &t(Message::new("gui-settings-volume-state", "State")),
        )
        .column("kind", &t(Message::new("gui-settings-volume-kind", "Kind")))
        .row_field(
            RowField::text(
                "name",
                &t(Message::new("gui-settings-volume-name", "Name")),
                VOLUME_SET_COMMAND,
                set("name"),
            )
            .help(&t(Message::new(
                "gui-storage-name-hint",
                "Its name; Enter saves it",
            ))),
        );
    for role in Role::ALL {
        let name = serde_json::to_value(role)
            .ok()
            .and_then(|v| v.as_str().map(String::from))
            .unwrap_or_default();
        table = table.row_field(RowField::toggle(
            &format!("role_{name}"),
            &t(crate::page::role_text(role)),
            VOLUME_ROLE_COMMAND,
            json!({ "volume": "${row.id}", "role": name, "on": "${value}" }),
        ));
    }
    let table = table
        .row_field(
            RowField::toggle(
                "offSite",
                &t(Message::new("gui-storage-off-site", "Off site")),
                VOLUME_SET_COMMAND,
                set("offSite"),
            )
            .help(&t(Message::new(
                "gui-storage-off-site-hint",
                "Kept away from the other disks (another building)",
            ))),
        )
        .row_field(
            RowField::toggle(
                "raid",
                &t(Message::new("gui-storage-raid", "RAID")),
                VOLUME_SET_COMMAND,
                set("raid"),
            )
            .help(&t(Message::new(
                "gui-storage-raid-note",
                "A RAID counts as one copy: it survives a dead disk, not a deletion or a theft.",
            ))),
        )
        .meter(
            "used",
            &t(Message::new("gui-settings-volume-space", "Space")),
            "space",
        )
        .column(
            "photos",
            &t(Message::new("gui-settings-volume-photos", "Photos")),
        )
        .column(
            "sourcesText",
            &t(Message::new("gui-settings-volume-sources", "Import sources")),
        )
        .column(
            "backupText",
            &t(Message::new("gui-settings-volume-backup", "Backup")),
        )
        .column(
            "seen",
            &t(Message::new("gui-settings-volume-seen", "Seen")),
        )
        .tone("tone")
        .row_action(
            Action::command(MARK_VOLUME_COMMAND)
                .title(&t(Message::new("gui-storage-mark", "Mark this disk…")))
                .args(volume.clone())
                .when("row.weak")
                .confirmation(Confirmation::new(
                    &t(Message::new(
                        "gui-storage-mark-title",
                        "Mark { $disk }?",
                    )
                    .with("disk", "${row.name}")),
                    &t(Message::new(
                        "gui-storage-mark-explain",
                        "This disk is known only by its label and size, so Helios could take another disk for it. Marking it writes a small file, .helios/volume.json, at its root: nothing else on the disk changes.",
                    )),
                    &t(Message::new(
                        "gui-storage-mark-confirm",
                        "Write the identity file",
                    )),
                )),
        )
        .row_action(
            Action::command("library.map.scanNow")
                .title(&t(Message::new("gui-settings-volume-scan", "Scan now")))
                .args(volume.clone()),
        )
        .row_action(
            Action::command(forget_volume)
                .title(&t(Message::new("gui-settings-volume-forget", "Forget…")))
                .args(volume)
                .danger()
                .confirmation(
                    Confirmation::new(
                        &t(Message::new(
                            "gui-settings-volume-forget-title",
                            "Forget what was seen on { $disk }?",
                        )
                        .with("disk", "${row.name}")),
                        &t(Message::new(
                            "gui-storage-forget-hint",
                            "Drops what the image map knows of this volume's files not in the Library; the volume stays known",
                        )),
                        &t(Message::new("gui-settings-volume-forget-verb", "Forget")),
                    )
                    .danger(),
                ),
        )
        .empty(
            &t(Message::new(
                "gui-settings-volumes-none",
                "No volume known yet: plug in a disk.",
            )),
            None,
        )
        .refresh("storage.*");
    s.table(table);
}

/// The Backup scope's strategy, edited in place: on or off, how many
/// copies, where, one off site, when copies are made (each written at
/// once through `library.setBackupStrategy`); its disks plugged in and
/// "Back up now".
pub fn strategy_section(s: &mut SectionBuilder<'_>, t: &dyn Fn(Message) -> String) {
    use crate::BACKUP_NOW as BACKUP_NOW_COMMAND;
    use crate::admin::{SET_STRATEGY as SET_STRATEGY_COMMAND, STRATEGY as BACKUP_STRATEGY_COMMAND};
    let part = |key: &str| json!({ "key": key, "value": "${value}" });
    let toggle = |key: &str, title: Message| {
        RowField::toggle(key, &t(title), SET_STRATEGY_COMMAND, part(key)).when("row.on")
    };
    let copies: Vec<(Json, String)> = (1..=5).map(|n| (json!(n), n.to_string())).collect();
    let copies: Vec<(Json, &str)> = copies
        .iter()
        .map(|(v, l)| (v.clone(), l.as_str()))
        .collect();
    s.list(
        Records::command("strategy", "", BACKUP_STRATEGY_COMMAND, "", "set")
            .titles("summaryText", None)
            .tone("tone")
            .row_field(RowField::toggle(
                "on",
                &t(Message::new(
                    "gui-storage-backup-on",
                    "Keep verified backup copies of every photo",
                )),
                SET_STRATEGY_COMMAND,
                part("on"),
            ))
            .row_field(
                RowField::choice(
                    "copies",
                    &t(Message::new("gui-settings-strategy-copies", "Copies")),
                    &copies,
                    SET_STRATEGY_COMMAND,
                    part("copies"),
                )
                .when("row.on"),
            )
            .row_field(
                RowField::choice(
                    "destination",
                    &t(Message::new("gui-settings-strategy-destinations", "On")),
                    &[],
                    SET_STRATEGY_COMMAND,
                    part("destination"),
                )
                .choices_from("destinationChoices")
                .when("row.on"),
            )
            .row_field(toggle(
                "offSite",
                Message::new("gui-storage-backup-off-site", "One of them off site"),
            ))
            .row_field(toggle(
                "onImport",
                Message::new("gui-storage-backup-on-import", "After each import"),
            ))
            .row_field(toggle(
                "onConnect",
                Message::new(
                    "gui-storage-backup-on-connect",
                    "When a backup disk is plugged in",
                ),
            ))
            .refresh("storage.*"),
    );
    s.status(Status::command(
        "strategy-online",
        &t(Message::new(
            "gui-settings-strategy-online",
            "Disks plugged in",
        )),
        BACKUP_STRATEGY_COMMAND,
        "/online",
    ));
    s.action(
        Action::command(BACKUP_NOW_COMMAND)
            .title(&t(Message::new("gui-storage-backup-now", "Back up now")))
            .primary(),
    );
    s.action(
        Action::command(egui_pop::api::admin::CMD_WIZARD_OPEN.as_str())
            .title(&t(Message::new(
                "gui-backup-wizard-open",
                "Set up backups…",
            )))
            .args(json!({ "id": BACKUP_WIZARD })),
    );
}

/// The "Add a node" form's id: a full page of the Settings app, opened
/// by `storage.nodes.add` (the desktop's) or "Add a node…" on Storage ›
/// Nodes.
pub const ADD_NODE_WIZARD: &str = "storage.nodes.add";

/// The `validate` hook of the form's enrolment file field.
pub const CHECK_ENROL: &str = "storage.nodes.enrolFile.check";

/// The draft key holding the enrolment file's path.
pub const ENROL_KEY: &str = "enrol";

/// Storage › Nodes: every node of the network (`storage.nodes`), this
/// computer first, each with its state, toned (online, or offline since
/// a day), its Helios version and the symbol of its state against this
/// computer (behind, ahead, incompatible: the reason in its tip), the
/// package it runs from, when it was last seen, its latency and whether
/// it listens; "Ping now" and "How to update" on its row (the
/// instruction for its package, copied on the user's go); how the last
/// add ended, with its reason when the node refused, and the enrolment
/// file left to delete; "Add a node…".
pub fn nodes_section(s: &mut SectionBuilder<'_>, t: &dyn Fn(Message) -> String) {
    use crate::nodes::{DELETE_FILE, NODES, PING, RESUME_ADD};
    s.description(&t(Message::new(
        "gui-nodes-intro",
        "Other computers running Helios, such as a NAS, that keep or back up the library's photos.",
    )));
    s.list(
        // No add ran: no row, and no words either (the framework's
        // "Nothing here yet." would show above the node list).
        Records::command("added", "", NODES, "/added", "state")
            .titles("text", Some("subtitle"))
            .empty("", None)
            .tone("tone")
            .row_action(
                Action::command(DELETE_FILE)
                    .title(&t(Message::new(
                        "gui-nodes-delete-file",
                        "Delete the enrolment file",
                    )))
                    .args(json!({ "path": "${row.left}" }))
                    .when("row.left")
                    .confirmation(Confirmation::new(
                        &t(Message::new(
                            "gui-nodes-delete-file-title",
                            "Delete the enrolment file?",
                        )),
                        &t(Message::new(
                            "gui-nodes-delete-file-explain",
                            "The node is added: the file can add no other computer, and deleting it leaves nothing behind.",
                        )),
                        &t(Message::new("gui-nodes-delete-file-verb", "Delete")),
                    )),
            )
            .refresh("storage.*"),
    );
    s.table(
        Records::command("nodes", "", NODES, "/nodes", "id")
            .column("name", &t(Message::new("gui-nodes-name", "Name")))
            .icon(
                "stateIcon",
                &t(Message::new("gui-nodes-state", "State")),
                None,
            )
            .icon("kindIcon", &t(Message::new("gui-nodes-kind", "Kind")), None)
            .column(
                "versionShort",
                &t(Message::new("gui-nodes-version", "Version")),
            )
            .icon(
                "versionIcon",
                &t(Message::new("gui-nodes-version-state", "Version state")),
                None,
            )
            .icon(
                "packageIcon",
                &t(Message::new("gui-nodes-package", "Package")),
                None,
            )
            .icon(
                "healthIcon",
                &t(Message::new("gui-nodes-health", "Health")),
                None,
            )
            .meter(
                "space",
                &t(Message::new("gui-nodes-space", "Space")),
                "spaceText",
            )
            .column(
                "lastSeenShort",
                &t(Message::new("gui-nodes-detail-last-seen", "Last seen")),
            )
            .column(
                "latencyShort",
                &t(Message::new("gui-nodes-detail-latency", "Latency")),
            )
            .column(
                "listenText",
                &t(Message::new("gui-nodes-listen", "Listen role")),
            )
            .row_action(
                Action::command(PING)
                    .title(&t(Message::new("gui-nodes-ping", "Ping now")))
                    .args(json!({ "id": "${row.id}" }))
                    .when("row.pingable"),
            )
            // The instruction for the node's package, shown before it is
            // copied: Helios runs none of it.
            .row_action(
                Action::command("clipboard.write")
                    .title(&t(Message::new("gui-nodes-how-to-update", "How to update")))
                    .args(json!({
                        "format": "text/plain",
                        "data": "${row.updateCommand}",
                        "title": "${row.updateTitle}",
                    }))
                    .when("row.updatable")
                    .confirmation(Confirmation::new(
                        "${row.updateTitle}",
                        "${row.updateText}",
                        &t(Message::new("gui-nodes-update-copy", "Copy")),
                    )),
            )
            // A node enrolled whose join stopped: finished with no new
            // enrolment file.
            .row_action(
                Action::command(RESUME_ADD)
                    .title(&t(Message::new("gui-nodes-resume-add", "Finish adding")))
                    .args(json!({ "id": "${row.id}" }))
                    .when("row.resumable"),
            )
            .tone("tone")
            // Its whole status record, a line each, in a sheet over the
            // window: what the row's symbols say, in words.
            .detail(
                Detail::new()
                    .title("name")
                    .line(
                        "stateText",
                        &t(Message::new("gui-nodes-detail-state", "Status")),
                    )
                    .line("kindText", &t(Message::new("gui-nodes-kind", "Kind")))
                    .line(
                        "versionText",
                        &t(Message::new("gui-nodes-version", "Version")),
                    )
                    .line(
                        "packageText",
                        &t(Message::new("gui-nodes-package", "Package")),
                    )
                    .line(
                        "updateText",
                        &t(Message::new("gui-nodes-how-to-update", "How to update")),
                    )
                    .line(
                        "systemText",
                        &t(Message::new("gui-nodes-detail-system", "System")),
                    )
                    .line("healthText", &t(Message::new("gui-nodes-health", "Health")))
                    .line(
                        "foldersText",
                        &t(Message::new("gui-nodes-detail-folders", "Safe folders")),
                    )
                    .line(
                        "lastSeenText",
                        &t(Message::new("gui-nodes-detail-last-seen", "Last seen")),
                    )
                    .line(
                        "latencyText",
                        &t(Message::new("gui-nodes-detail-latency", "Latency")),
                    )
                    .line(
                        "statusDetail",
                        &t(Message::new("gui-nodes-detail-record", "Whole record")),
                    ),
            )
            .empty(
                &t(Message::new(
                    "gui-nodes-none",
                    "No other node known yet: add one with its enrolment file.",
                )),
                None,
            )
            .refresh("storage.*"),
    );
    members_table(s, t);
    s.action(
        // A small wizard: a sheet over the window, this page under it.
        Action::command(helios_ui::small_wizard::open_command())
            .title(&t(Message::new("gui-nodes-add-open", "Add a node…")))
            .args(helios_ui::small_wizard::open_args(ADD_NODE_WIZARD, None))
            .primary(),
    );
}

/// The library's members (`storage.nodes.members`): each one's name and
/// state as an icon (who admitted it and when in its tooltip), and
/// "Remove from the library" on a member other than this computer,
/// confirmed in the page before the signed removal is written.
fn members_table(s: &mut SectionBuilder<'_>, t: &dyn Fn(Message) -> String) {
    use crate::nodes::{MEMBERS, REMOVE_MEMBER};
    s.table(
        Records::command("members", "", MEMBERS, "/members", "vault_id")
            .column("name", &t(Message::new("gui-nodes-member-name", "Member")))
            .icon(
                "stateIcon",
                &t(Message::new("gui-nodes-member-state", "Membership")),
                None,
            )
            .row_action(
                Action::command(REMOVE_MEMBER)
                    .title(&t(Message::new(
                        "gui-nodes-member-remove",
                        "Remove from the library",
                    )))
                    .args(json!({ "vault_id": "${row.vault_id}" }))
                    .when("row.removable")
                    .confirmation(Confirmation::new(
                        &t(Message::new(
                            "gui-nodes-member-remove-title",
                            "Remove this computer from the library?",
                        )),
                        &t(Message::new(
                            "gui-nodes-member-remove-explain",
                            "Every member learns of it and stops exchanging with it. It cannot join the library again.",
                        )),
                        &t(Message::new("gui-nodes-member-remove-verb", "Remove")),
                    )),
            )
            .empty(
                &t(Message::new(
                    "gui-nodes-members-none",
                    "The library has no members yet: they come with the first node added.",
                )),
                None,
            )
            .refresh("storage.*"),
    );
}

/// The "Add a node" form: the enrolment file (chosen, or dropped on
/// Helios), checked as it is chosen ([`CHECK_ENROL`]: expired, an
/// unknown version, not one), then what it says of the node (its name,
/// addresses and short fingerprint, never its token); Add runs
/// `storage.nodes.addEnrolled`, off the interface's thread.
pub fn add_node_wizard(t: &dyn Fn(Message) -> String) -> Wizard {
    use crate::nodes::{ADD_ENROLLED, ENROL_FILE, EXTENSION};
    Wizard::new(
        ADD_NODE_WIZARD,
        &t(Message::new("gui-nodes-add", "Add a node")),
        ADD_ENROLLED,
    )
    .description(&t(Message::new(
        "gui-nodes-add-about",
        "On the node, helios-node enrol writes an enrolment file: bring it to this computer, then choose it here or drop it on Helios.",
    )))
    .step(
        "file",
        &t(Message::new("gui-nodes-add-step-file", "Enrolment file")),
        |s| {
            s.field(
                Field::draft(
                    ADD_NODE_WIZARD,
                    ENROL_KEY,
                    &t(Message::new("gui-nodes-add-file", "Enrolment file")),
                    FieldKind::Path,
                )
                .open_file(&[EXTENSION])
                .dialog_title(&t(Message::new(
                    "gui-nodes-add-file-dialog",
                    "Choose an enrolment file",
                )))
                .filter_name(&t(Message::new(
                    "gui-nodes-add-file-filter",
                    "Enrolment files",
                )))
                .required()
                .validate(CHECK_ENROL)
                .help(&t(Message::new(
                    "gui-nodes-add-file-help",
                    "A .enrol file, valid for a day by default and for one computer",
                ))),
            );
        },
    )
    .step(
        "node",
        &t(Message::new("gui-nodes-add-step-node", "Node")),
        |s| {
            s.description(&t(Message::new(
                "gui-nodes-add-node-about",
                "Check that the certificate is the one the node printed: Helios sends nothing to another.",
            )))
            .list(
                Records::command("enrolment", "", ENROL_FILE, "/file", "path")
                    .args(json!({ ENROL_KEY: format!("${{{ENROL_KEY}}}") }))
                    .titles("name", Some("detail")),
            );
        },
    )
    .args(json!({ ENROL_KEY: format!("${{{ENROL_KEY}}}") }))
    .verb(&t(Message::new("gui-nodes-add-verb", "Add")))
    // A small wizard: its node step finishes.
    .no_summary()
}

/// [`CHECK_ENROL`]: an enrolment file that cannot add a node is a
/// problem said under the field (expired, an unknown version, not one).
pub fn check_enrol(t: impl Fn(Message) -> String + Send + Sync + 'static) -> Hook {
    Hook::Validate(Box::new(move |values| {
        let path = values
            .get(ENROL_KEY)
            .and_then(Json::as_str)
            .unwrap_or("")
            .trim();
        if path.is_empty() {
            return Vec::new();
        }
        match crate::nodes::read_enrolment(std::path::Path::new(path)) {
            Ok(_) => Vec::new(),
            Err(m) => vec![Problem {
                field: ENROL_KEY.to_owned(),
                tone: Tone::Danger,
                message: t(m),
            }],
        }
    }))
}
