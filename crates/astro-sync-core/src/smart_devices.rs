//! The smart telescopes plugged in over USB, found before the detection:
//! « Seestar détecté sur le volume Seestar ».
//!
//! **Nothing is written, and almost nothing is read.** A volume is only
//! probed for the one folder its device writes:
//!
//! - a Seestar (ZWO) shows a volume holding `MyWorks/`, and beside it the
//!   darks it took (`darklibrary/`), offered as « Les darks »;
//! - a DWARF (DWARFLAB) shows a volume holding `Astronomy/`, with its
//!   `DWARF_RAW_*` folders. Only `Astronomy/` is listed: the DWARF keeps the
//!   person's own photos beside it (`Normal_Photos/`, `Burst/`, `Videos/`),
//!   which are never opened.
//!
//! The Vespera (Vaonis) shows no volume: it is read over its Wi-Fi
//! ([`crate::vespera`]).
//!
//! Where the volumes are: `/Volumes` on macOS, the drive letters on Windows
//! (`D:` to `Z:`, the system drive aside), `/media/$USER` and
//! `/run/media/$USER` on Linux.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// The folder a Seestar writes its observations in.
pub const SEESTAR_FOLDER: &str = "MyWorks";
/// The folder a Seestar keeps its darks in, at the root of its volume.
pub const SEESTAR_DARKS: &str = "darklibrary";
/// The folder a DWARF writes its astronomy sessions in.
pub const DWARF_FOLDER: &str = "Astronomy";
/// The start of a DWARF session folder's name, case ignored.
pub const DWARF_SESSION_PREFIX: &str = "dwarf_raw";

/// A device that writes to a volume.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SmartDeviceKind {
    Seestar,
    Dwarf,
}

/// A device found on a volume.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FoundDevice {
    pub kind: SmartDeviceKind,
    /// « Seestar », « DWARF »: what the window names it.
    pub name: String,
    /// The volume's name (« Seestar », `E:`).
    pub volume: String,
    /// The volume's root.
    pub volume_path: PathBuf,
    /// The folder the detection reads: `MyWorks/` or `Astronomy/`.
    pub folder: PathBuf,
    /// The folder's name, as the window says it (« dossier MyWorks »).
    pub folder_name: String,
    /// The device's own darks outside `folder` (the Seestar's
    /// `darklibrary/`), pre-filled as « Les darks ». The DWARF keeps its
    /// calibration in `Astronomy/CALI_FRAME/`, read with the folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub darks: Option<PathBuf>,
}

/// The roots where this system mounts the removable volumes.
#[must_use]
pub fn volume_roots() -> Vec<PathBuf> {
    if cfg!(target_os = "macos") {
        children(Path::new("/Volumes"))
    } else if cfg!(windows) {
        let system = std::env::var("SystemDrive")
            .unwrap_or_else(|_| "C:".to_string())
            .to_uppercase();
        (b'D'..=b'Z')
            .map(|letter| format!("{}:", letter as char))
            .filter(|drive| *drive != system)
            .map(|drive| PathBuf::from(format!("{drive}\\")))
            .filter(|root| root.is_dir())
            .collect()
    } else {
        let user = std::env::var("USER").unwrap_or_default();
        let mut roots = Vec::new();
        if !user.is_empty() {
            roots.extend(children(&Path::new("/media").join(&user)));
            roots.extend(children(&Path::new("/run/media").join(&user)));
        }
        roots
    }
}

/// The folders directly in `parent` (symbolic links aside: on macOS the
/// system volume is a link to `/`).
fn children(parent: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(parent) else {
        return Vec::new();
    };
    let mut out: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|t| t.is_dir()))
        .map(|entry| entry.path())
        .collect();
    out.sort();
    out
}

/// The devices on these volumes, in the volumes' order. A volume holding
/// both folders gives both devices.
#[must_use]
pub fn find_devices(roots: &[PathBuf]) -> Vec<FoundDevice> {
    let mut found = Vec::new();
    for root in roots {
        let volume = volume_name(root);
        let seestar = root.join(SEESTAR_FOLDER);
        if seestar.is_dir() {
            found.push(FoundDevice {
                kind: SmartDeviceKind::Seestar,
                name: "Seestar".to_string(),
                volume: volume.clone(),
                volume_path: root.clone(),
                folder: seestar,
                folder_name: SEESTAR_FOLDER.to_string(),
                darks: Some(root.join(SEESTAR_DARKS)).filter(|darks| darks.is_dir()),
            });
        }
        let dwarf = root.join(DWARF_FOLDER);
        if holds_dwarf_sessions(&dwarf) {
            found.push(FoundDevice {
                kind: SmartDeviceKind::Dwarf,
                name: "DWARF".to_string(),
                volume,
                volume_path: root.clone(),
                folder: dwarf,
                folder_name: DWARF_FOLDER.to_string(),
                darks: None,
            });
        }
    }
    found
}

/// The devices plugged in now.
#[must_use]
pub fn find_plugged_devices() -> Vec<FoundDevice> {
    find_devices(&volume_roots())
}

