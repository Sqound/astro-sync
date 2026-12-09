//! The update of Astro Sync by itself: the announcement of a new version and
//! its installation in one click.
//!
//! The releases of the public repository carry a `latest.json` (the version,
//! its notes, and for each system the address of the signed file and its
//! signature). Everything happens here, in Rust: the page is given no
//! permission of the updater plugin, it only calls the commands below and
//! listens to [`UPDATE_EVENT`].
//!
//! - **When.** A few seconds after the start, then at most once a day, only
//!   while « Vérifier automatiquement les mises à jour » is on. A check that
//!   fails (offline, the server not answering) says nothing and is tried
//!   again an hour later. « Rechercher une mise à jour » in Réglages checks
//!   at once and says what it found.
//! - **What is announced.** A version strictly newer than the running one and
//!   not a pre-release ([`is_newer`]). « Plus tard » hides it for a day.
//! - **Installing.** The file is downloaded and its signature checked by the
//!   plugin; the application is restarted only when no sending, stacking or
//!   tidying runs ([`Activity`]): until then it waits, and the window says so.
//! - **Linux.** Only the AppImage replaces itself. An installation from the
//!   `.deb` is told of the new version and given the page of the release.
//!
//! The restart is `AppHandle::restart`, the call `tauri-plugin-process` makes
//! for the page: made here, after the activity is checked, it needs no
//! permission of the page either.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use astro_sync_core::local_work::WorkKind;
use semver::Version;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, Runtime};
use tauri_plugin_updater::{Update, UpdaterExt};

use crate::error::CommandError;
use crate::state::LocalWorkControl;

/// The event every change of the update's state is emitted under, carrying
/// an [`UpdateView`].
pub const UPDATE_EVENT: &str = "astro-sync://update-event";

/// The page of the releases; a release's own page is `…/tag/v<version>`.
pub const RELEASES_URL: &str = "https://github.com/Sqound/astro-sync/releases";

/// At most one automatic check a day.
pub const CHECK_EVERY: Duration = Duration::from_secs(24 * 60 * 60);
/// How long « Plus tard » hides a version.
pub const LATER_FOR: Duration = CHECK_EVERY;
/// The first automatic check waits for the window to be drawn.
const FIRST_CHECK_AFTER: Duration = Duration::from_secs(8);
/// How often the scheduler looks whether a check is due (a failed check is
/// thus tried again an hour later).
const SCHEDULER_TICK: Duration = Duration::from_secs(60 * 60);
/// How often a downloaded update looks whether the work it waits for ended.
const WAIT_TICK: Duration = Duration::from_secs(2);
/// The longest a check may take before it counts as failed.
const CHECK_TIMEOUT: Duration = Duration::from_secs(30);

/* ------------------------------ The policy ------------------------------ */

/// Whether `candidate` is a version to announce to an application running
/// `current`: strictly newer in the order of Semantic Versioning, and not a
/// pre-release. A version that cannot be read is never announced.
#[must_use]
pub fn is_newer(current: &str, candidate: &str) -> bool {
    let (Ok(current), Ok(candidate)) = (
        Version::parse(current.trim().trim_start_matches('v')),
        Version::parse(candidate.trim().trim_start_matches('v')),
    ) else {
        return false;
    };
    candidate.pre.is_empty() && candidate > current
}

/// What is kept between two runs, in `updater.json` beside the settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct UpdatePrefs {
    /// « Vérifier automatiquement les mises à jour », on by default.
    pub auto_check: bool,
    /// The last check that got an answer, in seconds since 1970.
    pub last_check: Option<u64>,
    /// The newer version that check found, announced again at the next start
    /// without asking the network.
    pub known: Option<KnownRelease>,
    /// « Plus tard »: the version hidden, and since when.
    pub later: Option<Later>,
}

