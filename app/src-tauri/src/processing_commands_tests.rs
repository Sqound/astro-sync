//! `processing_files_scan` and `processing_files_clean` driven through
//! Tauri's IPC, in the throwaway home of `wake_tests.rs`.

use std::time::Duration;

use astro_sync_core::image_adjust::file_sha256;
use astro_sync_core::local_work::WorkKind;
use astro_sync_core::upload_queue::{EntryTarget, ResultFile, ResultKind};
use tauri::Manager;

use crate::state::LocalWorkControl;
use crate::wake_tests::{fast, harness, serialized, unique_dir};

fn write(path: &std::path::Path, bytes: usize) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, vec![b'x'; bytes]).unwrap();
}

/// The render and the master of M31, with the record the stacking writes.
fn stacked_m31(night: &std::path::Path) {
    write(&night.join(".astro-sync-night.json"), 10);
    write(&night.join("M31/.astro-sync-target.json"), 10);
    let stacked = night.join("M31/stacked");
    let line = |file: &str, bytes: usize| {
        write(&stacked.join(file), bytes);
        let sha256 = file_sha256(&stacked.join(file)).unwrap();
        serde_json::json!({ "file": file, "bytes": bytes, "sha256": sha256 })
    };
    let record = serde_json::json!({
        "outputs": [line("M31_natural.tif", 3_000)],
        "integration": line("IRCUT_30s_integration.fit", 4_000),
        "frames": { "lights": 1 },
    });
    std::fs::write(stacked.join("M31_stacking.json"), record.to_string()).unwrap();
}

fn record_bytes(night: &std::path::Path) -> u64 {
    std::fs::metadata(night.join("M31/stacked/M31_stacking.json"))
        .unwrap()
        .len()
}

#[test]
fn the_working_folder_is_scanned_cleaned_and_refused_while_a_stacking_runs() {
    let _serial = serialized();
    let harness = harness(fast());
    let _ = std::fs::remove_file(harness.config_dir.join("local-settings.json"));
    // The tests share the upload queue: a row left by another one, for the
    // same bytes, would count the render below as sent.
    let queue_path = crate::paths::resolve(harness.app.handle()).unwrap().queue;
    let _ = std::fs::remove_file(&queue_path);
    let root = unique_dir("processing-commands");
    let call = |command: &str, args: serde_json::Value| {
        harness.invoke(command, args).answer(Duration::from_secs(5))
    };
    call(
        "working_folder_set",
        serde_json::json!({ "folder": root.to_string_lossy() }),
    )
    .unwrap();

    let night = root.join("2026-10-07 · Col · aaaaaa");
    stacked_m31(&night);
    write(&night.join("M31/lights/Light_0001.fits"), 1_000);
    write(&night.join(".astro-sync-work/stacking/job/frame"), 50);

    let scan = call("processing_files_scan", serde_json::json!({})).unwrap();
    assert_eq!(scan["reachable"], true);
    assert_eq!(scan["userBytes"], 1_000);
    let kinds: Vec<&str> = scan["categories"]
        .as_array()
        .unwrap()
        .iter()
        .map(|category| category["kind"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, ["masters", "nightResults", "planRenders", "temp"]);
    assert_eq!(scan["categories"][0]["bytes"], 4_000);
    // No row in the queue: the render counts as not sent.
    assert_eq!(
        scan["categories"][1]["unsentBytes"],
        3_000 + record_bytes(&night)
    );
    // Nothing was sent from here: the space is not asked.
    assert_eq!(scan["confirmed"], true);
    assert_eq!(scan["mastersRebuildable"], true);
    let measured = &scan["measured"];
    assert_eq!(scan["categories"][3]["bytes"], 50);

    // A stacking is running: nothing is deleted.
    let stacking = harness
        .app
        .state::<LocalWorkControl>()
        .arm_kind(WorkKind::Stacking);
    let refused = call(
        "processing_files_clean",
        serde_json::json!({
            "kinds": ["masters", "unsentResults", "temp"],
            "confirmed": true,
            "measured": measured,
        }),
    )
    .unwrap_err();
    assert_eq!(refused["code"], "processing_files_busy");
    assert!(night.join("M31/stacked/M31_natural.tif").is_file());
    drop(stacking);

    // Only the masters and the temporaries are asked for.
    let cleaned = call(
        "processing_files_clean",
        serde_json::json!({
            "kinds": ["masters", "temp"],
            "confirmed": true,
            "measured": measured,
        }),
    )
    .unwrap();
    assert_eq!(cleaned["freedBytes"], 4_050);
    assert!(cleaned["failed"].as_array().unwrap().is_empty());
    assert!(night.join("M31/stacked/M31_natural.tif").is_file());
    assert!(night.join("M31/lights/Light_0001.fits").is_file());
    assert!(!night.join(".astro-sync-work").exists());

    // The folder goes away (a disk unplugged): not reachable, no error.
    std::fs::remove_dir_all(&root).unwrap();
    let scan = call("processing_files_scan", serde_json::json!({})).unwrap();
    assert_eq!(scan["reachable"], false);
    let refused = call(
        "processing_files_clean",
        serde_json::json!({
            "kinds": ["masters"],
            "confirmed": true,
            "measured": scan["measured"],
        }),
    )
    .unwrap_err();
    assert_eq!(refused["code"], "folder_not_found");
}

/// An image this computer sent is « already online » only once the space says
/// so: without an answer it counts as not sent, and nothing is deleted on the
/// word of the queue alone.
#[test]
fn an_image_sent_from_here_is_not_deleted_as_sent_without_an_answer_of_the_space() {
    let _serial = serialized();
    let harness = harness(fast());
    let _ = std::fs::remove_file(harness.config_dir.join("local-settings.json"));
    let root = unique_dir("processing-no-answer");
    let call = |command: &str, args: serde_json::Value| {
        harness
            .invoke(command, args)
            .answer(Duration::from_secs(20))
    };
    call(
        "working_folder_set",
        serde_json::json!({ "folder": root.to_string_lossy() }),
    )
    .unwrap();
    let night = root.join("2026-10-07 · Col · aaaaaa");
    stacked_m31(&night);
    let render = night.join("M31/stacked/M31_natural.tif");
    let sha256 = file_sha256(&render).unwrap();
    let paths = crate::paths::resolve(harness.app.handle()).unwrap();
    let queue = crate::paths::open_queue(&paths).unwrap();
    queue
        .enqueue_results(&[ResultFile {
            path: render.clone(),
            sha256: sha256.clone(),
            size: 3_000,
            kind: ResultKind::Stacked,
            target: EntryTarget::default(),
        }])
        .unwrap();
    queue.mark_completed(&sha256, "capture").unwrap();

    let scan = call("processing_files_scan", serde_json::json!({})).unwrap();
    assert_eq!(scan["confirmed"], false);
    assert_eq!(scan["categories"][1]["sentBytes"], 0);
    assert_eq!(scan["categories"][1]["unsentCount"], 1);
    assert_eq!(scan["mastersRebuildable"], false);
    let measured = &scan["measured"];
    for kinds in [["sentResults"], ["unsentResults"]] {
        call(
            "processing_files_clean",
            serde_json::json!({
                "kinds": kinds,
                "confirmed": true,
                "measured": measured,
            }),
        )
        .unwrap_err();
        assert!(render.is_file());
    }
    // The person ticked « not sent » knowing it: their choice is followed.
    call(
        "processing_files_clean",
        serde_json::json!({
            "kinds": ["unsentResults"],
            "confirmed": false,
            "measured": measured,
        }),
    )
    .unwrap();
    assert!(!render.exists());
}
