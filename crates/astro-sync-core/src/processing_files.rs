//! "Processing files": what Astro
//! Sync's pipelines and scripts produce in the working folder, measured and,
//! when the person asks, cleaned -- and nothing else.
//!
//! **The rule.** What the person copied, moved or linked into the working
//! folder (a target's `input/` -- `input/lights/`, `input/processed/`,
//! `input/device/` --, `calibration/`, `logs/`, the `lights/`, `final/` and
//! `device/` of a target of the earlier form, anything no pipeline wrote) is
//! **never** deleted, and is never read as a thing to clean: it is measured
//! only, as "Your files" ([`ProcessingScan::user_bytes`]). Nothing is ever
//! deleted under a folder named `input/`, whatever it holds.
//! A symbolic link is never followed (it weighs nothing here, its target is
//! the person's frame) and is never deleted as a result.
//!
//! **What is produced, hence cleanable** -- four categories, found by the
//! identity files Astro Sync wrote ([`crate::working_folder::NIGHT_IDENTITY_FILE`],
//! [`crate::working_folder::TARGET_IDENTITY_FILE`],
//! [`crate::plan_image::PLAN_IDENTITY_FILE`]), never by a name:
//!
//! - **masters** ([`CategoryKind::Masters`]): `<night>/<target>/output/stacked/<family>_integration.fit`,
//!   the linear master `integration_master.py` keeps; the next stacking makes
//!   it again;
//! - **night results** ([`CategoryKind::NightResults`]): the other files the
//!   stacking writes in `<night>/<target>/output/stacked/` (renders, their pictures,
//!   `<name>_stacking.json`);
//! - **plan renders** ([`CategoryKind::PlanRenders`]): the files
//!   `plan_stack.py` writes in `<plan>/output/stacked/`;
//! - **temporaries** ([`CategoryKind::Temp`]): `<night>/.astro-sync-work/`,
//!   `<plan>/.astro-sync-work/` and the scratch an older build left in
//!   Astro Sync's data (`stacking-work/`).
//!
//! Both forms are read: a target (or plan) of the earlier form keeps its
//! results in `<target>/output/stacked/` (`<plan>/output/stacked/`), measured and cleaned
//! the same way ([`crate::working_folder::TargetLayout`]); `output/` itself
//! must be a real folder, never a link, as `stacked/` must.
//!
//! **What counts as written by Astro Sync** in a `stacked/` folder is what a
//! record of its own names (`<name>_stacking.json`, `<name>_plan.json`,
//! `<name>_field.json`), with the size and the digest it wrote down: neither
//! the folder, nor the name, nor the extension is enough. An image the person
//! saved there -- beside a render, or over it -- is theirs, measured with
//! their files and kept, and so is any file nothing recognises. The scan reads
//! sizes and dates; the clean reads the digest again, file by file, just
//! before it deletes. A record goes last, once nothing it names is left.
//!
//! A result is **sent** when the space this computer is linked to says it
//! holds every TIFF of its `stacked/` folder ([`held_online`]), asked about
//! the ones a `completed` row of the upload queue names ([`sent_files`]): the
//! content, never the path -- an image made again under the name of a sent
//! one is not sent. Anything else -- another space, one deleted since, a
//! capture of a session in the trash, no answer, no row, a failed or held one, no TIFF at all -- counts as **not
//! sent** (prudence: a copy nowhere else); so does a folder whose record names
//! a TIFF that is no longer there, or no longer as it was written.
//!
//! A master is **remade from the poses** only while they are there: the scan
//! says whether the ones of every folder with a master can be read now
//! ([`ProcessingScan::masters_rebuildable`]), as many as its records count, a
//! link or a disk that no longer answers counting as absent.
//!
//! The clean is given what the scan read of each folder
//! ([`ProcessingScan::measured`]): a folder that has changed since -- sent
//! then, no longer now, or the reverse, other images, poses gone -- is kept
//! whole, and said.
//!
//! The Python environment (`stacking-env/`, in Astro Sync's data) is measured
//! apart and is never cleaned: it is reinstalled, not emptied
//! ([`remove_python_environment`]).
//!
//! **What this module deletes**, besides what the other modules already
//! remove: only regular files of those four places, each checked before it
//! goes (not a link; its parent resolves inside the working folder, and no
//! folder between the working folder and it is named `input`). Inside a
//! scratch folder the links Astro Sync made to the lights are unlinked with
//! the scratch -- the link only, never its target.

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;
use thiserror::Error;

use crate::folder_files::{GUIDE_FILE_STEM, README_FILE_NAME};
use crate::gui_bridge::{GuiBridgeError, HttpPortalGuiTransport};
use crate::image_adjust::file_sha256;
use crate::plan_image::PLAN_IDENTITY_FILE;
use crate::precheck::{PrecheckTransport, UploadCheck};
use crate::python_env;
use crate::service_wait::RequestFactory;
use crate::stacking::{FIELD_SUFFIX, INTEGRATION_SUFFIX, is_fits};
use crate::upload_queue::UploadQueue;
use crate::uploader::UploadMetadata;
use crate::working_folder::{
    ASSISTANT_FILE_NAME, INPUT_DIR, NIGHT_IDENTITY_FILE, OUTPUT_DIR, PROGRESSION_DIR, STACKED_DIR,
    TARGET_IDENTITY_FILE, TargetPart, WORK_DIR, target_part_dir,
};

