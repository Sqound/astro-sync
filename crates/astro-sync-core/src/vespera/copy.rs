//! The observations on a Vespera and their copy to a local folder.
//!
//! An observation is a folder `<YYYY-MM-DD>_observation_<target>` (a time
//! may follow the date) at the root of the FTP server or one folder below.
//! Only its `01-images-initial/` is taken: the export (`img-NNNN.tiff` and
//! its `img-NNNN-tiff.json`) and any FITS file. Everything else on the
//! device is left alone.
//!
//! The copy writes `<dest_root>/<observation>/<relative path>` through a
//! `.part` file renamed once whole, so that a file under its own name is
//! always complete: a stop or a lost connection leaves a `.part` that the
//! next copy resumes (REST) instead of starting over. A file already there
//! with the device's size is not fetched again, and one of another size is
//! never replaced (it is reported in [`CopyOutcome::conflicts`]).

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::VesperaError;
use super::ftp::{FtpError, FtpSource, RemoteEntry};
use crate::local_work::CancelFlag;

/// The folder of an observation that holds its images.
pub const IMAGES_FOLDER: &str = "01-images-initial";

/// The extensions taken from `01-images-initial/`.
const TAKEN_EXTENSIONS: [&str; 8] = ["tiff", "tif", "json", "fits", "fit", "jpg", "jpeg", "png"];
const IMAGE_EXTENSIONS: [&str; 5] = ["tiff", "tif", "jpg", "jpeg", "png"];
const FITS_EXTENSIONS: [&str; 2] = ["fits", "fit"];

/// How much of an observation is already in the destination folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CopyState {
    /// None of its files is there.
    New,
    /// Every file is there with the device's size.
    Copied,
    /// Some are.
    Partial,
}

/// A file of an observation on the device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteFile {
    /// Its path on the FTP server.
    pub remote_path: String,
    /// Its path inside the observation's folder, with forward slashes
    /// (`01-images-initial/img-0001.tiff`).
    pub relative_path: String,
    pub size: u64,
}

/// An observation on the device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Observation {
    /// The folder's name, also the name of its local copy.
    pub name: String,
    /// The folder's path on the FTP server.
    pub remote_dir: String,
    /// `YYYY-MM-DD`, from the folder's name.
    pub date: Option<String>,
    /// The target, from the folder's name, as the device wrote it.
    pub target: Option<String>,
    pub files: Vec<RemoteFile>,
    pub bytes: u64,
    /// An image (TIFF, JPEG or PNG) with the JSON file the device writes
    /// beside its export (`img-0001.tiff` and `img-0001-tiff.json`).
    pub has_final_image: bool,
    pub has_fits: bool,
    pub fits_count: usize,
    pub copied: CopyState,
}

/// The date and the target of an observation's folder name
/// (`2026-05-14_observation_M_27`, `2026-05-14-2210_observation_M_27`):
/// `None` when the name has no `_observation_` followed by a target.
#[must_use]
pub fn parse_observation_name(name: &str) -> Option<(Option<String>, String)> {
    const MARKER: &str = "_observation_";
    let index = name.to_ascii_lowercase().find(MARKER)?;
    let target = name[index + MARKER.len()..].trim();
    if target.is_empty() {
        return None;
    }
    let prefix = &name[..index];
    let date = prefix.get(..10).filter(|d| is_date(d)).map(str::to_string);
    Some((date, target.to_string()))
}

fn is_date(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.len() == 10
        && bytes.iter().enumerate().all(|(i, b)| match i {
            4 | 7 => *b == b'-',
            _ => b.is_ascii_digit(),
        })
}

/// Whether `name` can be written as one component under the destination:
/// not empty, not `.` or `..`, no separator, no character Windows refuses.
#[must_use]
pub fn is_safe_component(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && name.trim() == name
        && !name.chars().any(|c| {
            c.is_control() || matches!(c, '/' | '\\' | ':' | '<' | '>' | '"' | '|' | '?' | '*')
        })
}

/// Whether a relative path (forward slashes) stays inside its folder.
#[must_use]
pub fn is_safe_relative_path(path: &str) -> bool {
    !path.starts_with('/') && path.split('/').all(is_safe_component)
}

fn join_remote(dir: &str, name: &str) -> String {
    if dir.ends_with('/') {
        format!("{dir}{name}")
    } else {
        format!("{dir}/{name}")
    }
}

fn extension(name: &str) -> Option<String> {
    let (stem, extension) = name.rsplit_once('.')?;
    (!stem.is_empty()).then(|| extension.to_ascii_lowercase())
}