impl Default for UpdatePrefs {
    fn default() -> Self {
        Self {
            auto_check: true,
            last_check: None,
            known: None,
            later: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KnownRelease {
    pub version: String,
    pub notes: Option<String>,
    pub date: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Later {
    pub version: String,
    pub at: u64,
}

/// Whether the automatic check is due at `now` (seconds since 1970). Never
/// with the switch off; else when no check ever answered, a day after the
/// last one, or when the clock went back before it.
#[must_use]
pub fn automatic_check_due(prefs: &UpdatePrefs, now: u64) -> bool {
    if !prefs.auto_check {
        return false;
    }
    match prefs.last_check {
        None => true,
        Some(last) => now < last || now - last >= CHECK_EVERY.as_secs(),
    }
}

/// Whether « Plus tard » still hides `version` at `now`.
#[must_use]
pub fn hidden_by_later(prefs: &UpdatePrefs, version: &str, now: u64) -> bool {
    prefs.later.as_ref().is_some_and(|later| {
        later.version == version && now >= later.at && now - later.at < LATER_FOR.as_secs()
    })
}

/// The version to announce at the start, from what the last check found:
/// newer than the running one, and not hidden by « Plus tard ».
#[must_use]
pub fn announced_at_start<'a>(
    prefs: &'a UpdatePrefs,
    current: &str,
    now: u64,
) -> Option<&'a KnownRelease> {
    if !prefs.auto_check {
        return None;
    }
    prefs.known.as_ref().filter(|known| {
        is_newer(current, &known.version) && !hidden_by_later(prefs, &known.version, now)
    })
}

/// What runs on this computer and must not be cut by a restart.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Activity {
    /// Files being sent (`upload_next`, `upload_all`).
    pub sending: usize,
    /// A stacking or its progression images.
    pub stacking: bool,
    /// Files being copied or moved by « Ranger les fichiers ».
    pub organising: bool,
}

impl Activity {
    #[must_use]
    pub fn is_busy(self) -> bool {
        self.sending > 0 || self.stacking || self.organising
    }
}

/// What the restart does given what runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RestartDecision {
    Now,
    /// After the work in progress: the window says so.
    AfterTheWork,
}

#[must_use]
pub fn restart_decision(activity: Activity) -> RestartDecision {
    if activity.is_busy() {
        RestartDecision::AfterTheWork
    } else {
        RestartDecision::Now
    }
}

/// Whether this installation can replace itself: everywhere but a Linux
/// installed from the `.deb` (only the AppImage, which the system starts
/// with `APPIMAGE` set, replaces its own file).
#[must_use]
pub fn installable(os: &str, appimage: bool) -> bool {
    os != "linux" || appimage
}

/// The page of the release of `version`, for a manual download.
#[must_use]
pub fn release_page(version: &str) -> String {
    format!("{RELEASES_URL}/tag/v{}", version.trim_start_matches('v'))
}

/* ---------------------------- What is running --------------------------- */

static SENDING: AtomicUsize = AtomicUsize::new(0);