/// Where an older build kept the stacking's scratch, in Astro Sync's data.
pub const LEGACY_SCRATCH_DIR: &str = "stacking-work";

/// The ends of the names of the records the stacking and the plan image write
/// beside their images.
const RECORD_SUFFIXES: [&str; 2] = [STACKING_RECORD_SUFFIX, "_plan.json"];

/// The record of a stacking.
const STACKING_RECORD_SUFFIX: &str = "_stacking.json";

/// The record of the master of the whole field ([`FIELD_SUFFIX`]).
const FIELD_RECORD_SUFFIX: &str = "_field.json";

/// The categories of the section, in their display order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CategoryKind {
    Masters,
    NightResults,
    PlanRenders,
    Temp,
}

/// What the person can ask to clean (the boxes of the confirmation).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CleanKind {
    Masters,
    SentResults,
    UnsentResults,
    Temp,
}

/// One category of the scan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CategoryScan {
    pub kind: CategoryKind,
    pub bytes: u64,
    /// Nights (plans for the plan renders) that hold something of it.
    pub count: u64,
    /// For the results only: what is already in the space, and what is not.
    pub sent_bytes: u64,
    pub unsent_bytes: u64,
    pub sent_count: u64,
    pub unsent_count: u64,
}

/// What `processing_files_scan` answers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcessingScan {
    /// The working folder is there. Otherwise every size is zero and
    /// meaningless (an external disk unplugged), the interface says « — ».
    pub reachable: bool,
    pub root: PathBuf,
    pub computed_at: String,
    /// The weight of the whole working folder, the person's files included.
    pub folder_bytes: u64,
    /// What the person put there (copied or moved files; links weigh
    /// nothing): never touched.
    pub user_bytes: u64,
    /// `stacking-env/`, in Astro Sync's data.
    pub python_env_bytes: u64,
    /// The space answered for the results sent from this computer. Otherwise
    /// none counts as sent, and the interface ticks nothing by itself.
    pub confirmed: bool,
    /// The poses of every master are there and can be read: the next stacking
    /// makes them again. Otherwise the interface does not tick them by itself.
    pub masters_rebuildable: bool,
    pub categories: Vec<CategoryScan>,
    /// What was read of each folder: handed back as it is to [`clean`].
    pub measured: Vec<MeasuredFolder>,
}

/// One `stacked/` folder as the scan read it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MeasuredFolder {
    pub folder: String,
    /// Its images were counted as sent.
    pub sent: bool,
    /// The digests of its TIFF.
    pub images: Vec<String>,
    /// The poses its masters are made from could be read.
    pub poses_readable: bool,
}

/// A file that could not be deleted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanFailure {
    pub path: PathBuf,
    /// `not_a_plain_file`, `outside_working_folder`, `inside_input`,
    /// `changed_since` (its folder is not as it was measured) or `io_error`.
    pub code: &'static str,
}

/// What `processing_files_clean` answers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanOutcome {
    pub freed_bytes: u64,
    pub failed: Vec<CleanFailure>,
    /// The result files that are gone, for the callers that keep references
    /// to them (the upload queue).
    #[serde(skip)]
    pub removed: Vec<PathBuf>,
}

#[derive(Debug, Error)]
pub enum CleanError {
    #[error("the working folder is not reachable: {0}")]
    Unreachable(PathBuf),
}

/* ------------------------------- Inventory ------------------------------- */

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Owner {
    Night,
    Plan,
}

#[derive(Clone)]
struct Item {
    path: PathBuf,
    bytes: u64,
    /// The digest its record wrote down: read again on the file before it is
    /// deleted. `None`: a record itself, or half a master.
    sha256: Option<String>,
    /// For a record: the files it names. It is deleted after them, and stays
    /// while one of them is there.
    names: Vec<PathBuf>,
}

impl Item {
    fn file(path: PathBuf, bytes: u64, sha256: Option<String>) -> Self {
        Item {
            path,
            bytes,
            sha256,
            names: Vec::new(),
        }
    }
}

/// One `stacked/` folder of a night's target or of a plan.
struct StackedSet {
    owner: Owner,
    /// The night's (or the plan's) folder.
    home: PathBuf,
    /// The `stacked/` folder itself.
    folder: PathBuf,
    /// The poses of a night's target.
    lights: Option<PathBuf>,
    /// How many of them its masters were made from; `None`: not known.
    poses: Option<u64>,
    masters: Vec<Item>,
    results: Vec<Item>,
    sent: bool,
    /// The records that stay: a file they name is the person's now.
    held_bytes: u64,
}