/// The files of `01-images-initial/` (and of its sub-folders, two levels at
/// most) the copy takes.
fn images_of(
    source: &mut dyn FtpSource,
    dir: &str,
    relative: &str,
    depth: usize,
    files: &mut Vec<RemoteFile>,
) -> Result<(), FtpError> {
    let entries = match source.list(dir) {
        Ok(entries) => entries,
        Err(FtpError::Refused { .. }) => return Ok(()),
        Err(other) => return Err(other),
    };
    for entry in entries {
        if !is_safe_component(&entry.name) {
            continue;
        }
        let remote = join_remote(dir, &entry.name);
        let inside = format!("{relative}/{}", entry.name);
        if entry.is_dir {
            if depth < 2 {
                images_of(source, &remote, &inside, depth + 1, files)?;
            }
        } else if extension(&entry.name).is_some_and(|e| TAKEN_EXTENSIONS.contains(&e.as_str())) {
            files.push(RemoteFile {
                remote_path: remote,
                relative_path: inside,
                size: entry.size,
            });
        }
    }
    Ok(())
}

/// The observation folders among `entries` of `dir`.
fn observation_folders(dir: &str, entries: &[RemoteEntry]) -> Vec<(String, String)> {
    entries
        .iter()
        .filter(|e| e.is_dir && parse_observation_name(&e.name).is_some())
        .map(|e| (e.name.clone(), join_remote(dir, &e.name)))
        .collect()
}

fn local_size(path: &Path) -> Option<u64> {
    fs::metadata(path)
        .ok()
        .filter(|m| m.is_file())
        .map(|m| m.len())
}

fn copy_state(files: &[RemoteFile], folder: &Path) -> CopyState {
    let present = files
        .iter()
        .filter(|f| local_size(&folder.join(&f.relative_path)) == Some(f.size))
        .count();
    if present == 0 {
        CopyState::New
    } else if present == files.len() {
        CopyState::Copied
    } else {
        CopyState::Partial
    }
}

/// The observations on the device, newest first, each with what of it is
/// already under `dest_root/<name>/`. A folder whose name could not be
/// written safely, and an observation without any image file, are left out.
pub fn list_observations(
    source: &mut dyn FtpSource,
    dest_root: &Path,
) -> Result<Vec<Observation>, VesperaError> {
    let root = "/";
    let entries = source.list(root)?;
    let mut folders = observation_folders(root, &entries);
    if folders.is_empty() {
        for entry in entries.iter().filter(|e| e.is_dir) {
            let dir = join_remote(root, &entry.name);
            match source.list(&dir) {
                Ok(inner) => folders.extend(observation_folders(&dir, &inner)),
                Err(FtpError::Refused { .. }) => {}
                Err(other) => return Err(other.into()),
            }
        }
    }
    let mut observations = Vec::new();
    for (name, remote_dir) in folders {
        if !is_safe_component(&name) {
            continue;
        }
        let Some((date, target)) = parse_observation_name(&name) else {
            continue;
        };
        let listing = match source.list(&remote_dir) {
            Ok(listing) => listing,
            Err(FtpError::Refused { .. }) => continue,
            Err(other) => return Err(other.into()),
        };
        let mut files = Vec::new();
        for entry in listing
            .iter()
            .filter(|e| e.is_dir && e.name.eq_ignore_ascii_case(IMAGES_FOLDER))
        {
            let dir = join_remote(&remote_dir, &entry.name);
            images_of(source, &dir, &entry.name, 1, &mut files)?;
        }
        if files.is_empty() {
            continue;
        }
        files.sort_by(|a, b| a.relative_path.cmp(&b.relative_path));
        let lower: Vec<String> = files
            .iter()
            .map(|f| f.relative_path.to_ascii_lowercase())
            .collect();
        let has_final_image = lower.iter().any(|path| {
            let Some((stem, ext)) = path.rsplit_once('.') else {
                return false;
            };
            IMAGE_EXTENSIONS.contains(&ext) && lower.contains(&format!("{stem}-{ext}.json"))
        });
        let fits_count = lower
            .iter()
            .filter(|path| extension(path).is_some_and(|e| FITS_EXTENSIONS.contains(&e.as_str())))
            .count();
        let copied = copy_state(&files, &dest_root.join(&name));
        observations.push(Observation {
            bytes: files.iter().map(|f| f.size).sum(),
            name,
            remote_dir,
            date,
            target: Some(target),
            files,
            has_final_image,
            has_fits: fits_count > 0,
            fits_count,
            copied,
        });
    }
    observations.sort_by(|a, b| b.date.cmp(&a.date).then_with(|| b.name.cmp(&a.name)));
    Ok(observations)
}

