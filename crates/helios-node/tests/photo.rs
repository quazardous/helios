//! `helios photo get` on a vault at rest, the node started for it: a
//! photo's original and its thumbnail read through a stream ticket, to a
//! file and to standard output; an unknown photo said unavailable.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use helios_core::ContentHash;
use helios_vault::ImageId;

struct Place(PathBuf);

impl Place {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("helios-photo-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn s(&self, name: &str) -> String {
        self.0.join(name).to_str().unwrap().to_string()
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn picture(path: &Path) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    image::RgbImage::from_fn(64, 48, |x, y| {
        image::Rgb([(x * 3) as u8, (y * 5) as u8, 90])
    })
    .save(path)
    .unwrap();
}

fn helios(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_helios"))
        .args(args)
        // The node the command starts on the vault exits soon after.
        .env("HELIOS_IDLE_EXIT", "2")
        .env("HELIOS_LANG", "en")
        .env_remove("HELIOS_NODE")
        .output()
        .unwrap()
}

#[test]
fn photo_get_reads_a_rendition_through_a_stream_ticket() {
    let p = Place::new("get");
    let file = p.0.join("roll/a.png");
    picture(&file);
    let bytes = std::fs::read(&file).unwrap();
    let id = ImageId(ContentHash::of(&bytes)).hex();
    let vault = p.s("vault.db");
    let out = helios(&["import", "--vault", &vault, p.s("roll").as_str()]);
    assert!(out.status.success(), "{out:?}");

    // The original, to a file.
    let to = p.s("original.png");
    let out = helios(&["photo", "get", &id, "--out", &to, "--vault", &vault]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(std::fs::read(&to).unwrap(), bytes);

    // Its thumbnail, rendered at the source, to standard output.
    let out = helios(&[
        "photo",
        "get",
        &id,
        "--rendition",
        "thumb.256",
        "--vault",
        &vault,
    ]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(&out.stdout[..2], &[0xFF, 0xD8], "a JPEG");

    // A photo the library does not hold: unavailable, and why.
    let unknown = ImageId(ContentHash::of(b"never imported")).hex();
    let out = helios(&["photo", "get", &unknown, "--vault", &vault]);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("No copy of this photo is known"), "{err}");

    // A usage error.
    let out = helios(&["photo", "get", "not-an-id"]);
    assert_eq!(out.status.code(), Some(2), "{out:?}");
}