impl StackedSet {
    fn images(&self) -> Vec<String> {
        let mut images: Vec<String> = self
            .results
            .iter()
            .filter(|item| is_result_image(&item.path))
            .filter_map(|item| item.sha256.clone())
            .collect();
        images.sort();
        images
    }

    /// Whether the next stacking can make its masters again.
    fn poses_readable(&self) -> bool {
        match (self.poses, &self.lights) {
            (Some(0), _) => true,
            (Some(poses), Some(lights)) => readable_poses(lights).is_some_and(|n| n >= poses),
            _ => false,
        }
    }

    fn folder_key(&self) -> String {
        self.folder.to_string_lossy().into_owned()
    }

    fn measured(&self) -> MeasuredFolder {
        MeasuredFolder {
            folder: self.folder_key(),
            sent: self.sent,
            images: self.images(),
            poses_readable: self.poses_readable(),
        }
    }
}

/// The poses of `lights` that open now, the links of the person followed.
/// `None`: the folder, or something in it (a link to a disk that is not
/// there, a file without the right to read it), does not answer.
fn readable_poses(lights: &Path) -> Option<u64> {
    let mut count = 0;
    for entry in walkdir::WalkDir::new(lights).follow_links(true) {
        let entry = entry.ok()?;
        if !entry.file_type().is_file() || !is_fits(entry.path()) {
            continue;
        }
        let file = fs::File::open(entry.path()).ok()?;
        if file.metadata().ok()?.len() == 0 {
            return None;
        }
        count += 1;
    }
    Some(count)
}

struct Inventory {
    sets: Vec<StackedSet>,
    /// Scratch folders: (path, inside the working folder).
    scratch: Vec<(PathBuf, bool)>,
    /// What Astro Sync wrote that is neither cleanable nor the person's:
    /// the identity files and the progression images.
    other_produced_bytes: u64,
}

fn real_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir())
}

/// The folders named `name` (`stacked`, `progression`) Astro Sync writes in
/// under `home` (a target or a plan folder): `home/output/<name>/`, then the
/// earlier form's `home/<name>/`. Each one, and `output/` above it, is a real
/// folder (a link is the person's: never read, never cleaned).
fn produced_dirs(home: &Path, name: &str) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let output = home.join(OUTPUT_DIR);
    if real_dir(&output) && real_dir(&output.join(name)) {
        dirs.push(output.join(name));
    }
    if real_dir(&home.join(name)) {
        dirs.push(home.join(name));
    }
    dirs
}

fn plain_file_len(path: &Path) -> Option<u64> {
    fs::symlink_metadata(path)
        .ok()
        .filter(|meta| meta.is_file())
        .map(|meta| meta.len())
}

/// The weight of the regular files under `path`; links are not followed and
/// weigh nothing.
fn tree_bytes(path: &Path) -> u64 {
    let mut total = 0;
    let mut pending = vec![path.to_path_buf()];
    while let Some(folder) = pending.pop() {
        let Ok(entries) = fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.filter_map(Result::ok) {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                pending.push(entry.path());
            } else if kind.is_file() {
                total += entry.metadata().map_or(0, |meta| meta.len());
            }
        }
    }
    total
}

fn is_result_image(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "tif" | "tiff"))
}

/// The digests of the finished rows of the queue, seen from the space this
/// computer is linked to: what another space received is nowhere in this one.
/// What the row says is asked again to the space ([`held_online`]).
#[must_use]
pub fn sent_files(queue: &UploadQueue) -> HashSet<String> {
    queue
        .completed()
        .unwrap_or_default()
        .into_iter()
        .map(|entry| entry.sha256.to_ascii_lowercase())
        .collect()
}

/// What [`held_online`] asks the space: whether it holds the bytes of an
/// image, then whether the capture that holds them can still be opened.
pub trait HeldTransport: PrecheckTransport {
    /// `GET /v1/captures/{id}`. `false`: the space answers that there is no
    /// such capture, which is what it says of the capture of a session in the
    /// trash, although `POST /v1/uploads/check` still says its bytes present.
    fn capture_shown(
        &self,
        base_url: &str,
        token: &str,
        capture_id: &str,
    ) -> Result<bool, GuiBridgeError>;
}

/// `{ capture }`: nothing of it is read.
#[derive(Deserialize)]
struct ShownCapture {
    #[serde(rename = "capture")]
    _capture: serde::de::IgnoredAny,
}

impl HeldTransport for HttpPortalGuiTransport {
    fn capture_shown(
        &self,
        base_url: &str,
        token: &str,
        capture_id: &str,
    ) -> Result<bool, GuiBridgeError> {
        let url = format!(
            "{}/api/v1/captures/{capture_id}",
            base_url.trim_end_matches('/')
        );
        let token = token.to_owned();
        let build: RequestFactory =
            std::sync::Arc::new(move |client| client.get(url.clone()).bearer_auth(&token));
        match self.read_json::<ShownCapture>(&build) {
            Ok(_) => Ok(true),
            Err(GuiBridgeError::Refused { code, .. }) if code == "capture_not_found" => Ok(false),
            Err(error) => Err(error),
        }
    }
}