/* ---------------------------------- Copy ---------------------------------- */

/// How a lost connection is retried: `attempts` reconnections in a row
/// without a byte gained, `pause` between two. The sleeper is injectable so
/// that the tests do not wait.
#[derive(Clone)]
pub struct RetryPolicy {
    pub attempts: u32,
    pub pause: Duration,
    sleeper: Arc<dyn Fn(Duration) + Send + Sync>,
}

impl std::fmt::Debug for RetryPolicy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RetryPolicy")
            .field("attempts", &self.attempts)
            .field("pause", &self.pause)
            .finish_non_exhaustive()
    }
}

impl Default for RetryPolicy {
    /// Six reconnections five seconds apart: a Vespera whose Wi-Fi dropped
    /// for half a minute is found again.
    fn default() -> Self {
        Self::new(6, Duration::from_secs(5))
    }
}

impl RetryPolicy {
    #[must_use]
    pub fn new(attempts: u32, pause: Duration) -> Self {
        Self {
            attempts,
            pause,
            sleeper: Arc::new(std::thread::sleep),
        }
    }

    /// The same policy, its pauses made by `sleeper` instead of a sleep.
    #[must_use]
    pub fn with_sleeper(mut self, sleeper: impl Fn(Duration) + Send + Sync + 'static) -> Self {
        self.sleeper = Arc::new(sleeper);
        self
    }

    fn pause(&self) {
        (self.sleeper)(self.pause);
    }
}

/// Where a copy is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CopyProgress {
    /// The observation being copied.
    pub observation: String,
    /// The file being copied (its relative path).
    pub file: String,
    pub files_done: usize,
    pub files_total: usize,
    pub bytes_done: u64,
    pub bytes_total: u64,
    /// The connection was just lost; a reconnection follows.
    pub lost: bool,
    /// The observations copied whole so far.
    pub finished_observations: Vec<String>,
}

/// What a copy did.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CopyOutcome {
    /// `dest_root/<name>` of each observation copied.
    pub folders: Vec<PathBuf>,
    /// The files now complete under the destination (fetched or already
    /// there).
    pub files: usize,
    pub bytes: u64,
    /// The files whose copy resumed from a `.part` or after a lost
    /// connection.
    pub resumed: usize,
    /// The files left alone because a file of another size already holds
    /// their name.
    pub conflicts: Vec<PathBuf>,
}

/// A writer that stops as soon as the copy is cancelled.
struct CancellableWriter<'a> {
    file: fs::File,
    cancel: &'a CancelFlag,
}

impl Write for CancellableWriter<'_> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if self.cancel.is_cancelled() {
            return Err(std::io::Error::other("cancelled"));
        }
        self.file.write(buf)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.file.flush()
    }
}

/// The counters a copy reports.
struct Tally<'a> {
    files_done: usize,
    files_total: usize,
    bytes_done: u64,
    bytes_total: u64,
    finished: Vec<String>,
    progress: &'a mut dyn FnMut(&CopyProgress),
    /// Bytes since the last event: one event per MiB at most during a file.
    unreported: u64,
}

impl Tally<'_> {
    fn emit(&mut self, observation: &str, file: &str, lost: bool) {
        self.unreported = 0;
        (self.progress)(&CopyProgress {
            observation: observation.to_string(),
            file: file.to_string(),
            files_done: self.files_done,
            files_total: self.files_total,
            bytes_done: self.bytes_done,
            bytes_total: self.bytes_total,
            lost,
            finished_observations: self.finished.clone(),
        });
    }
}

fn part_path(target: &Path) -> PathBuf {
    let mut name = target.file_name().unwrap_or_default().to_os_string();
    name.push(".part");
    target.with_file_name(name)
}