/// Held by a command while it sends files: a restart waits for its end.
#[must_use = "the sending is counted only while the guard lives"]
pub struct Sending(&'static AtomicUsize);

impl Sending {
    pub fn start() -> Self {
        Self::counted_in(&SENDING)
    }

    fn counted_in(counter: &'static AtomicUsize) -> Self {
        counter.fetch_add(1, Ordering::SeqCst);
        Self(counter)
    }
}

impl Drop for Sending {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

fn activity<R: Runtime>(app: &AppHandle<R>) -> Activity {
    let works = app.state::<LocalWorkControl>();
    Activity {
        sending: SENDING.load(Ordering::SeqCst),
        stacking: works.is_running(WorkKind::Stacking) || works.is_running(WorkKind::Progression),
        organising: works.is_running(WorkKind::Organise),
    }
}

/* ------------------------------ The window ------------------------------ */

/// Where the update stands, as the window shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Phase {
    /// Nothing to say.
    Idle,
    /// « Rechercher une mise à jour » is asking.
    Checking,
    /// The manual check found nothing newer.
    UpToDate,
    /// The manual check got no answer (offline).
    CheckFailed,
    Available {
        version: String,
        notes: Option<String>,
        date: Option<String>,
        /// `false` on a Linux installed from the `.deb`.
        can_install: bool,
        release_url: String,
    },
    Downloading {
        version: String,
        downloaded: u64,
        total: Option<u64>,
    },
    /// Downloaded; waits for a sending or a stacking to end.
    Waiting {
        version: String,
    },
    Installing {
        version: String,
    },
    Failed {
        version: String,
        message: String,
        release_url: String,
    },
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateView {
    pub current_version: String,
    pub auto_check: bool,
    /// A sending, a stacking or a tidying runs now.
    pub busy: bool,
    pub phase: Phase,
}

/* ------------------------------- The state ------------------------------ */

struct Inner {
    prefs: UpdatePrefs,
    phase: Phase,
    /// The update the last check returned, ready to download.
    pending: Option<Update>,
}

/// Tauri-managed: the state of the update and the file it is kept in.
pub struct UpdateState {
    inner: Mutex<Inner>,
    prefs_path: Option<PathBuf>,
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

fn load_prefs(path: &Path) -> UpdatePrefs {
    std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

fn save_prefs(path: Option<&Path>, prefs: &UpdatePrefs) {
    let Some(path) = path else { return };
    let Ok(bytes) = serde_json::to_vec_pretty(prefs) else {
        return;
    };
    // Through a temporary file: a stop in the middle never leaves half a file.
    let temporary = path.with_extension("json.tmp");
    if std::fs::write(&temporary, bytes).is_ok() {
        let _ = std::fs::rename(&temporary, path);
    }
}

fn current_version<R: Runtime>(app: &AppHandle<R>) -> String {
    app.package_info().version.to_string()
}

fn can_install_here() -> bool {
    installable(std::env::consts::OS, std::env::var_os("APPIMAGE").is_some())
}

fn available(known: &KnownRelease) -> Phase {
    Phase::Available {
        version: known.version.clone(),
        notes: known.notes.clone(),
        date: known.date.clone(),
        can_install: can_install_here(),
        release_url: release_page(&known.version),
    }
}

fn lock(state: &UpdateState) -> std::sync::MutexGuard<'_, Inner> {
    state.inner.lock().unwrap_or_else(|e| e.into_inner())
}

fn view<R: Runtime>(app: &AppHandle<R>) -> UpdateView {
    let state = app.state::<UpdateState>();
    let inner = lock(&state);
    UpdateView {
        current_version: current_version(app),
        auto_check: inner.prefs.auto_check,
        busy: activity(app).is_busy(),
        phase: inner.phase.clone(),
    }
}

fn set_phase<R: Runtime>(app: &AppHandle<R>, phase: Phase) {
    {
        let state = app.state::<UpdateState>();
        lock(&state).phase = phase;
    }
    let _ = app.emit(UPDATE_EVENT, view(app));
}

fn phase_of<R: Runtime>(app: &AppHandle<R>) -> Phase {
    let state = app.state::<UpdateState>();
    let phase = lock(&state).phase.clone();
    phase
}

/// Whether an installation is on its way (nothing else is started then).
fn installing(phase: &Phase) -> bool {
    matches!(
        phase,
        Phase::Downloading { .. } | Phase::Waiting { .. } | Phase::Installing { .. }
    )
}

/// Manages the state, announces what the last run found, and starts the
/// automatic checks. Called once from the application's `setup`.
pub fn install<R: Runtime>(app: &AppHandle<R>) {
    let prefs_path = crate::paths::resolve(app)
        .ok()
        .map(|paths| paths.data_dir.join("updater.json"));
    let prefs = prefs_path.as_deref().map(load_prefs).unwrap_or_default();
    let phase = announced_at_start(&prefs, &current_version(app), now_secs())
        .map_or(Phase::Idle, available);
    app.manage(UpdateState {
        inner: Mutex::new(Inner {
            prefs,
            phase,
            pending: None,
        }),
        prefs_path,
    });
    // A build made for development never asks by itself.
    if cfg!(debug_assertions) {
        return;
    }
    let handle = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(FIRST_CHECK_AFTER);
        loop {
            let due = {
                let state = handle.state::<UpdateState>();
                let prefs = lock(&state).prefs.clone();
                automatic_check_due(&prefs, now_secs())
            };
            if due {
                tauri::async_runtime::block_on(check(&handle, false));
            }
            std::thread::sleep(SCHEDULER_TICK);
        }
    });
}

fn with_prefs<R: Runtime>(app: &AppHandle<R>, change: impl FnOnce(&mut UpdatePrefs)) {
    let state = app.state::<UpdateState>();
    let mut inner = lock(&state);
    change(&mut inner.prefs);
    save_prefs(state.prefs_path.as_deref(), &inner.prefs);
}

/// One check. `manual`: « Rechercher une mise à jour », which says what it
/// found; otherwise nothing is said unless a newer version is found.
async fn check<R: Runtime>(app: &AppHandle<R>, manual: bool) {
    if installing(&phase_of(app)) {
        return;
    }
    if manual {
        set_phase(app, Phase::Checking);
    }
    let current = current_version(app);
    let found = match app
        .updater_builder()
        .version_comparator(|current, release| {
            is_newer(&current.to_string(), &release.version.to_string())
        })
        .timeout(CHECK_TIMEOUT)
        .build()
    {
        Ok(updater) => updater.check().await,
        Err(error) => Err(error),
    };
    let now = now_secs();
    match found {
        Ok(Some(update)) if is_newer(&current, &update.version) => {
            let known = KnownRelease {
                version: update.version.clone(),
                notes: update.body.clone().filter(|notes| !notes.trim().is_empty()),
                date: update.date.map(|date| date.to_string()),
            };
            with_prefs(app, |prefs| {
                prefs.last_check = Some(now);
                prefs.known = Some(known.clone());
            });
            let hidden = {
                let state = app.state::<UpdateState>();
                let mut inner = lock(&state);
                inner.pending = Some(update);
                hidden_by_later(&inner.prefs, &known.version, now)
            };
            if manual || !hidden {
                set_phase(app, available(&known));
            }
        }
        Ok(_) => {
            with_prefs(app, |prefs| {
                prefs.last_check = Some(now);
                prefs.known = None;
            });
            {
                let state = app.state::<UpdateState>();
                lock(&state).pending = None;
            }
            set_phase(app, if manual { Phase::UpToDate } else { Phase::Idle });
        }
        // Offline, or the server did not answer: an automatic check says
        // nothing and is tried again later.
        Err(error) => {
            eprintln!("astro-sync: the check for an update failed: {error}");
            if manual {
                set_phase(app, Phase::CheckFailed);
            }
        }
    }
}

/// Downloads, waits for the work in progress, installs and restarts. Runs on
/// a thread of its own; every step is said by [`UPDATE_EVENT`].
fn run_installation<R: Runtime>(app: AppHandle<R>, version: String) {
    let fail = |message: String| {
        eprintln!("astro-sync: the update to {version} failed: {message}");
        set_phase(
            &app,
            Phase::Failed {
                version: version.clone(),
                message,
                release_url: release_page(&version),
            },
        );
    };
    // The update the check returned, or a fresh check when the announcement
    // came from the last run.
    let pending = {
        let state = app.state::<UpdateState>();
        let pending = lock(&state).pending.clone();
        pending
    };
    let update = match pending {
        Some(update) if update.version == version => update,
        _ => {
            let fresh = tauri::async_runtime::block_on(async {
                app.updater_builder()
                    .version_comparator(|current, release| {
                        is_newer(&current.to_string(), &release.version.to_string())
                    })
                    .timeout(CHECK_TIMEOUT)
                    .build()?
                    .check()
                    .await
            });
            match fresh {
                Ok(Some(update)) => update,
                Ok(None) => return fail("the release is no longer available".to_string()),
                Err(error) => return fail(error.to_string()),
            }
        }
    };
    let version = update.version.clone();
    set_phase(
        &app,
        Phase::Downloading {
            version: version.clone(),
            downloaded: 0,
            total: None,
        },
    );
    let mut downloaded: u64 = 0;
    let mut said: u64 = 0;
    let bytes = tauri::async_runtime::block_on(update.download(
        |chunk, total| {
            downloaded += chunk as u64;
            // Said every 256 kB: enough for a smooth bar, few events.
            if downloaded - said >= 256 * 1024 || total == Some(downloaded) {
                said = downloaded;
                set_phase(
                    &app,
                    Phase::Downloading {
                        version: version.clone(),
                        downloaded,
                        total,
                    },
                );
            }
        },
        || {},
    ));
    let bytes = match bytes {
        Ok(bytes) => bytes,
        Err(error) => return fail(error.to_string()),
    };
    wait_for_the_work(&app, &version);
    set_phase(
        &app,
        Phase::Installing {
            version: version.clone(),
        },
    );
    // On Windows the installer takes over and the application ends here.
    if let Err(error) = update.install(bytes) {
        return fail(error.to_string());
    }
    // A work started while the files were replaced is let finish too.
    wait_for_the_work(&app, &version);
    app.restart();
}

fn wait_for_the_work<R: Runtime>(app: &AppHandle<R>, version: &str) {
    let mut said = false;
    while restart_decision(activity(app)) == RestartDecision::AfterTheWork {
        if !said {
            set_phase(
                app,
                Phase::Waiting {
                    version: version.to_string(),
                },
            );
            said = true;
        }
        std::thread::sleep(WAIT_TICK);
    }
}

/* ------------------------------ The commands ---------------------------- */

/// Where the update stands now (the window asks it when it opens, then
/// follows [`UPDATE_EVENT`]).
#[tauri::command]
pub fn update_view<R: Runtime>(app: AppHandle<R>) -> UpdateView {
    view(&app)
}

/// « Rechercher une mise à jour ».
#[tauri::command]
pub async fn update_check<R: Runtime>(app: AppHandle<R>) -> Result<UpdateView, CommandError> {
    check(&app, true).await;
    Ok(view(&app))
}

/// « Vérifier automatiquement les mises à jour ». Turned off, nothing is
/// announced by itself any more, the version found before included.
#[tauri::command]
pub fn update_auto_set<R: Runtime>(app: AppHandle<R>, enabled: bool) -> UpdateView {
    with_prefs(&app, |prefs| {
        prefs.auto_check = enabled;
        if !enabled {
            prefs.known = None;
        }
    });
    if !enabled && matches!(phase_of(&app), Phase::Available { .. }) {
        set_phase(&app, Phase::Idle);
    }
    view(&app)
}

/// « Plus tard »: the version is hidden for a day.
#[tauri::command]
pub fn update_later<R: Runtime>(app: AppHandle<R>) -> UpdateView {
    let version = match phase_of(&app) {
        Phase::Available { version, .. } | Phase::Failed { version, .. } => Some(version),
        _ => None,
    };
    if let Some(version) = version {
        let at = now_secs();
        with_prefs(&app, |prefs| prefs.later = Some(Later { version, at }));
    }
    if !installing(&phase_of(&app)) {
        set_phase(&app, Phase::Idle);
    }
    view(&app)
}

/// « Mettre à jour et redémarrer ». Answers at once; the download, the wait
/// for the work in progress and the restart follow on [`UPDATE_EVENT`].
#[tauri::command]
pub fn update_install<R: Runtime>(app: AppHandle<R>) -> UpdateView {
    let version = match phase_of(&app) {
        Phase::Available {
            version,
            can_install: true,
            ..
        }
        | Phase::Failed { version, .. } => version,
        // Already on its way, or nothing to install.
        _ => return view(&app),
    };
    if !can_install_here() {
        return view(&app);
    }
    set_phase(
        &app,
        Phase::Downloading {
            version: version.clone(),
            downloaded: 0,
            total: None,
        },
    );
    let handle = app.clone();
    std::thread::spawn(move || run_installation(handle, version));
    view(&app)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: u64 = 24 * 60 * 60;

    #[test]
    fn only_a_strictly_newer_release_is_announced() {
        assert!(is_newer("1.3.1", "1.3.2"));
        assert!(is_newer("1.3.1", "1.4.0"));
        assert!(is_newer("1.3.1", "2.0.0"));
        assert!(is_newer("1.3.1", "v1.3.2"), "the tag's « v » is read");
        // Numbers, not text: 1.10 comes after 1.9.
        assert!(is_newer("1.9.0", "1.10.0"));
        assert!(!is_newer("1.10.0", "1.9.0"));
        // The same version, an older one: never (no going back).
        assert!(!is_newer("1.3.1", "1.3.1"));
        assert!(!is_newer("1.3.1", "1.3.0"));
        assert!(!is_newer("1.3.1", "1.2.9"));
    }

    #[test]
    fn a_pre_release_or_an_unreadable_version_is_never_announced() {
        assert!(!is_newer("1.3.1", "1.4.0-beta.1"));
        assert!(!is_newer("1.3.1", "1.4"));
        assert!(!is_newer("1.3.1", ""));
        assert!(!is_newer("1.3.1", "latest"));
        assert!(!is_newer("not a version", "1.3.2"));
        // The release of a pre-release is newer than it.
        assert!(is_newer("1.4.0-beta.1", "1.4.0"));
    }

    #[test]
    fn the_automatic_check_runs_at_most_once_a_day() {
        let now = 1_765_000_000;
        let mut prefs = UpdatePrefs::default();
        assert!(prefs.auto_check, "on by default");
        assert!(automatic_check_due(&prefs, now), "never checked: due");
        prefs.last_check = Some(now);
        assert!(!automatic_check_due(&prefs, now));
        assert!(!automatic_check_due(&prefs, now + 60));
        assert!(!automatic_check_due(&prefs, now + DAY - 1));
        assert!(automatic_check_due(&prefs, now + DAY));
        assert!(automatic_check_due(&prefs, now + 3 * DAY));
        // A clock set back before the last check does not stop the checks.
        assert!(automatic_check_due(&prefs, now - 10));
    }

    #[test]
    fn the_switch_off_stops_every_automatic_check_and_announcement() {
        let now = 1_765_000_000;
        let mut prefs = UpdatePrefs {
            auto_check: false,
            last_check: None,
            known: Some(KnownRelease {
                version: "1.3.2".into(),
                notes: None,
                date: None,
            }),
            later: None,
        };
        assert!(!automatic_check_due(&prefs, now));
        assert!(!automatic_check_due(&prefs, now + 10 * DAY));
        assert_eq!(announced_at_start(&prefs, "1.3.1", now), None);
        prefs.auto_check = true;
        assert!(automatic_check_due(&prefs, now));
        assert_eq!(
            announced_at_start(&prefs, "1.3.1", now).map(|k| k.version.as_str()),
            Some("1.3.2")
        );
    }

    #[test]
    fn the_preferences_missing_or_unreadable_read_as_the_defaults() {
        let folder =
            std::env::temp_dir().join(format!("astro-sync-updater-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("updater.json");
        assert_eq!(load_prefs(&path), UpdatePrefs::default());
        std::fs::write(&path, b"{ not json").unwrap();
        assert_eq!(load_prefs(&path), UpdatePrefs::default());
        // An older file without the switch keeps it on.
        std::fs::write(&path, br#"{"lastCheck": 12}"#).unwrap();
        let read = load_prefs(&path);
        assert!(read.auto_check);
        assert_eq!(read.last_check, Some(12));
        let prefs = UpdatePrefs {
            auto_check: false,
            last_check: Some(99),
            known: None,
            later: Some(Later {
                version: "1.3.2".into(),
                at: 50,
            }),
        };
        save_prefs(Some(&path), &prefs);
        assert_eq!(load_prefs(&path), prefs);
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn later_hides_that_version_for_a_day_and_not_the_next_one() {
        let now = 1_765_000_000;
        let prefs = UpdatePrefs {
            known: Some(KnownRelease {
                version: "1.3.2".into(),
                notes: Some("- A fix.".into()),
                date: None,
            }),
            later: Some(Later {
                version: "1.3.2".into(),
                at: now,
            }),
            ..UpdatePrefs::default()
        };
        assert!(hidden_by_later(&prefs, "1.3.2", now + 60));
        assert_eq!(announced_at_start(&prefs, "1.3.1", now + 60), None);
        assert!(!hidden_by_later(&prefs, "1.3.3", now + 60));
        assert!(!hidden_by_later(&prefs, "1.3.2", now + DAY));
        assert!(announced_at_start(&prefs, "1.3.1", now + DAY).is_some());
        // Once installed, the version found before is no longer announced.
        assert_eq!(announced_at_start(&prefs, "1.3.2", now + DAY), None);
    }

    #[test]
    fn no_restart_while_a_sending_or_a_stacking_runs() {
        assert_eq!(restart_decision(Activity::default()), RestartDecision::Now);
        for busy in [
            Activity {
                sending: 1,
                ..Activity::default()
            },
            Activity {
                sending: 3,
                ..Activity::default()
            },
            Activity {
                stacking: true,
                ..Activity::default()
            },
            Activity {
                organising: true,
                ..Activity::default()
            },
        ] {
            assert_eq!(
                restart_decision(busy),
                RestartDecision::AfterTheWork,
                "{busy:?}"
            );
        }
    }

    #[test]
    fn a_sending_counts_while_its_guard_lives() {
        // A counter of its own: the uploads of the other tests run beside.
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let first = Sending::counted_in(&COUNTER);
        let second = Sending::counted_in(&COUNTER);
        assert_eq!(COUNTER.load(Ordering::SeqCst), 2);
        drop(first);
        assert_eq!(COUNTER.load(Ordering::SeqCst), 1);
        drop(second);
        assert_eq!(COUNTER.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn only_the_appimage_replaces_itself_on_linux() {
        assert!(installable("macos", false));
        assert!(installable("windows", false));
        assert!(installable("linux", true));
        assert!(
            !installable("linux", false),
            "the .deb: the page, no button"
        );
    }

    #[test]
    fn the_page_of_a_release_names_its_tag() {
        assert_eq!(
            release_page("1.3.2"),
            "https://github.com/Sqound/astro-sync/releases/tag/v1.3.2"
        );
        assert_eq!(release_page("v1.3.2"), release_page("1.3.2"));
    }

    #[test]
    fn the_window_reads_the_phases_in_camel_case() {
        let phase = Phase::Available {
            version: "1.3.2".into(),
            notes: Some("- A fix.".into()),
            date: None,
            can_install: false,
            release_url: release_page("1.3.2"),
        };
        let json = serde_json::to_value(&phase).unwrap();
        assert_eq!(json["kind"], "available");
        assert_eq!(json["canInstall"], false);
        assert_eq!(
            json["releaseUrl"],
            "https://github.com/Sqound/astro-sync/releases/tag/v1.3.2"
        );
        let json = serde_json::to_value(Phase::UpToDate).unwrap();
        assert_eq!(json["kind"], "upToDate");
        let json = serde_json::to_value(Phase::CheckFailed).unwrap();
        assert_eq!(json["kind"], "checkFailed");
    }

    /// The public key of the updater in `tauri.conf.json`: without it no
    /// release could be installed by the application. The release workflow
    /// checks the same thing before building.
    #[test]
    fn the_public_key_of_the_updater_is_set() {
        let config: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        let key = config["plugins"]["updater"]["pubkey"]
            .as_str()
            .unwrap_or_default();
        assert!(
            !key.trim().is_empty(),
            "plugins.updater.pubkey is empty in tauri.conf.json"
        );
        // `tauri signer generate` writes the minisign public key in base64.
        let decoded = base64_decode(key.trim()).expect("the key is not base64");
        let text = String::from_utf8(decoded).expect("the key is not text");
        assert!(
            text.starts_with("untrusted comment: minisign public key"),
            "{text}"
        );
    }

    #[test]
    fn the_updater_reads_the_latest_release_of_the_public_repository() {
        let config: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        assert_eq!(
            config["plugins"]["updater"]["endpoints"],
            serde_json::json!([
                "https://github.com/Sqound/astro-sync/releases/latest/download/latest.json"
            ])
        );
        // The page is given none of the plugin's permissions.
        let capability: serde_json::Value =
            serde_json::from_str(include_str!("../capabilities/default.json")).unwrap();
        let permissions = capability["permissions"].as_array().unwrap();
        assert!(permissions
            .iter()
            .all(|p| !p.as_str().unwrap_or("").starts_with("updater:")
                && !p.as_str().unwrap_or("").starts_with("process:")));
    }

    /// Standard base64, for the test of the key only.
    fn base64_decode(text: &str) -> Option<Vec<u8>> {
        const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut bits: u32 = 0;
        let mut count = 0;
        let mut out = Vec::new();
        for byte in text.bytes().filter(|b| *b != b'=') {
            let value = ALPHABET.iter().position(|c| *c == byte)? as u32;
            bits = (bits << 6) | value;
            count += 6;
            if count >= 8 {
                count -= 8;
                out.push((bits >> count) as u8);
                bits &= (1 << count) - 1;
            }
        }
        Some(out)
    }
}