/// Of the results of the working folder that `sent` names, the ones the space
/// holds **now** in a capture it still shows: one question per image (`POST
/// /v1/uploads/check`, which writes nothing), with its digest and its size and
/// no name, then one per capture ([`HeldTransport::capture_shown`]). The first
/// question without an answer is the answer of all. `space` (how to ask it,
/// its address, the token of this computer) is read only when there is one.
pub fn held_online<T: HeldTransport, E: From<GuiBridgeError>>(
    root: &Path,
    data_dir: &Path,
    sent: &HashSet<String>,
    space: impl FnOnce() -> Result<(T, String, String), E>,
) -> Result<HashSet<String>, E> {
    let mut asked = Vec::new();
    for item in inventory(root, data_dir, sent)
        .sets
        .iter()
        .flat_map(|set| &set.results)
        .filter(|item| is_result_image(&item.path))
    {
        if let Some(sha256) = item.sha256.as_ref().filter(|sha256| sent.contains(*sha256))
            && !asked.contains(&(sha256.clone(), item.bytes))
        {
            asked.push((sha256.clone(), item.bytes));
        }
    }
    let mut held = HashSet::new();
    if asked.is_empty() {
        return Ok(held);
    }
    let (transport, portal, token) = space()?;
    let mut shown: HashMap<String, bool> = HashMap::new();
    for (sha256, bytes) in asked {
        let question = question_about(&sha256, bytes);
        let UploadCheck::Present { capture_id, .. } =
            transport.check_upload(&portal, &token, &question)?
        else {
            continue;
        };
        let open = match shown.get(&capture_id) {
            Some(open) => *open,
            None => {
                let open = transport.capture_shown(&portal, &token, &capture_id)?;
                shown.insert(capture_id, open);
                open
            }
        };
        if open {
            held.insert(sha256);
        }
    }
    Ok(held)
}

/// The question of [`held_online`]: these bytes, and nothing of where they are.
fn question_about(sha256: &str, bytes: u64) -> UploadMetadata {
    UploadMetadata {
        session_id: None,
        plan_id: None,
        target_ids: Vec::new(),
        original_name: "image.tif".to_owned(),
        sha256: sha256.to_owned(),
        byte_size: bytes,
        content_type: None,
        capture_id: None,
        placement: None,
        replaces_sha256: None,
        source: None,
        role: None,
        progression_frames: None,
        project_id: None,
        combined_night_ids: None,
        totals_by_filter: None,
        plan_render: None,
        metadata_source: None,
        proposals: Default::default(),
    }
}

/// One file a record names (`outputs`, `integration`, `field`,
/// `previewFile`).
#[derive(Deserialize)]
struct Written {
    file: String,
    #[serde(default)]
    bytes: Option<u64>,
    #[serde(default)]
    sha256: Option<String>,
}

/// What is read of a record of the stacking or of the plan image.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RunRecord {
    outputs: Vec<Written>,
    #[serde(default)]
    integration: Option<Written>,
    #[serde(default)]
    preview: Option<String>,
    /// The same picture with its size and its digest: absent from a record of
    /// before, whose picture then stays.
    #[serde(default)]
    preview_file: Option<Written>,
    /// How many frames of each kind were stacked.
    #[serde(default)]
    frames: serde_json::Value,
}

/// What is read of the record of the master of the whole field.
#[derive(Deserialize)]
struct FieldRecord {
    #[serde(rename = "fingerprint")]
    _fingerprint: String,
    #[serde(rename = "recipe")]
    _recipe: Vec<String>,
    /// Absent from a record of before: the master then stays.
    #[serde(default)]
    field: Option<Written>,
}

/// A record found in `stacked/`, and the files it names there.
struct Record {
    path: PathBuf,
    bytes: u64,
    written: Option<SystemTime>,
    /// `None`: a file the record names without its size nor its digest.
    results: Vec<(PathBuf, Option<Written>)>,
    masters: Vec<(PathBuf, Option<Written>)>,
    /// The poses it stacked. `None`: not said.
    poses: Option<u64>,
}

/// `name` in `stacked`, when it is the bare name of a file (a record never
/// leads out of its folder).
fn beside(stacked: &Path, name: &str) -> Option<PathBuf> {
    (Path::new(name).file_name()?.to_str()? == name).then(|| stacked.join(name))
}