/// Copies `observations` under `dest_root`, connecting with `connect` (again
/// after each lost connection, within `policy`). `progress` receives each
/// step; `cancel` stops the copy within one piece of a file, the `.part`
/// files left for a later resume.
pub fn copy_observations(
    connect: &mut dyn FnMut() -> Result<Box<dyn FtpSource>, FtpError>,
    observations: &[Observation],
    dest_root: &Path,
    cancel: &CancelFlag,
    policy: &RetryPolicy,
    progress: &mut dyn FnMut(&CopyProgress),
) -> Result<CopyOutcome, VesperaError> {
    for observation in observations {
        if !is_safe_component(&observation.name) {
            return Err(VesperaError::UnsafeName(observation.name.clone()));
        }
        if let Some(file) = observation
            .files
            .iter()
            .find(|f| !is_safe_relative_path(&f.relative_path))
        {
            return Err(VesperaError::UnsafeName(format!(
                "{}/{}",
                observation.name, file.relative_path
            )));
        }
    }
    let mut tally = Tally {
        files_done: 0,
        files_total: observations.iter().map(|o| o.files.len()).sum(),
        bytes_done: 0,
        bytes_total: observations
            .iter()
            .flat_map(|o| &o.files)
            .map(|f| f.size)
            .sum(),
        finished: Vec::new(),
        progress,
        unreported: 0,
    };
    let mut outcome = CopyOutcome::default();
    let mut source: Option<Box<dyn FtpSource>> = None;
    // Losses in a row without a byte gained.
    let mut losses = 0_u32;

    for observation in observations {
        let folder = dest_root.join(&observation.name);
        fs::create_dir_all(&folder)?;
        for file in &observation.files {
            if cancel.is_cancelled() {
                return Err(VesperaError::Cancelled);
            }
            let target = folder.join(&file.relative_path);
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)?;
            }
            match local_size(&target) {
                Some(size) if size == file.size => {
                    tally.files_done += 1;
                    tally.bytes_done += file.size;
                    outcome.files += 1;
                    outcome.bytes += file.size;
                    tally.emit(&observation.name, &file.relative_path, false);
                    continue;
                }
                Some(_) => {
                    outcome.conflicts.push(target);
                    tally.bytes_total = tally.bytes_total.saturating_sub(file.size);
                    tally.files_total = tally.files_total.saturating_sub(1);
                    continue;
                }
                None => {}
            }
            let part = part_path(&target);
            let mut offset = local_size(&part).unwrap_or(0);
            if offset > file.size {
                fs::remove_file(&part)?;
                offset = 0;
            }
            if offset > 0 && offset == file.size {
                // Whole already, stopped before its rename: a REST at the
                // end of a file is refused by some servers.
                fs::rename(&part, &target)?;
                tally.files_done += 1;
                tally.bytes_done += offset;
                outcome.files += 1;
                outcome.bytes += offset;
                outcome.resumed += 1;
                tally.emit(&observation.name, &file.relative_path, false);
                continue;
            }
            let mut resumed = offset > 0;
            tally.bytes_done += offset;
            loop {
                if cancel.is_cancelled() {
                    return Err(VesperaError::Cancelled);
                }
                let before = offset;
                let counted_before = tally.bytes_done;
                let result: Result<u64, FtpError> = 'attempt: {
                    if source.is_none() {
                        match connect() {
                            Ok(connected) => source = Some(connected),
                            Err(error) => break 'attempt Err(error),
                        }
                    }
                    let handle = fs::OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open(&part)?;
                    let mut writer = CancellableWriter {
                        file: handle,
                        cancel,
                    };
                    let name = &observation.name;
                    let relative = &file.relative_path;
                    let tally = &mut tally;
                    let mut on_piece = |n: u64| {
                        tally.bytes_done += n;
                        tally.unreported += n;
                        if tally.unreported >= 1 << 20 {
                            tally.emit(name, relative, false);
                        }
                    };
                    let connected = source.as_mut().expect("connected above");
                    connected.retrieve(&file.remote_path, offset, &mut writer, &mut on_piece)
                };
                // What the `.part` holds is the truth, whatever was counted.
                let written = local_size(&part).unwrap_or(0);
                tally.bytes_done = (counted_before + written).saturating_sub(offset);
                offset = written;
                match result {
                    Ok(_) if offset >= file.size => {
                        fs::rename(&part, &target)?;
                        tally.files_done += 1;
                        outcome.files += 1;
                        outcome.bytes += offset;
                        if resumed {
                            outcome.resumed += 1;
                        }
                        tally.emit(&observation.name, &file.relative_path, false);
                        break;
                    }
                    Ok(_) => {
                        // A transfer that ended short: as a lost connection.
                        source = None;
                    }
                    Err(_) if cancel.is_cancelled() => return Err(VesperaError::Cancelled),
                    Err(error) if error.is_connection_loss() => source = None,
                    Err(error) => return Err(error.into()),
                }
                if offset > before {
                    losses = 0;
                }
                losses += 1;
                resumed = true;
                if losses > policy.attempts {
                    return Err(VesperaError::Lost(format!(
                        "{} after {} attempts",
                        file.remote_path, policy.attempts
                    )));
                }
                tally.emit(&observation.name, &file.relative_path, true);
                policy.pause();
            }
        }
        tally.finished.push(observation.name.clone());
        outcome.folders.push(folder);
        tally.emit(&observation.name, "", false);
    }
    Ok(outcome)
}