/// `Astronomy/` holds a `DWARF_RAW_*` folder: only this folder is listed.
fn holds_dwarf_sessions(astronomy: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(astronomy) else {
        return false;
    };
    entries.filter_map(Result::ok).any(|entry| {
        entry.file_type().is_ok_and(|t| t.is_dir())
            && entry
                .file_name()
                .to_string_lossy()
                .to_lowercase()
                .starts_with(DWARF_SESSION_PREFIX)
    })
}

/// « Seestar » for a volume mounted at `.../Seestar`, `E:` for `E:\`.
fn volume_name(root: &Path) -> String {
    let name = root
        .file_name()
        .map_or_else(|| root.to_string_lossy(), |name| name.to_string_lossy());
    name.trim_end_matches(['\\', '/']).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::TempDir;
    use std::fs;

    #[test]
    fn a_volume_holding_my_works_is_a_seestar() {
        let dir = TempDir::new("devices-seestar");
        let volume = dir.path().join("Seestar");
        fs::create_dir_all(volume.join("MyWorks/IC 443")).unwrap();
        let found = find_devices(std::slice::from_ref(&volume));
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].kind, SmartDeviceKind::Seestar);
        assert_eq!(found[0].volume, "Seestar");
        assert_eq!(found[0].folder, volume.join("MyWorks"));
        assert_eq!(found[0].folder_name, "MyWorks");
        assert_eq!(found[0].darks, None, "no darklibrary, no darks");
    }

    #[test]
    fn the_seestar_darklibrary_is_offered_as_the_darks() {
        let dir = TempDir::new("devices-seestar-darks");
        let volume = dir.path().join("Seestar");
        fs::create_dir_all(volume.join("MyWorks/IC 443")).unwrap();
        fs::create_dir_all(volume.join("darklibrary/10s")).unwrap();
        let found = find_devices(std::slice::from_ref(&volume));
        assert_eq!(found[0].darks, Some(volume.join("darklibrary")));
        let json = serde_json::to_value(&found[0]).unwrap();
        assert!(json["darks"].is_string());
    }

    #[test]
    fn a_dwarf_needs_its_raw_sessions_in_astronomy() {
        let dir = TempDir::new("devices-dwarf");
        let dwarf = dir.path().join("DWARF");
        fs::create_dir_all(dwarf.join("Astronomy/DWARF_RAW_TELE_M33_EXP_15")).unwrap();
        fs::create_dir_all(dwarf.join("Normal_Photos")).unwrap();
        // An `Astronomy/` without a DWARF session is not a DWARF.
        let other = dir.path().join("USB");
        fs::create_dir_all(other.join("Astronomy/notes")).unwrap();
        let found = find_devices(&[dwarf.clone(), other]);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].kind, SmartDeviceKind::Dwarf);
        assert_eq!(found[0].folder, dwarf.join("Astronomy"));
    }

    #[test]
    fn several_devices_are_listed_and_a_plain_volume_gives_none() {
        let dir = TempDir::new("devices-several");
        let seestar = dir.path().join("A-Seestar");
        let dwarf = dir.path().join("B-Dwarf");
        let plain = dir.path().join("C-Backup");
        fs::create_dir_all(seestar.join("MyWorks")).unwrap();
        fs::create_dir_all(dwarf.join("Astronomy/dwarf_raw_wide_M42")).unwrap();
        fs::create_dir_all(plain.join("Photos")).unwrap();
        let found = find_devices(&[seestar, dwarf, plain]);
        let kinds: Vec<_> = found.iter().map(|d| d.kind).collect();
        assert_eq!(
            kinds,
            vec![SmartDeviceKind::Seestar, SmartDeviceKind::Dwarf]
        );
        assert!(find_devices(&[]).is_empty());
    }

    #[test]
    fn nothing_is_written_and_the_personal_photos_are_not_opened() {
        let dir = TempDir::new("devices-read-only");
        let dwarf = dir.path().join("DWARF");
        fs::create_dir_all(dwarf.join("Astronomy/DWARF_RAW_TELE_M33")).unwrap();
        let photos = dwarf.join("Normal_Photos");
        fs::create_dir_all(&photos).unwrap();
        fs::write(photos.join("holiday.jpg"), b"jpg").unwrap();
        // A folder that cannot be listed would fail the probe if it were
        // opened: on Unix, take its rights away.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&photos, fs::Permissions::from_mode(0o000)).unwrap();
        }
        let before = every_entry(dir.path());
        let found = find_devices(std::slice::from_ref(&dwarf));
        let after = every_entry(dir.path());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&photos, fs::Permissions::from_mode(0o755)).unwrap();
        }
        assert_eq!(found.len(), 1);
        assert_eq!(before, after);
    }

    fn every_entry(root: &Path) -> Vec<String> {
        let mut out: Vec<String> = walkdir::WalkDir::new(root)
            .into_iter()
            .filter_map(Result::ok)
            .map(|e| e.path().display().to_string())
            .collect();
        out.sort();
        out
    }

    #[test]
    fn a_volume_is_named_by_its_folder() {
        assert_eq!(volume_name(Path::new("/media/user/SEESTAR")), "SEESTAR");
        assert_eq!(volume_name(Path::new("E:\\")), "E:");
    }
}