fn read_record(stacked: &Path, name: &str) -> Option<Record> {
    let path = stacked.join(name);
    let bytes = plain_file_len(&path)?;
    let mut record = Record {
        written: fs::symlink_metadata(&path)
            .and_then(|meta| meta.modified())
            .ok(),
        bytes,
        results: Vec::new(),
        masters: Vec::new(),
        poses: None,
        path,
    };
    let text = || fs::read_to_string(stacked.join(name)).ok();
    if let Some(stem) = name.strip_suffix(FIELD_RECORD_SUFFIX) {
        let field: FieldRecord = serde_json::from_str(&text()?).ok()?;
        let name = format!("{stem}{FIELD_SUFFIX}");
        let line = field.field.filter(|line| line.file == name);
        record.masters.push((beside(stacked, &name)?, line));
        return Some(record);
    }
    if !RECORD_SUFFIXES.iter().any(|end| name.ends_with(end)) {
        return None;
    }
    let run: RunRecord = serde_json::from_str(&text()?).ok()?;
    record.poses = run.frames.get("lights").and_then(serde_json::Value::as_u64);
    for line in run.outputs {
        if let Some(file) = beside(stacked, &line.file) {
            record.results.push((file, Some(line)));
        }
    }
    if let Some(name) = run.preview
        && let Some(file) = beside(stacked, &name)
    {
        let line = run.preview_file.filter(|line| line.file == name);
        record.results.push((file, line));
    }
    if let Some(line) = run.integration
        && let Some(file) = beside(stacked, &line.file)
    {
        record.masters.push((file, Some(line)));
    }
    Some(record)
}

/// The file `path` as Astro Sync left it: a regular file of the size its
/// record `line` says, and not written since the record -- else of the digest
/// it says. Without a line (the master of the whole field and the picture of
/// a plan of an older record) nothing tells it from a file the person put
/// there under that name: it stays. `None`: not Astro Sync's, or no longer.
fn as_written(path: &Path, line: Option<&Written>, record: Option<SystemTime>) -> Option<Item> {
    let meta = fs::symlink_metadata(path)
        .ok()
        .filter(fs::Metadata::is_file)?;
    let untouched = meta
        .modified()
        .ok()
        .zip(record)
        .is_some_and(|(file, record)| file <= record);
    let line = line?;
    let sha256 = line.sha256.as_ref()?.to_ascii_lowercase();
    if line.bytes? != meta.len() || !(untouched || holds(path, &sha256)) {
        return None;
    }
    Some(Item::file(path.into(), meta.len(), Some(sha256)))
}

/// Whether the bytes of `path` are the ones of `sha256`.
fn holds(path: &Path, sha256: &str) -> bool {
    file_sha256(path).is_ok_and(|found| found == sha256)
}

/// Half a master a stop left (`.<family>_integration.fit.part`): the copy is
/// hidden, renamed once whole.
fn is_half_a_master(name: &str) -> bool {
    name.starts_with('.')
        && [INTEGRATION_SUFFIX, FIELD_SUFFIX]
            .iter()
            .any(|end| name.ends_with(&format!("{end}.part")))
}

/// How many poses the masters of `records` were made from, each stacking
/// counted once. The master of the whole field is the one of the stacking of
/// its name. `None`: a record does not say it.
fn poses_of_masters(records: &[Record], masters: &[Item]) -> Option<u64> {
    let mut stackings: HashMap<PathBuf, Option<u64>> = HashMap::new();
    for master in masters {
        // The last stacking that wrote it, when several name it.
        let record = records
            .iter()
            .filter(|record| record.masters.iter().any(|(path, _)| *path == master.path))
            .max_by_key(|record| record.written)?;
        let name = record.path.file_name()?.to_str()?;
        let stacking = match name.strip_suffix(FIELD_RECORD_SUFFIX) {
            Some(stem) => {
                let of_field = record
                    .path
                    .with_file_name(format!("{stem}{STACKING_RECORD_SUFFIX}"));
                records.iter().find(|record| record.path == of_field)?
            }
            None => record,
        };
        // None at all is not a count a master can have.
        stackings.insert(
            stacking.path.clone(),
            stacking.poses.filter(|poses| *poses > 0),
        );
    }
    stackings.into_values().sum()
}

