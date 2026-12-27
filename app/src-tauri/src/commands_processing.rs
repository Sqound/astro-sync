//! « Fichiers de traitement » of Réglages › Général: what the pipelines
//! produced in the working folder, measured, and cleaned on the person's
//! request -- never the person's own files (see
//! `astro_sync_core::processing_files`).

use tauri::{AppHandle, Manager, Runtime};

use std::collections::HashSet;
use std::path::Path;

use astro_sync_core::gui_bridge::HttpPortalGuiTransport;
use astro_sync_core::local_work::WorkKind;
use astro_sync_core::processing_files::{
    self, CleanKind, CleanOutcome, MeasuredFolder, ProcessingScan,
};
use astro_sync_core::upload_queue::UploadQueue;

use crate::commands::{local_work, require_portal_and_token, run_blocking, service_wait};
use crate::commands_night::{install_python_env, root_of, settings, transport, EnvAnswer};
use crate::error::CommandError;
use crate::paths;
use crate::state::LocalWorkControl;

/// A stacking, a plan image or the progression images write in the places
/// this cleans: nothing is cleaned (or reinstalled) while one runs.
fn refuse_while_working<R: Runtime>(app: &AppHandle<R>) -> Result<(), CommandError> {
    let control = app.state::<LocalWorkControl>();
    if control.is_running(WorkKind::Stacking) || control.is_running(WorkKind::Progression) {
        return Err(CommandError::new(
            "processing_files_busy",
            "A stacking or a treatment is running.",
        ));
    }
    Ok(())
}

/// The results of the folder the space this computer is linked to holds now
/// (nothing is asked when none was sent there). `waiting`: the person asked
/// to delete, the service is given the time to start; otherwise it answers at
/// once or not at all. An error: no answer.
fn held_online<R: Runtime>(
    app: &AppHandle<R>,
    root: &Path,
    data_dir: &Path,
    queue: &UploadQueue,
    waiting: bool,
) -> Result<HashSet<String>, CommandError> {
    let sent = processing_files::sent_files(queue);
    processing_files::held_online(root, data_dir, &sent, || {
        let (portal, token) = require_portal_and_token(app)?;
        let transport = if waiting {
            transport(app)?
        } else {
            let (wait, hooks) = service_wait(app);
            HttpPortalGuiTransport::with_options(wait.background, hooks.muted())?
        };
        Ok((transport, portal, token))
    })
}

/// The sizes of the produced files, apart from the person's own. Reads only;
/// off the window's thread (the folder may be on an external disk).
#[tauri::command]
pub async fn processing_files_scan<R: Runtime>(
    app: AppHandle<R>,
) -> Result<ProcessingScan, CommandError> {
    run_blocking(move || {
        let paths = paths::resolve(&app)?;
        let root = root_of(&settings(&paths)?)?;
        let held = paths::open_queue(&paths)
            .and_then(|queue| held_online(&app, &root, &paths.data_dir, &queue, false));
        let mut scan = processing_files::scan(
            &root,
            &paths.data_dir,
            held.as_ref().unwrap_or(&HashSet::new()),
        );
        scan.confirmed = held.is_ok();
        Ok(scan)
    })
    .await
}

/// « Supprimer »: what the ticked boxes name, and only that. `confirmed` is
/// the one of the scan the boxes were made from: without an answer of the
/// space they said every result « not sent »; with one, the space is asked
/// again, and nothing is deleted when it no longer answers. `measured` is that
/// scan's too: a folder that has changed since is kept. The references
/// to the deleted results are dropped from the upload queue; the nights read
/// their folders, so a night whose stacked image is gone is « à empiler »
/// again.
#[tauri::command]
pub async fn processing_files_clean<R: Runtime>(
    app: AppHandle<R>,
    kinds: Vec<CleanKind>,
    confirmed: bool,
    measured: Vec<MeasuredFolder>,
) -> Result<CleanOutcome, CommandError> {
    refuse_while_working(&app)?;
    run_blocking(move || {
        let paths = paths::resolve(&app)?;
        let root = root_of(&settings(&paths)?)?;
        let queue = paths::open_queue(&paths)?;
        let results = [CleanKind::SentResults, CleanKind::UnsentResults];
        let held = if confirmed && results.iter().any(|kind| kinds.contains(kind)) {
            held_online(&app, &root, &paths.data_dir, &queue, true)?
        } else {
            HashSet::new()
        };
        let outcome = processing_files::clean(&root, &paths.data_dir, &held, &measured, &kinds)
            .map_err(|error| CommandError::new("folder_not_found", error.to_string()))?;
        queue.forget_unfinished_files(&outcome.removed)?;
        Ok(outcome)
    })
    .await
}

/// « Réinstaller… » of the Python environment: removed, then made again by
/// the installation of « Dépendances ». A failure leaves the interrupted
/// installation, which « Dépendances » resumes.
#[tauri::command]
pub async fn python_env_reinstall<R: Runtime>(
    app: AppHandle<R>,
) -> Result<EnvAnswer, CommandError> {
    refuse_while_working(&app)?;
    let (cancel, _) = local_work(&app);
    run_blocking(move || {
        let paths = paths::resolve(&app)?;
        processing_files::remove_python_environment(&paths.data_dir)
            .map_err(|error| CommandError::new("io_error", error.to_string()))?;
        Ok(match install_python_env(&app, &paths, &cancel) {
            Ok(check) => EnvAnswer::Done { check },
            Err(failure) => EnvAnswer::Failed { failure },
        })
    })
    .await
}