/// `target`: the target folder of a night, whose poses the masters come from.
fn read_stacked(
    owner: Owner,
    home: &Path,
    target: Option<&Path>,
    stacked: &Path,
    sent: &HashSet<String>,
) -> StackedSet {
    let mut set = StackedSet {
        owner,
        home: home.to_path_buf(),
        folder: stacked.to_path_buf(),
        lights: target.map(|target| target_part_dir(target, TargetPart::Lights)),
        poses: Some(0),
        masters: Vec::new(),
        results: Vec::new(),
        sent: false,
        held_bytes: 0,
    };
    let Ok(entries) = fs::read_dir(stacked) else {
        return set;
    };
    let mut records = Vec::new();
    for entry in entries.filter_map(Result::ok) {
        // A link or a folder is the person's: never listed.
        if !entry.file_type().is_ok_and(|kind| kind.is_file()) {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if is_half_a_master(&name) {
            let bytes = entry.metadata().map_or(0, |meta| meta.len());
            set.results.push(Item::file(entry.path(), bytes, None));
        } else if let Some(record) = read_record(stacked, &name) {
            records.push(record);
        }
    }
    records.sort_by(|a, b| a.path.cmp(&b.path));
    // The files first: a master made again is named by two records, and only
    // the last one still says it.
    let mut known = HashSet::new();
    for record in &records {
        for (named, found) in [
            (&record.results, &mut set.results),
            (&record.masters, &mut set.masters),
        ] {
            for (path, line) in named {
                if !known.contains(path)
                    && let Some(item) = as_written(path, line.as_ref(), record.written)
                {
                    known.insert(path.clone());
                    found.push(item);
                }
            }
        }
    }
    let mut images = set
        .results
        .iter()
        .filter(|item| is_result_image(&item.path))
        .peekable();
    // An image its record names, gone or no longer as written: the folder is
    // not what the space holds.
    let lost = records
        .iter()
        .flat_map(|record| &record.results)
        .any(|(path, _)| is_result_image(path) && !known.contains(path));
    set.poses = poses_of_masters(&records, &set.masters);
    set.sent = !lost
        && images.peek().is_some()
        && images.all(|item| item.sha256.as_ref().is_some_and(|sha| sent.contains(sha)));
    // Then the records, each with what is left of what it names.
    for record in records {
        let there = |named: &[(PathBuf, Option<Written>)]| {
            named.iter().any(|(path, _)| known.contains(path))
        };
        let (results, masters) = (there(&record.results), there(&record.masters));
        let names: Vec<PathBuf> = record
            .results
            .into_iter()
            .chain(record.masters)
            .map(|(path, _)| path)
            .collect();
        if names
            .iter()
            .any(|path| !known.contains(path) && is_there(path))
        {
            set.held_bytes += record.bytes;
            continue;
        }
        let field = record.path.to_string_lossy().ends_with(FIELD_RECORD_SUFFIX);
        let item = Item {
            names,
            ..Item::file(record.path, record.bytes, None)
        };
        if field || (masters && !results) {
            set.masters.push(item);
        } else {
            set.results.push(item);
        }
    }
    set
}

fn is_there(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

fn inventory(root: &Path, data_dir: &Path, sent: &HashSet<String>) -> Inventory {
    let mut found = Inventory {
        sets: Vec::new(),
        scratch: Vec::new(),
        other_produced_bytes: 0,
    };
    let legacy = data_dir.join(LEGACY_SCRATCH_DIR);
    if real_dir(&legacy) {
        found.scratch.push((legacy, false));
    }
    let Ok(entries) = fs::read_dir(root) else {
        return found;
    };
    for entry in entries.filter_map(Result::ok) {
        let home = entry.path();
        // The files Astro Sync keeps at the root for the person and an AI
        // assistant are its own, small, and not cleanable.
        if entry.file_type().is_ok_and(|kind| kind.is_file()) {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name == ASSISTANT_FILE_NAME
                || name == README_FILE_NAME
                || (name.starts_with(GUIDE_FILE_STEM) && name.ends_with(".md"))
            {
                found.other_produced_bytes += entry.metadata().map_or(0, |meta| meta.len());
            }
            continue;
        }
        // A link to a folder is the person's own: neither read nor followed.
        if !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            continue;
        }
        let night = plain_file_len(&home.join(NIGHT_IDENTITY_FILE));
        let plan = plain_file_len(&home.join(PLAN_IDENTITY_FILE));
        if night.is_none() && plan.is_none() {
            continue;
        }
        found.other_produced_bytes += night.unwrap_or(0) + plan.unwrap_or(0);
        let work = home.join(WORK_DIR);
        if real_dir(&work) {
            found.scratch.push((work, true));
        }
        if plan.is_some() {
            for stacked in produced_dirs(&home, STACKED_DIR) {
                let set = read_stacked(Owner::Plan, &home, None, &stacked, sent);
                found.other_produced_bytes += set.held_bytes;
                found.sets.push(set);
            }
        }
        if night.is_some() {
            let Ok(targets) = fs::read_dir(&home) else {
                continue;
            };
            for target in targets.filter_map(Result::ok) {
                let folder = target.path();
                if !target.file_type().is_ok_and(|kind| kind.is_dir()) {
                    continue;
                }
                let Some(identity) = plain_file_len(&folder.join(TARGET_IDENTITY_FILE)) else {
                    continue;
                };
                found.other_produced_bytes += identity;
                for progression in produced_dirs(&folder, PROGRESSION_DIR) {
                    found.other_produced_bytes += tree_bytes(&progression);
                }
                for stacked in produced_dirs(&folder, STACKED_DIR) {
                    let set = read_stacked(Owner::Night, &home, Some(&folder), &stacked, sent);
                    found.other_produced_bytes += set.held_bytes;
                    found.sets.push(set);
                }
            }
        }
    }
    found
}

/* --------------------------------- The scan -------------------------------- */

fn sum(items: &[Item]) -> u64 {
    items.iter().map(|item| item.bytes).sum()
}

fn empty_category(kind: CategoryKind) -> CategoryScan {
    CategoryScan {
        kind,
        bytes: 0,
        count: 0,
        sent_bytes: 0,
        unsent_bytes: 0,
        sent_count: 0,
        unsent_count: 0,
    }
}

fn results_category(kind: CategoryKind, owner: Owner, sets: &[StackedSet]) -> CategoryScan {
    let mut category = empty_category(kind);
    let mut homes = HashSet::new();
    let mut sent_homes = HashSet::new();
    let mut unsent_homes = HashSet::new();
    for set in sets
        .iter()
        .filter(|set| set.owner == owner && !set.results.is_empty())
    {
        let bytes = sum(&set.results);
        category.bytes += bytes;
        homes.insert(&set.home);
        if set.sent {
            category.sent_bytes += bytes;
            sent_homes.insert(&set.home);
        } else {
            category.unsent_bytes += bytes;
            unsent_homes.insert(&set.home);
        }
    }
    category.count = homes.len() as u64;
    category.sent_count = sent_homes.len() as u64;
    category.unsent_count = unsent_homes.len() as u64;
    category
}

/// Measures the produced files of the working folder (see the module's
/// documentation). `sent` comes from [`held_online`]. Never an error: a
/// folder that is not there is `reachable: false`.
#[must_use]
pub fn scan(root: &Path, data_dir: &Path, sent: &HashSet<String>) -> ProcessingScan {
    let python_env_bytes = {
        let env = python_env::env_dir(data_dir);
        if real_dir(&env) { tree_bytes(&env) } else { 0 }
    };
    let reachable = fs::metadata(root).is_ok_and(|meta| meta.is_dir());
    let mut scan = ProcessingScan {
        reachable,
        root: root.to_path_buf(),
        computed_at: crate::now_iso8601_utc(),
        folder_bytes: 0,
        user_bytes: 0,
        python_env_bytes,
        confirmed: true,
        masters_rebuildable: true,
        categories: Vec::new(),
        measured: Vec::new(),
    };
    // The legacy scratch lives in the data folder: still a temporary to say.
    let found = inventory(if reachable { root } else { Path::new("") }, data_dir, sent);
    let mut masters = empty_category(CategoryKind::Masters);
    let mut temp = empty_category(CategoryKind::Temp);
    let mut scratch_in_root = 0;
    for (path, in_root) in &found.scratch {
        let bytes = tree_bytes(path);
        temp.bytes += bytes;
        temp.count += 1;
        if *in_root {
            scratch_in_root += bytes;
        }
    }
    let mut master_homes = HashSet::new();
    for set in found.sets.iter().filter(|set| !set.masters.is_empty()) {
        masters.bytes += sum(&set.masters);
        master_homes.insert(&set.home);
    }
    scan.measured = found.sets.iter().map(StackedSet::measured).collect();
    scan.masters_rebuildable = scan.measured.iter().all(|folder| folder.poses_readable);
    masters.count = master_homes.len() as u64;
    let night_results = results_category(CategoryKind::NightResults, Owner::Night, &found.sets);
    let plan_renders = results_category(CategoryKind::PlanRenders, Owner::Plan, &found.sets);
    if reachable {
        scan.folder_bytes = tree_bytes(root);
        let produced = masters.bytes
            + night_results.bytes
            + plan_renders.bytes
            + scratch_in_root
            + found.other_produced_bytes;
        scan.user_bytes = scan.folder_bytes.saturating_sub(produced);
    }
    scan.categories = vec![masters, night_results, plan_renders, temp];
    scan
}

/* --------------------------------- The clean ------------------------------- */

/// Deletes `path` if it is a regular file (not a link) whose folder resolves
/// inside `canonical_root`, through no folder named `input` (what the person
/// gives Astro Sync); the size freed.
fn remove_plain_file(path: &Path, canonical_root: &Path) -> Result<u64, &'static str> {
    let meta = fs::symlink_metadata(path).map_err(|_| "io_error")?;
    if !meta.is_file() {
        return Err("not_a_plain_file");
    }
    let parent = path.parent().ok_or("outside_working_folder")?;
    let resolved = fs::canonicalize(parent).map_err(|_| "io_error")?;
    if !resolved.starts_with(canonical_root) {
        return Err("outside_working_folder");
    }
    if in_input(&resolved, canonical_root) {
        return Err("inside_input");
    }
    fs::remove_file(path).map_err(|_| "io_error")?;
    Ok(meta.len())
}

/// Whether `resolved` (a canonical folder under `canonical_root`) lies in a
/// folder named `input` (case ignored), below the working folder.
fn in_input(resolved: &Path, canonical_root: &Path) -> bool {
    resolved.strip_prefix(canonical_root).is_ok_and(|relative| {
        relative.components().any(|part| {
            part.as_os_str()
                .to_string_lossy()
                .eq_ignore_ascii_case(INPUT_DIR)
        })
    })
}

/// Removes a folder of Astro Sync's own work, entry by entry: a regular file
/// is deleted, a link is unlinked (its target is never read, followed or
/// deleted), a folder is emptied then removed. The size of the regular files.
fn remove_tree(folder: &Path, freed: &mut u64) -> std::io::Result<()> {
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let path = entry.path();
        let kind = entry.file_type()?;
        if kind.is_dir() {
            remove_tree(&path, freed)?;
        } else if kind.is_file() {
            let bytes = entry.metadata().map_or(0, |meta| meta.len());
            fs::remove_file(&path)?;
            *freed += bytes;
        } else {
            // A link (to a file or a folder): the link only.
            fs::remove_file(&path).or_else(|_| fs::remove_dir(&path))?;
        }
    }
    fs::remove_dir(folder)
}

/// Removes a scratch folder after checking it is a real folder (not a link)
/// that resolves under `canonical_base`.
fn remove_scratch_tree(path: &Path, canonical_base: &Path) -> Result<u64, &'static str> {
    if !real_dir(path) {
        return Err("not_a_plain_file");
    }
    let resolved = fs::canonicalize(path).map_err(|_| "io_error")?;
    if !resolved.starts_with(canonical_base) {
        return Err("outside_working_folder");
    }
    let mut freed = 0;
    remove_tree(path, &mut freed).map_err(|_| "io_error")?;
    Ok(freed)
}

/// Deletes what `kinds` name -- and only that (see the module's
/// documentation). Refusing while a stacking runs is the caller's: this
/// function cannot know. `sent` is read again by the caller just before;
/// `measured` is the one of the scan the person answered to: a folder that is
/// no longer as it was read then is kept (`changed_since`).
pub fn clean(
    root: &Path,
    data_dir: &Path,
    sent: &HashSet<String>,
    measured: &[MeasuredFolder],
    kinds: &[CleanKind],
) -> Result<CleanOutcome, CleanError> {
    if !fs::metadata(root).is_ok_and(|meta| meta.is_dir()) {
        return Err(CleanError::Unreachable(root.to_path_buf()));
    }
    let canonical_root =
        fs::canonicalize(root).map_err(|_| CleanError::Unreachable(root.into()))?;
    let canonical_data = fs::canonicalize(data_dir).unwrap_or_else(|_| data_dir.to_path_buf());
    let wants = |kind: CleanKind| kinds.contains(&kind);
    let found = inventory(root, data_dir, sent);
    let mut outcome = CleanOutcome {
        freed_bytes: 0,
        failed: Vec::new(),
        removed: Vec::new(),
    };
    let mut delete = |item: &Item| {
        // Read again now: a file written over since is the person's.
        if let Some(sha256) = &item.sha256
            && !holds(&item.path, sha256)
        {
            return;
        }
        match remove_plain_file(&item.path, &canonical_root) {
            Ok(bytes) => {
                outcome.freed_bytes += bytes;
                outcome.removed.push(item.path.clone());
            }
            Err(code) => outcome.failed.push(CleanFailure {
                path: item.path.clone(),
                code,
            }),
        }
    };
    let mut changed: Vec<&Item> = Vec::new();
    for set in &found.sets {
        let mut asked: Vec<&Item> = Vec::new();
        let key = set.folder_key();
        let before = measured.iter().find(|before| before.folder == key);
        if wants(CleanKind::Masters) {
            // Poses that could be read then and no longer now: the masters
            // were not said to be the last trace of them.
            if before.is_some_and(|before| !before.poses_readable || set.poses_readable()) {
                asked.extend(&set.masters);
            } else {
                changed.extend(&set.masters);
            }
        }
        let group = |sent: bool| {
            wants(if sent {
                CleanKind::SentResults
            } else {
                CleanKind::UnsentResults
            })
        };
        if before.is_some_and(|before| before.sent == set.sent && before.images == set.images()) {
            if group(set.sent) {
                asked.extend(&set.results);
            }
        } else if group(set.sent) || before.is_some_and(|before| group(before.sent)) {
            changed.extend(&set.results);
        }
        let (records, files): (Vec<&Item>, Vec<&Item>) =
            asked.into_iter().partition(|item| !item.names.is_empty());
        files.into_iter().for_each(&mut delete);
        records
            .into_iter()
            .filter(|record| !record.names.iter().any(|path| is_there(path)))
            .for_each(&mut delete);
    }
    outcome
        .failed
        .extend(changed.into_iter().map(|item| CleanFailure {
            path: item.path.clone(),
            code: "changed_since",
        }));
    if wants(CleanKind::Temp) {
        for (path, in_root) in &found.scratch {
            let base = if *in_root {
                &canonical_root
            } else {
                &canonical_data
            };
            match remove_scratch_tree(path, base) {
                Ok(bytes) => outcome.freed_bytes += bytes,
                Err(code) => outcome.failed.push(CleanFailure {
                    path: path.clone(),
                    code,
                }),
            }
        }
    }
    Ok(outcome)
}

/// "Reinstall…": removes the Python environment (`stacking-env/`) so the
/// installation makes it again from nothing. The size freed; nothing when
/// there is none.
pub fn remove_python_environment(data_dir: &Path) -> std::io::Result<u64> {
    let env = python_env::env_dir(data_dir);
    if !real_dir(&env) {
        return Ok(0);
    }
    let mut freed = 0;
    remove_tree(&env, &mut freed)?;
    Ok(freed)
}

#[cfg(all(test, unix))]
mod tests;
