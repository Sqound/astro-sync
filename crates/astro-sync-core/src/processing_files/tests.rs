//! A temporary working folder with the person's files (some of them links),
//! the files the pipelines produced, and what "Clean" may and may not do.

use super::*;
use crate::test_support::TempDir;
use crate::upload_queue::{EntryTarget, QueueState, ResultFile, ResultKind, UploadQueue};
use std::os::unix::fs::symlink;

fn write(path: &Path, bytes: usize) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, vec![b'x'; bytes]).unwrap();
}

/// The digest of a file, as the records of Astro Sync and the queue write it.
fn digest(path: &Path) -> String {
    crate::image_adjust::file_sha256(path).unwrap()
}

/// What a stacking (`<name>_stacking.json`) or a plan image
/// (`<name>_plan.json`) leaves in `folder`: its outputs, its linear master
/// and, last, the record that names them with their sizes and digests.
fn produce(folder: &Path, record: &str, outputs: &[(&str, usize)], master: Option<(&str, usize)>) {
    let line = |(name, bytes): &(&str, usize)| {
        write(&folder.join(name), *bytes);
        serde_json::json!({
            "pipeline": "natural",
            "file": name,
            "bytes": bytes,
            "sha256": digest(&folder.join(name)),
        })
    };
    let outputs: Vec<_> = outputs.iter().map(line).collect();
    let master = master.as_ref().map(line);
    fs::write(
        folder.join(record),
        serde_json::json!({ "outputs": outputs, "integration": master }).to_string(),
    )
    .unwrap();
}

/// `path` was written a minute after everything else.
fn touch_later(path: &Path) {
    let later = SystemTime::now() + std::time::Duration::from_secs(60);
    let file = fs::File::options().write(true).open(path).unwrap();
    file.set_modified(later).unwrap();
}

fn len(path: &Path) -> u64 {
    fs::metadata(path).unwrap().len()
}

struct World {
    _temp: TempDir,
    root: PathBuf,
    data: PathBuf,
    /// A raw frame outside the working folder that a link points to.
    outside_frame: PathBuf,
    night_one: PathBuf,
    night_two: PathBuf,
    plan: PathBuf,
}

/// Two nights (M31 with masters, results, a scratch holding a link to a
/// frame; M42 with results only), a plan with renders, and the person's own
/// files everywhere: copied lights and logs, a final image, a linked frame, a
/// linked folder, an unknown file in `stacked/`.
fn world() -> World {
    let temp = TempDir::new("processing-files");
    let root = temp.path().join("Astro Sync");
    let data = temp.path().join("data");
    fs::create_dir_all(&data).unwrap();
    let outside = temp.path().join("elsewhere");
    let outside_frame = outside.join("Light_9999.fits");
    write(&outside_frame, 5_000);
    write(&outside.join("folder/inside.fits"), 7_000);

    let night_one = root.join("2026-10-07 · Col · aaaaaa");
    let night_two = root.join("2026-10-08 · Col · bbbbbb");
    for (night, target) in [(&night_one, "M31"), (&night_two, "M42")] {
        write(&night.join(NIGHT_IDENTITY_FILE), 10);
        write(&night.join(target).join(TARGET_IDENTITY_FILE), 10);
        // The person's.
        write(&night.join(target).join("lights/Light_0001.fits"), 1_000);
        write(&night.join(target).join("final/final.tif"), 900);
        write(&night.join("calibration/darks/master_dark.fit"), 800);
        write(&night.join("logs/PHD2_log.txt"), 100);
    }
    // Links the person made: a frame and a whole folder.
    symlink(&outside_frame, night_one.join("M31/lights/Light_LINK.fits")).unwrap();
    symlink(outside.join("folder"), night_one.join("M31/lights/linked")).unwrap();
    // The person's file in `stacked/` the stacking did not write.
    write(&night_one.join("M31/stacked/my notes.txt"), 33);
    // Produced, night one: a master, a render with its picture and record.
    produce(
        &night_one.join("M31/stacked"),
        "M31_stacking.json",
        &[("M31_natural.tif", 3_000), ("M31_natural.png", 500)],
        Some(("IRCUT_30s_integration.fit", 4_000)),
    );
    // A link in `stacked/` to the person's frame: never listed, never deleted.
    symlink(
        &outside_frame,
        night_one.join("M31/stacked/linked_render.tif"),
    )
    .unwrap();
    // The progression images: produced, not cleanable.
    write(&night_one.join("M31/progression/milestone_01.jpg"), 60);
    // The scratch of a stacking left by a hard stop, holding a link to a light.
    write(
        &night_one.join(".astro-sync-work/stacking/job/frame_00001.fits"),
        70,
    );
    symlink(
        night_one.join("M31/lights/Light_0001.fits"),
        night_one.join(".astro-sync-work/stacking/job/link_00002.fits"),
    )
    .unwrap();
    // Night two: results only, no master.
    produce(
        &night_two.join("M42/stacked"),
        "M42_stacking.json",
        &[("M42_natural.tif", 2_000), ("M42_natural.png", 100)],
        None,
    );
    // A plan.
    let plan = root.join("IC 1805 · cccccc");
    write(&plan.join(PLAN_IDENTITY_FILE), 15);
    produce(
        &plan.join("stacked"),
        "IC1805_plan.json",
        &[("IC1805_plan.tif", 6_000)],
        None,
    );
    // A folder of the person's own in the root (no identity): never read.
    write(&root.join("Mes images/stacked/theirs.tif"), 12_345);
    write(&root.join("ASSISTANT-IA.md"), 8);
    // The legacy scratch and the environment, in Astro Sync's data.
    write(&data.join("stacking-work/old/part"), 111);
    write(&data.join("stacking-env/lib/pkg.py"), 222);
    World {
        _temp: temp,
        root,
        data,
        outside_frame,
        night_one,
        night_two,
        plan,
    }
}

fn queue_with_sent(world: &World, files: &[&Path]) -> UploadQueue {
    let queue = UploadQueue::open(&world.data.join("queue.sqlite")).unwrap();
    for file in files {
        let sha = digest(file);
        queue
            .enqueue_results(&[ResultFile {
                path: file.to_path_buf(),
                sha256: sha.clone(),
                size: len(file),
                kind: ResultKind::Stacked,
                target: EntryTarget::default(),
            }])
            .unwrap();
        queue.mark_completed(&sha, "capture").unwrap();
    }
    queue
}

/// The clean of a person who answers at once: nothing changed since the scan.
fn clean(
    root: &Path,
    data_dir: &Path,
    sent: &HashSet<String>,
    kinds: &[CleanKind],
) -> Result<CleanOutcome, CleanError> {
    let measured = scan(root, data_dir, sent).measured;
    super::clean(root, data_dir, sent, &measured, kinds)
}

/// The record says how many poses it stacked, as every stacking does.
fn says_poses(record: &Path, poses: u64) {
    let mut text: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(record).unwrap()).unwrap();
    text["frames"] = serde_json::json!({ "lights": poses, "darks": 0 });
    fs::write(record, text.to_string()).unwrap();
}

fn category(scan: &ProcessingScan, kind: CategoryKind) -> &CategoryScan {
    scan.categories.iter().find(|c| c.kind == kind).unwrap()
}

#[test]
fn the_scan_measures_the_produced_files_apart_from_the_persons_own() {
    let world = world();
    let sent = sent_files(&queue_with_sent(
        &world,
        &[&world.night_one.join("M31/stacked/M31_natural.tif")],
    ));
    let scan = scan(&world.root, &world.data, &sent);
    assert!(scan.reachable);
    assert_eq!(scan.python_env_bytes, 222);

    let masters = category(&scan, CategoryKind::Masters);
    assert_eq!((masters.bytes, masters.count), (4_000, 1));

    // Night one is sent (its only TIFF is a completed row), night two is not.
    let one = len(&world.night_one.join("M31/stacked/M31_stacking.json"));
    let two = len(&world.night_two.join("M42/stacked/M42_stacking.json"));
    let of_plan = len(&world.plan.join("stacked/IC1805_plan.json"));
    let nights = category(&scan, CategoryKind::NightResults);
    assert_eq!(nights.bytes, 3_000 + 500 + one + 2_000 + 100 + two);
    assert_eq!(nights.sent_bytes, 3_000 + 500 + one);
    assert_eq!(nights.unsent_bytes, 2_100 + two);
    assert_eq!(
        (nights.count, nights.sent_count, nights.unsent_count),
        (2, 1, 1)
    );

    // The plan has no row: not sent.
    let plans = category(&scan, CategoryKind::PlanRenders);
    assert_eq!(
        (plans.bytes, plans.sent_bytes, plans.unsent_bytes),
        (6_000 + of_plan, 0, 6_000 + of_plan)
    );
    assert_eq!(
        (plans.count, plans.sent_count, plans.unsent_count),
        (1, 0, 1)
    );

    // The scratch of night one (a link weighs nothing) and the legacy one.
    let temp = category(&scan, CategoryKind::Temp);
    assert_eq!((temp.bytes, temp.count), (70 + 111, 2));

    // The person's (ASSISTANT-IA.md is Astro Sync's): lights (the links weigh nothing), finals, a calibration
    // master of their own, logs, `my notes.txt`, the folder without identity,
    // twice for the two nights.
    let theirs = 2 * (1_000 + 900 + 800 + 100) + 33 + 12_345;
    // ... and the link to a TIFF in `stacked/`, which is a link: nothing.
    assert_eq!(scan.user_bytes, theirs);
    assert_eq!(
        scan.folder_bytes,
        scan.user_bytes
            + 4_000
            + 5_600
            + one
            + two
            + 6_000
            + of_plan
            + 70
            + 60 // the progression images
            + 10 * 4 // the four identity files
            + 15 // the plan's identity
            + 8 // ASSISTANT-IA.md
    );
}

#[test]
fn a_folder_that_is_not_there_is_not_reachable_and_says_zero_everywhere() {
    let world = world();
    let scan = scan(&world.root.join("absent"), &world.data, &HashSet::new());
    assert!(!scan.reachable);
    assert_eq!((scan.folder_bytes, scan.user_bytes), (0, 0));
    assert_eq!(scan.python_env_bytes, 222);
    assert_eq!(category(&scan, CategoryKind::NightResults).bytes, 0);
    assert!(matches!(
        clean(
            &world.root.join("absent"),
            &world.data,
            &HashSet::new(),
            &[CleanKind::Masters]
        ),
        Err(CleanError::Unreachable(_))
    ));
}

#[test]
fn cleaning_deletes_only_what_was_asked_and_never_the_persons_files_or_a_links_target() {
    let world = world();
    let tif = world.night_one.join("M31/stacked/M31_natural.tif");
    let sent = sent_files(&queue_with_sent(&world, &[&tif]));
    let before = scan(&world.root, &world.data, &sent);
    let one = len(&world.night_one.join("M31/stacked/M31_stacking.json"));
    let two = len(&world.night_two.join("M42/stacked/M42_stacking.json"));

    let outcome = clean(
        &world.root,
        &world.data,
        &sent,
        &[CleanKind::Masters, CleanKind::SentResults, CleanKind::Temp],
    )
    .unwrap();
    assert!(outcome.failed.is_empty(), "{:?}", outcome.failed);
    assert_eq!(outcome.freed_bytes, 4_000 + 3_500 + one + 70 + 111);

    // Gone: the master, the sent render, its picture and record, the scratches.
    assert!(
        !world
            .night_one
            .join("M31/stacked/IRCUT_30s_integration.fit")
            .exists()
    );
    assert!(!tif.exists());
    assert!(!world.night_one.join("M31/stacked/M31_natural.png").exists());
    assert!(
        !world
            .night_one
            .join("M31/stacked/M31_stacking.json")
            .exists()
    );
    assert!(!world.night_one.join(".astro-sync-work").exists());
    assert!(!world.data.join("stacking-work").exists());
    assert!(outcome.removed.contains(&tif));

    // Kept: what was not asked (not sent: night two and the plan)...
    assert!(
        world
            .night_two
            .join("M42/stacked/M42_natural.tif")
            .is_file()
    );
    assert!(world.plan.join("stacked/IC1805_plan.tif").is_file());
    // ... the environment, the progression, the identities...
    assert!(world.data.join("stacking-env/lib/pkg.py").is_file());
    assert!(
        world
            .night_one
            .join("M31/progression/milestone_01.jpg")
            .is_file()
    );
    assert!(world.night_one.join(NIGHT_IDENTITY_FILE).is_file());
    // ... and everything the person made theirs.
    for kept in [
        "M31/lights/Light_0001.fits",
        "M31/final/final.tif",
        "calibration/darks/master_dark.fit",
        "logs/PHD2_log.txt",
        "M31/stacked/my notes.txt",
    ] {
        assert!(world.night_one.join(kept).is_file(), "{kept}");
    }
    assert!(world.root.join("Mes images/stacked/theirs.tif").is_file());
    // The links are still links, and their targets are untouched.
    for link in [
        "M31/lights/Light_LINK.fits",
        "M31/lights/linked",
        "M31/stacked/linked_render.tif",
    ] {
        let meta = fs::symlink_metadata(world.night_one.join(link)).unwrap();
        assert!(meta.file_type().is_symlink(), "{link}");
    }
    assert_eq!(fs::metadata(&world.outside_frame).unwrap().len(), 5_000);
    assert_eq!(
        fs::metadata(
            world
                .outside_frame
                .parent()
                .unwrap()
                .join("folder/inside.fits")
        )
        .unwrap()
        .len(),
        7_000
    );

    // The scan after says what is left: the person's own files are the same.
    let after = scan(&world.root, &world.data, &sent);
    assert_eq!(after.user_bytes, before.user_bytes);
    assert_eq!(category(&after, CategoryKind::Masters).bytes, 0);
    assert_eq!(category(&after, CategoryKind::Temp).bytes, 0);
    assert_eq!(category(&after, CategoryKind::NightResults).sent_bytes, 0);
    assert_eq!(
        category(&after, CategoryKind::NightResults).unsent_bytes,
        2_100 + two
    );
}

#[test]
fn the_results_not_sent_go_only_when_they_are_asked_for() {
    let world = world();
    let sent = HashSet::new();
    let two = len(&world.night_two.join("M42/stacked/M42_stacking.json"));
    let of_plan = len(&world.plan.join("stacked/IC1805_plan.json"));
    let outcome = clean(&world.root, &world.data, &sent, &[CleanKind::SentResults]).unwrap();
    assert_eq!(outcome.freed_bytes, 0, "nothing is sent, so nothing goes");
    assert!(
        world
            .night_two
            .join("M42/stacked/M42_natural.tif")
            .is_file()
    );

    let outcome = clean(&world.root, &world.data, &sent, &[CleanKind::UnsentResults]).unwrap();
    // The record of M31 stays with the master it names: without it nothing
    // would say Astro Sync wrote that master.
    assert_eq!(outcome.freed_bytes, 3_500 + 2_100 + two + 6_000 + of_plan);
    let record = world.night_one.join("M31/stacked/M31_stacking.json");
    assert!(record.is_file());
    assert!(!world.night_two.join("M42/stacked/M42_natural.tif").exists());
    assert!(!world.plan.join("stacked/IC1805_plan.tif").exists());
    // The master is not a result: it stays when only results are asked.
    assert!(
        world
            .night_one
            .join("M31/stacked/IRCUT_30s_integration.fit")
            .is_file()
    );
    assert!(world.night_one.join("M31/stacked/my notes.txt").is_file());

    // What is left of that night is the master and its record: no result is
    // announced any more, and the masters take the record with them.
    let after = scan(&world.root, &world.data, &sent);
    let nights = category(&after, CategoryKind::NightResults);
    assert_eq!((nights.bytes, nights.count), (0, 0));
    assert_eq!(
        category(&after, CategoryKind::Masters).bytes,
        4_000 + len(&record)
    );
    clean(&world.root, &world.data, &sent, &[CleanKind::Masters]).unwrap();
    assert!(!record.exists());
}

#[test]
fn a_night_folder_that_is_a_link_is_neither_read_nor_cleaned() {
    let world = world();
    let elsewhere = world.root.parent().unwrap().join("moved-night");
    fs::rename(&world.night_two, &elsewhere).unwrap();
    symlink(&elsewhere, &world.night_two).unwrap();
    let scan = scan(&world.root, &world.data, &HashSet::new());
    assert_eq!(category(&scan, CategoryKind::NightResults).count, 1);
    clean(
        &world.root,
        &world.data,
        &HashSet::new(),
        &[
            CleanKind::UnsentResults,
            CleanKind::Masters,
            CleanKind::Temp,
        ],
    )
    .unwrap();
    assert!(elsewhere.join("M42/stacked/M42_natural.tif").is_file());
}

#[test]
fn a_stacked_folder_that_is_a_link_leaves_what_it_points_to_alone() {
    let world = world();
    let outside = world.root.parent().unwrap().join("their-renders");
    write(&outside.join("render.tif"), 4_444);
    write(&outside.join("x_integration.fit"), 5_555);
    fs::remove_dir_all(world.night_two.join("M42/stacked")).unwrap();
    symlink(&outside, world.night_two.join("M42/stacked")).unwrap();
    let all = [
        CleanKind::Masters,
        CleanKind::SentResults,
        CleanKind::UnsentResults,
        CleanKind::Temp,
    ];
    clean(&world.root, &world.data, &HashSet::new(), &all).unwrap();
    assert_eq!(
        fs::metadata(outside.join("render.tif")).unwrap().len(),
        4_444
    );
    assert_eq!(
        fs::metadata(outside.join("x_integration.fit"))
            .unwrap()
            .len(),
        5_555
    );
}

#[test]
fn a_row_not_finished_of_a_deleted_file_is_forgotten_a_finished_one_stays() {
    let world = world();
    let sent_tif = world.night_one.join("M31/stacked/M31_natural.tif");
    let queue = queue_with_sent(&world, &[&sent_tif]);
    let waiting = world.night_two.join("M42/stacked/M42_natural.tif");
    queue
        .enqueue_results(&[ResultFile {
            path: waiting.clone(),
            sha256: "f".repeat(64),
            size: 1,
            kind: ResultKind::Stacked,
            target: EntryTarget::default(),
        }])
        .unwrap();
    let dropped = queue
        .forget_unfinished_files(&[sent_tif.clone(), waiting.clone()])
        .unwrap();
    assert_eq!(dropped, 1);
    let rows = queue.list().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].source_path, sent_tif);
    assert_eq!(rows[0].state, QueueState::Completed);
}

#[test]
fn the_python_environment_is_removed_apart_links_unlinked_never_followed() {
    let world = world();
    let interpreter = world.outside_frame.clone();
    symlink(&interpreter, world.data.join("stacking-env/python3")).unwrap();
    assert_eq!(remove_python_environment(&world.data).unwrap(), 222);
    assert!(!world.data.join("stacking-env").exists());
    assert_eq!(fs::metadata(&interpreter).unwrap().len(), 5_000);
    assert_eq!(remove_python_environment(&world.data).unwrap(), 0);
}

/* ------------------- The two forms of a target (Astro Sync 1.2.0) ------------------- */

/// A night of the new form (`M45/input/…`, `M45/output/…`) beside one of the
/// earlier form (the world above), and a plan of the new form.
struct NewForm {
    world: World,
    night: PathBuf,
    plan: PathBuf,
}

impl NewForm {
    /// The weight of the records of the three nights, and of the two plans.
    fn records(&self) -> (u64, u64) {
        let world = &self.world;
        (
            len(&world.night_one.join("M31/stacked/M31_stacking.json"))
                + len(&world.night_two.join("M42/stacked/M42_stacking.json"))
                + len(&self.night.join("M45/output/stacked/M45_stacking.json")),
            len(&world.plan.join("stacked/IC1805_plan.json"))
                + len(&self.plan.join("output/stacked/M45_plan.json")),
        )
    }
}

fn new_form() -> NewForm {
    let world = world();
    let night = world.root.join("2026-11-19 · Col · dddddd");
    write(&night.join(NIGHT_IDENTITY_FILE), 10);
    let target = night.join("M45");
    write(&target.join(TARGET_IDENTITY_FILE), 10);
    // The person's: poses, the export of a processing software, a device's
    // image, and files that look like the stacking's in `input/`.
    write(&target.join("input/lights/Light_0001.fits"), 1_000);
    write(&target.join("input/processed/M45.tif"), 900);
    write(&target.join("input/processed/M45_integration.fit"), 1_100);
    write(&target.join("input/device/Stacked_M45.fit"), 1_200);
    symlink(
        &world.outside_frame,
        target.join("input/lights/Light_LINK.fits"),
    )
    .unwrap();
    // Produced: a master, a render and its record, the progression.
    produce(
        &target.join("output/stacked"),
        "M45_stacking.json",
        &[("M45_natural.tif", 3_000)],
        Some(("LP_30s_integration.fit", 4_000)),
    );
    write(&target.join("output/progression/milestone_01.jpg"), 60);
    // The person's note left in `output/stacked/`: not a produced extension.
    write(&target.join("output/stacked/notes.txt"), 7);
    let plan = world.root.join("M45 plan · eeeeee");
    write(&plan.join(PLAN_IDENTITY_FILE), 15);
    produce(
        &plan.join("output/stacked"),
        "M45_plan.json",
        &[("M45_plan.tif", 6_500)],
        None,
    );
    NewForm { world, night, plan }
}

#[test]
fn the_scan_reads_the_output_folders_of_the_new_form_beside_the_earlier_form() {
    let form = new_form();
    let scan = scan(&form.world.root, &form.world.data, &HashSet::new());
    let records = form.records();
    let masters = category(&scan, CategoryKind::Masters);
    // M31's master (earlier form) and M45's (new form); the file named like a
    // master in `input/processed/` is the person's.
    assert_eq!((masters.bytes, masters.count), (8_000, 2));
    let results = category(&scan, CategoryKind::NightResults);
    // Earlier form: 3 000 + 500 (M31) and 2 000 + 100 (M42); new form:
    // 3 000 (M45); each with its record.
    assert_eq!(results.bytes, 3_500 + 2_100 + 3_000 + records.0);
    assert_eq!(results.count, 3);
    let plans = category(&scan, CategoryKind::PlanRenders);
    assert_eq!((plans.bytes, plans.count), (6_000 + 6_500 + records.1, 2));
}

#[test]
fn cleaning_a_night_of_the_new_form_never_touches_its_input_folder() {
    let form = new_form();
    let all = [
        CleanKind::Masters,
        CleanKind::SentResults,
        CleanKind::UnsentResults,
        CleanKind::Temp,
    ];
    let outcome = clean(&form.world.root, &form.world.data, &HashSet::new(), &all).unwrap();
    assert!(outcome.failed.is_empty(), "{:?}", outcome.failed);
    let target = form.night.join("M45");
    for gone in [
        "output/stacked/LP_30s_integration.fit",
        "output/stacked/M45_natural.tif",
        "output/stacked/M45_stacking.json",
    ] {
        assert!(!target.join(gone).exists(), "{gone}");
    }
    assert!(!form.plan.join("output/stacked/M45_plan.tif").exists());
    for kept in [
        "input/lights/Light_0001.fits",
        "input/processed/M45.tif",
        "input/processed/M45_integration.fit",
        "input/device/Stacked_M45.fit",
        "output/stacked/notes.txt",
        "output/progression/milestone_01.jpg",
    ] {
        assert!(target.join(kept).is_file(), "{kept}");
    }
    assert!(
        fs::symlink_metadata(target.join("input/lights/Light_LINK.fits"))
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert!(form.world.outside_frame.is_file());
    // The earlier form is cleaned as before, its own files kept.
    assert!(
        !form
            .world
            .night_one
            .join("M31/stacked/M31_natural.tif")
            .exists()
    );
    assert!(form.world.night_one.join("M31/final/final.tif").is_file());
}

#[test]
fn an_output_folder_that_is_a_link_is_neither_read_nor_cleaned() {
    let form = new_form();
    let target = form.night.join("M45");
    // The person points `output/` (or `output/stacked/`) at a folder of theirs.
    let theirs = form.world.root.parent().unwrap().join("their-renders");
    write(&theirs.join("stacked/theirs_natural.tif"), 5_555);
    write(&theirs.join("stacked/theirs_integration.fit"), 4_444);
    fs::remove_dir_all(target.join("output")).unwrap();
    symlink(&theirs, target.join("output")).unwrap();
    let other = form.night.join("M46");
    write(&other.join(TARGET_IDENTITY_FILE), 10);
    fs::create_dir_all(other.join("output")).unwrap();
    symlink(theirs.join("stacked"), other.join("output/stacked")).unwrap();

    let scan = scan(&form.world.root, &form.world.data, &HashSet::new());
    // Only M31's master is left to measure.
    assert_eq!(category(&scan, CategoryKind::Masters).bytes, 4_000);
    let all = [
        CleanKind::Masters,
        CleanKind::SentResults,
        CleanKind::UnsentResults,
    ];
    clean(&form.world.root, &form.world.data, &HashSet::new(), &all).unwrap();
    assert!(theirs.join("stacked/theirs_natural.tif").is_file());
    assert!(theirs.join("stacked/theirs_integration.fit").is_file());
}

#[test]
fn a_target_of_both_forms_has_both_stacked_folders_measured_and_nothing_else() {
    let form = new_form();
    let target = form.night.join("M45");
    // The person copied an earlier night's results beside the new form.
    produce(
        &target.join("stacked"),
        "M45_old_stacking.json",
        &[("M45_old_natural.tif", 1_500)],
        None,
    );
    write(&target.join("lights/Light_old.fits"), 1_000);
    write(&target.join("final/M45_old.jpg"), 300);
    let scan = scan(&form.world.root, &form.world.data, &HashSet::new());
    let results = category(&scan, CategoryKind::NightResults);
    let old = len(&target.join("stacked/M45_old_stacking.json"));
    assert_eq!(
        results.bytes,
        3_500 + 2_100 + 3_000 + form.records().0 + 1_500 + old
    );
    clean(
        &form.world.root,
        &form.world.data,
        &HashSet::new(),
        &[CleanKind::UnsentResults],
    )
    .unwrap();
    assert!(!target.join("stacked/M45_old_natural.tif").exists());
    assert!(target.join("lights/Light_old.fits").is_file());
    assert!(target.join("final/M45_old.jpg").is_file());
}

#[test]
fn a_file_under_an_input_folder_is_never_deleted_even_when_asked_directly() {
    let form = new_form();
    let canonical = fs::canonicalize(&form.world.root).unwrap();
    let processed = form.night.join("M45/input/processed/M45_integration.fit");
    assert_eq!(
        remove_plain_file(&processed, &canonical),
        Err("inside_input")
    );
    let upper = form.night.join("M45/INPUT/processed/x.tif");
    write(&upper, 5);
    assert_eq!(remove_plain_file(&upper, &canonical), Err("inside_input"));
    assert!(processed.is_file() && upper.is_file());
    // A file of `output/stacked/` goes.
    let render = form.night.join("M45/output/stacked/M45_natural.tif");
    assert_eq!(remove_plain_file(&render, &canonical), Ok(3_000));
}

/* ------------------- What Astro Sync wrote, and nothing else ------------------- */

const EVERYTHING: [CleanKind; 4] = [
    CleanKind::Masters,
    CleanKind::SentResults,
    CleanKind::UnsentResults,
    CleanKind::Temp,
];

#[test]
fn an_image_the_person_saved_beside_the_stacked_one_is_never_a_result_nor_deleted() {
    let world = world();
    let stacked = world.night_one.join("M31/stacked");
    let sent = sent_files(&queue_with_sent(
        &world,
        &[&stacked.join("M31_natural.tif")],
    ));
    let before = scan(&world.root, &world.data, &sent);
    let theirs = [
        "M31_natural_retouche.png",
        "M31_natural.jpg",
        "mon image.jpeg",
        "M31.fit",
        "M31_integration.fit",
        "IRCUT_30s_field.fit",
        "M31_final.tif",
        "reglages.json",
        "brouillon_stacking.json",
        "telechargement.part",
    ];
    for name in theirs {
        write(&stacked.join(name), 250);
    }
    let plan_image = world.plan.join("stacked/IC1805_retouche.fits");
    write(&plan_image, 250);

    let after = scan(&world.root, &world.data, &sent);
    assert_eq!(after.categories, before.categories);
    assert_eq!(after.user_bytes, before.user_bytes + 11 * 250);

    clean(&world.root, &world.data, &sent, &EVERYTHING).unwrap();
    for name in theirs {
        assert!(stacked.join(name).is_file(), "{name}");
    }
    assert!(plan_image.is_file());
    assert!(!stacked.join("M31_natural.tif").exists());
}

#[test]
fn an_image_the_person_saved_over_the_stacked_one_is_theirs_even_of_the_same_size() {
    let world = world();
    let stacked = world.night_one.join("M31/stacked");
    let (tif, png) = (
        stacked.join("M31_natural.tif"),
        stacked.join("M31_natural.png"),
    );
    let sent = sent_files(&queue_with_sent(&world, &[&tif]));
    fs::write(&tif, vec![b'y'; 3_000]).unwrap();
    fs::write(&png, vec![b'y'; 800]).unwrap();
    // A copy that kept an old date does not pass for Astro Sync's either.
    let old = fs::metadata(stacked.join("M31_stacking.json"))
        .unwrap()
        .modified()
        .unwrap()
        - std::time::Duration::from_secs(3_600);
    for path in [&tif, &png] {
        fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(old)
            .unwrap();
    }
    let outcome = clean(&world.root, &world.data, &sent, &EVERYTHING).unwrap();
    assert!(outcome.failed.is_empty(), "{:?}", outcome.failed);
    assert!(!outcome.removed.contains(&tif));
    assert_eq!(fs::read(&tif).unwrap(), vec![b'y'; 3_000]);
    assert_eq!(fs::read(&png).unwrap(), vec![b'y'; 800]);
    // Its record still says what it was made from: it stays with it.
    assert!(stacked.join("M31_stacking.json").is_file());
    // Saved now, the date is enough to see it.
    fs::write(&tif, vec![b'z'; 3_000]).unwrap();
    touch_later(&tif);
    let after = scan(&world.root, &world.data, &sent);
    let nights = category(&after, CategoryKind::NightResults);
    assert_eq!((nights.sent_bytes, nights.sent_count), (0, 0));
}

#[test]
fn a_result_made_again_under_the_name_of_a_sent_one_is_not_sent() {
    let world = world();
    let stacked = world.night_one.join("M31/stacked");
    let tif = stacked.join("M31_natural.tif");
    let sent = sent_files(&queue_with_sent(&world, &[&tif]));
    clean(&world.root, &world.data, &sent, &[CleanKind::SentResults]).unwrap();
    assert!(!tif.exists());

    // The same night stacked again with other settings: the name is free, the
    // image is another one.
    produce(
        &stacked,
        "M31_stacking.json",
        &[("M31_natural.tif", 3_100), ("M31_natural.png", 510)],
        Some(("IRCUT_30s_integration.fit", 4_000)),
    );
    let again = scan(&world.root, &world.data, &sent);
    let nights = category(&again, CategoryKind::NightResults);
    assert_eq!((nights.sent_bytes, nights.sent_count), (0, 0));
    assert_eq!(nights.unsent_count, 2);

    let outcome = clean(&world.root, &world.data, &sent, &[CleanKind::SentResults]).unwrap();
    assert_eq!(outcome.freed_bytes, 0);
    assert!(tif.is_file());

    // The same bytes elsewhere than the path they were sent from are sent.
    let moved = world.root.join("2026-10-07 · renamed · aaaaaa");
    fs::rename(&world.night_one, &moved).unwrap();
    let path = moved.join("M31/stacked/M31_natural.tif");
    let queue = queue_with_sent(&world, &[&path]);
    fs::rename(&moved, &world.night_one).unwrap();
    let scan = scan(&world.root, &world.data, &sent_files(&queue));
    assert_eq!(category(&scan, CategoryKind::NightResults).sent_count, 1);
}

#[test]
fn a_record_that_cannot_be_read_or_names_another_folder_leaves_every_file() {
    let world = world();
    let stacked = world.night_two.join("M42/stacked");
    fs::write(stacked.join("M42_stacking.json"), "{ \"outputs\": [").unwrap();
    // A record that names a file outside `stacked/`.
    let light = world.night_two.join("M42/lights/Light_0001.fits");
    let named = serde_json::json!({ "outputs": [
        { "file": "../lights/Light_0001.fits", "bytes": 1_000, "sha256": digest(&light) },
        { "file": light, "bytes": 1_000, "sha256": digest(&light) },
    ] });
    fs::write(stacked.join("faux_stacking.json"), named.to_string()).unwrap();
    clean(&world.root, &world.data, &HashSet::new(), &EVERYTHING).unwrap();
    for kept in [
        "stacked/M42_natural.tif",
        "stacked/M42_natural.png",
        "stacked/M42_stacking.json",
        "lights/Light_0001.fits",
    ] {
        assert!(world.night_two.join("M42").join(kept).is_file(), "{kept}");
    }
}

/// The record of the master of the whole field, as the stacking writes it;
/// `known`: with its size and its digest.
fn field_record(stacked: &Path, name: &str, known: bool) {
    let file = format!("{name}_field.fit");
    let mut record = serde_json::json!({ "format": 1, "fingerprint": "ab", "recipe": [] });
    if known {
        let path = stacked.join(&file);
        record["field"] =
            serde_json::json!({ "file": file, "bytes": len(&path), "sha256": digest(&path) });
    }
    fs::write(
        stacked.join(format!("{name}_field.json")),
        record.to_string(),
    )
    .unwrap();
}

/// The picture `name` of the plan in the record `IC1805_plan.json`; `known`:
/// with its size and its digest.
fn picture_of_the_plan(plan: &Path, name: &str, known: bool) {
    let path = plan.join("IC1805_plan.json");
    let mut record: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    record["preview"] = name.into();
    if known {
        let picture = plan.join(name);
        record["previewFile"] =
            serde_json::json!({ "file": name, "bytes": len(&picture), "sha256": digest(&picture) });
    }
    fs::write(path, record.to_string()).unwrap();
}

/// `path` copied by a file manager: the file keeps the date it had, long
/// before the record beside it.
fn copied_with_an_old_date(path: &Path, bytes: &[u8]) {
    fs::write(path, bytes).unwrap();
    let old = SystemTime::now() - std::time::Duration::from_secs(86_400);
    let file = fs::File::options().write(true).open(path).unwrap();
    file.set_modified(old).unwrap();
}

#[test]
fn the_field_the_picture_of_a_plan_and_half_a_master_go_beside_their_own_record() {
    let world = world();
    let stacked = world.night_one.join("M31/stacked");
    write(&stacked.join("M31_field.fit"), 900);
    field_record(&stacked, "M31", true);
    write(&stacked.join(".IRCUT_30s_integration.fit.part"), 90);
    let plan = world.plan.join("stacked");
    write(&plan.join("IC1805_plan.preview.png"), 80);
    picture_of_the_plan(&plan, "IC1805_plan.preview.png", true);
    // Written again since by another program: no longer known.
    write(&stacked.join("M32_field.fit"), 700);
    field_record(&stacked, "M32", true);
    fs::write(stacked.join("M32_field.fit"), vec![b'y'; 700]).unwrap();
    touch_later(&stacked.join("M32_field.fit"));

    clean(&world.root, &world.data, &HashSet::new(), &EVERYTHING).unwrap();
    for gone in [
        "M31_field.fit",
        "M31_field.json",
        ".IRCUT_30s_integration.fit.part",
    ] {
        assert!(!stacked.join(gone).exists(), "{gone}");
    }
    assert!(!plan.join("IC1805_plan.preview.png").exists());
    assert!(stacked.join("M32_field.fit").is_file());
    assert!(stacked.join("M32_field.json").is_file());
}

#[test]
fn a_file_copied_with_an_old_date_over_the_field_or_the_picture_of_a_plan_is_the_persons() {
    for (known, same_size) in [(true, true), (true, false), (false, true)] {
        let world = world();
        let stacked = world.night_one.join("M31/stacked");
        let field = stacked.join("M31_field.fit");
        write(&field, 900);
        field_record(&stacked, "M31", known);
        let plan = world.plan.join("stacked");
        let picture = plan.join("IC1805_plan.preview.png");
        write(&picture, 80);
        picture_of_the_plan(&plan, "IC1805_plan.preview.png", known);
        let theirs = |bytes: usize| vec![b'y'; if same_size { bytes } else { bytes + 1 }];
        copied_with_an_old_date(&field, &theirs(900));
        copied_with_an_old_date(&picture, &theirs(80));

        let outcome = clean(&world.root, &world.data, &HashSet::new(), &EVERYTHING).unwrap();
        assert!(outcome.failed.is_empty(), "{:?}", outcome.failed);
        assert_eq!(
            fs::read(&field).unwrap(),
            theirs(900),
            "{known} {same_size}"
        );
        assert_eq!(
            fs::read(&picture).unwrap(),
            theirs(80),
            "{known} {same_size}"
        );
        for record in [
            stacked.join("M31_field.json"),
            plan.join("IC1805_plan.json"),
        ] {
            assert!(record.is_file(), "{}", record.display());
        }
    }
}

#[test]
fn the_field_and_the_picture_of_a_record_of_before_are_neither_counted_nor_deleted() {
    let world = world();
    let before = scan(&world.root, &world.data, &HashSet::new());
    let stacked = world.night_one.join("M31/stacked");
    write(&stacked.join("M31_field.fit"), 900);
    field_record(&stacked, "M31", false);
    let plan = world.plan.join("stacked");
    write(&plan.join("IC1805_plan.preview.png"), 80);
    picture_of_the_plan(&plan, "IC1805_plan.preview.png", false);

    let after = scan(&world.root, &world.data, &HashSet::new());
    assert_eq!(
        category(&after, CategoryKind::Masters),
        category(&before, CategoryKind::Masters),
        "never ticked with the masters"
    );
    assert_eq!(after.user_bytes, before.user_bytes + 900 + 80);
    clean(&world.root, &world.data, &HashSet::new(), &EVERYTHING).unwrap();
    assert!(stacked.join("M31_field.fit").is_file());
    assert!(plan.join("IC1805_plan.preview.png").is_file());
}

/* ------------------------- What the space holds now ------------------------- */

#[test]
fn a_night_counts_as_sent_only_once_every_image_of_it_is() {
    let world = world();
    let stacked = world.night_one.join("M31/stacked");
    produce(
        &stacked,
        "M31_stacking.json",
        &[("M31_natural.tif", 3_000), ("M31_polished.tif", 3_200)],
        Some(("IRCUT_30s_integration.fit", 4_000)),
    );
    let [one, two] = ["M31_natural.tif", "M31_polished.tif"].map(|name| stacked.join(name));
    for only in [&one, &two] {
        let sent = HashSet::from([digest(only)]);
        let found = scan(&world.root, &world.data, &sent);
        let nights = category(&found, CategoryKind::NightResults);
        assert_eq!((nights.sent_bytes, nights.sent_count), (0, 0));
        assert_eq!(nights.unsent_count, 2);
        clean(&world.root, &world.data, &sent, &[CleanKind::SentResults]).unwrap();
        assert!(one.is_file() && two.is_file());
    }
    let sent = HashSet::from([digest(&one), digest(&two)]);
    let found = scan(&world.root, &world.data, &sent);
    assert_eq!(category(&found, CategoryKind::NightResults).sent_count, 1);
}

/// A space that holds `held`, or does not answer; every question is kept. The
/// capture of an image is named by its digest; `trashed` are those of a session
/// in the trash, `unreachable` those whose capture cannot be asked for.
struct Space {
    held: Option<Vec<String>>,
    trashed: Vec<String>,
    unreachable: Vec<String>,
    asked: std::rc::Rc<std::cell::RefCell<Vec<serde_json::Value>>>,
}

impl PrecheckTransport for Space {
    fn space_storage(
        &self,
        _: &str,
        _: &str,
    ) -> Result<crate::precheck::SpaceStorage, GuiBridgeError> {
        unreachable!("only the images are asked about")
    }

    fn check_upload(
        &self,
        portal: &str,
        token: &str,
        metadata: &UploadMetadata,
    ) -> Result<UploadCheck, GuiBridgeError> {
        assert_eq!((portal, token), ("https://portal.example", "token"));
        self.asked
            .borrow_mut()
            .push(serde_json::to_value(metadata).unwrap());
        let held = self.held.as_ref().ok_or(GuiBridgeError::Refused {
            code: "capture_storage_unavailable".into(),
            message: "no answer".into(),
        })?;
        let storage = serde_json::json!({
            "usedBytes": 0, "quotaBytes": 0, "maxFileBytes": 0, "captureCount": 0,
            "captureCountLimit": 0, "variantLimit": 0,
        });
        let answer = if held.contains(&metadata.sha256) {
            serde_json::json!({
                "result": "present", "captureId": metadata.sha256, "imageId": "i", "main": true,
                "storage": storage,
            })
        } else {
            serde_json::json!({ "result": "accepted", "adds": "capture", "storage": storage })
        };
        Ok(serde_json::from_value(answer).unwrap())
    }
}

impl HeldTransport for Space {
    fn capture_shown(&self, _: &str, _: &str, capture_id: &str) -> Result<bool, GuiBridgeError> {
        if self.unreachable.iter().any(|one| one == capture_id) {
            return Err(GuiBridgeError::Transport("no network".into()));
        }
        Ok(!self.trashed.iter().any(|one| one == capture_id))
    }
}

#[test]
fn only_the_images_the_space_holds_now_count_as_sent() {
    let world = world();
    let [one, two] = [
        world.night_one.join("M31/stacked/M31_natural.tif"),
        world.night_two.join("M42/stacked/M42_natural.tif"),
    ];
    // Both left from here; the second was deleted online since.
    let sent = sent_files(&queue_with_sent(&world, &[&one, &two]));
    let asked = std::rc::Rc::default();
    let held = held_online(&world.root, &world.data, &sent, || {
        let space = Space {
            held: Some(vec![digest(&one)]),
            trashed: Vec::new(),
            unreachable: Vec::new(),
            asked: std::rc::Rc::clone(&asked),
        };
        Ok::<_, GuiBridgeError>((space, "https://portal.example".into(), "token".into()))
    })
    .unwrap();
    assert_eq!(held, HashSet::from([digest(&one)]));
    // Asked by their bytes, never by a name nor a place.
    let mut asked = asked.borrow().clone();
    asked.sort_by_key(|question| question["byteSize"].as_u64());
    assert_eq!(
        asked,
        [
            serde_json::json!({ "originalName": "image.tif", "sha256": digest(&two), "byteSize": 2_000 }),
            serde_json::json!({ "originalName": "image.tif", "sha256": digest(&one), "byteSize": 3_000 }),
        ]
    );
    let found = scan(&world.root, &world.data, &held);
    let nights = category(&found, CategoryKind::NightResults);
    assert_eq!((nights.sent_count, nights.unsent_count), (1, 1));
    clean(&world.root, &world.data, &held, &[CleanKind::SentResults]).unwrap();
    assert!(!one.exists());
    assert!(two.is_file());
}

#[test]
fn a_space_that_does_not_answer_holds_nothing_and_none_is_asked_for_nothing() {
    let world = world();
    let one = world.night_one.join("M31/stacked/M31_natural.tif");
    let sent = sent_files(&queue_with_sent(&world, &[&one]));
    let silent = held_online(&world.root, &world.data, &sent, || {
        let space = Space {
            held: None,
            trashed: Vec::new(),
            unreachable: Vec::new(),
            asked: std::rc::Rc::default(),
        };
        Ok::<_, GuiBridgeError>((space, "https://portal.example".into(), "token".into()))
    });
    assert!(silent.is_err());
    let nothing: Result<_, GuiBridgeError> =
        held_online::<Space, _>(&world.root, &world.data, &HashSet::new(), || {
            panic!("no image was sent from here")
        });
    assert_eq!(nothing.unwrap(), HashSet::new());
}

/// `uploads/check` still says « present » for the image of a session in the
/// trash: the space no longer shows its capture, so it is not « sent ».
#[test]
fn an_image_whose_session_is_in_the_trash_is_not_sent() {
    let world = world();
    let [one, two] = [
        world.night_one.join("M31/stacked/M31_natural.tif"),
        world.night_two.join("M42/stacked/M42_natural.tif"),
    ];
    let sent = sent_files(&queue_with_sent(&world, &[&one, &two]));
    let ask = |unreachable: Vec<String>| {
        held_online(&world.root, &world.data, &sent, || {
            let space = Space {
                held: Some(vec![digest(&one), digest(&two)]),
                trashed: vec![digest(&two)],
                unreachable,
                asked: std::rc::Rc::default(),
            };
            Ok::<_, GuiBridgeError>((space, "https://portal.example".into(), "token".into()))
        })
    };
    let held = ask(Vec::new()).unwrap();
    assert_eq!(held, HashSet::from([digest(&one)]));
    clean(&world.root, &world.data, &held, &[CleanKind::SentResults]).unwrap();
    assert!(!one.exists());
    assert!(two.is_file());
    // Without an answer about one capture, nothing is said held.
    write(&one, 3_000);
    assert!(ask(vec![digest(&one)]).is_err());
}

/// A service on this machine that answers `status` and `body` once.
fn answers_once(status: &str, body: &str) -> String {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let answer = format!(
        "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    );
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = [0; 4096];
        let _ = stream.read(&mut request);
        stream.write_all(answer.as_bytes()).unwrap();
    });
    url
}

#[test]
fn only_capture_not_found_says_a_capture_is_gone() {
    let service = HttpPortalGuiTransport::new().unwrap();
    let shown = |status: &str, body: &str| {
        service.capture_shown(&answers_once(status, body), "token", "c1")
    };
    assert!(shown("200 OK", r#"{"capture":{"id":"c1"}}"#).unwrap());
    let gone = r#"{"error":{"code":"capture_not_found","message":"Capture not found."}}"#;
    assert!(!shown("404 Not Found", gone).unwrap());
    let other = r#"{"error":{"code":"forbidden","message":"no"}}"#;
    assert!(shown("403 Forbidden", other).is_err());
    assert!(shown("200 OK", "{}").is_err());
}

#[test]
fn what_another_space_received_is_not_sent_to_this_one() {
    let world = world();
    let one = world.night_one.join("M31/stacked/M31_natural.tif");
    let first = queue_with_sent(&world, &[]).for_space(Some("space-a".into()));
    first
        .enqueue_results(&[ResultFile {
            path: one.clone(),
            sha256: digest(&one),
            size: len(&one),
            kind: ResultKind::Stacked,
            target: EntryTarget::default(),
        }])
        .unwrap();
    first.mark_completed(&digest(&one), "capture").unwrap();
    assert_eq!(sent_files(&first), HashSet::from([digest(&one)]));
    let second = first.for_space(Some("space-b".into()));
    assert_eq!(sent_files(&second), HashSet::new());
}

/* ------------------- What the poses and the records still say ------------------ */

#[test]
fn the_masters_are_said_to_be_made_again_only_while_every_pose_can_be_read() {
    let world = world();
    let record = world.night_one.join("M31/stacked/M31_stacking.json");
    let lights = world.night_one.join("M31/lights");
    let rebuildable = || scan(&world.root, &world.data, &HashSet::new()).masters_rebuildable;

    // A record that does not say how many poses it stacked proves nothing.
    assert!(!rebuildable());
    // A copied frame, a linked one, one in a linked folder: three.
    says_poses(&record, 3);
    assert!(rebuildable());
    // More were stacked than there are left.
    says_poses(&record, 4);
    assert!(!rebuildable());

    // Fewer were stacked, but a link leads nowhere: the disk it was on is out.
    says_poses(&record, 2);
    assert!(rebuildable());
    let away = world.outside_frame.with_extension("away");
    fs::rename(&world.outside_frame, &away).unwrap();
    assert!(!rebuildable());
    fs::rename(&away, &world.outside_frame).unwrap();
    assert!(rebuildable());

    // The raws were deleted once stacked: the master is the last trace.
    fs::remove_dir_all(&lights).unwrap();
    assert!(!rebuildable());
    // No master: there is nothing to make again.
    fs::remove_file(
        world
            .night_one
            .join("M31/stacked/IRCUT_30s_integration.fit"),
    )
    .unwrap();
    assert!(rebuildable());
}

#[test]
fn every_filter_of_a_target_and_the_whole_field_count_their_own_poses() {
    let world = world();
    let stacked = world.night_one.join("M31/stacked");
    says_poses(&stacked.join("M31_stacking.json"), 2);
    produce(
        &stacked,
        "M31_Ha_stacking.json",
        &[("M31_Ha_natural.tif", 300)],
        Some(("Ha_30s_integration.fit", 400)),
    );
    let rebuildable = || scan(&world.root, &world.data, &HashSet::new()).masters_rebuildable;
    says_poses(&stacked.join("M31_Ha_stacking.json"), 2);
    assert!(!rebuildable(), "2 + 2 poses stacked, 3 there");
    says_poses(&stacked.join("M31_Ha_stacking.json"), 1);
    assert!(rebuildable());
    // The master of the whole field comes from the same stacking.
    write(&stacked.join("M31_field.fit"), 700);
    field_record(&stacked, "M31", true);
    assert!(rebuildable());
}

#[test]
fn an_image_its_record_names_gone_or_changed_makes_the_folder_not_sent() {
    let world = world();
    let stacked = world.night_one.join("M31/stacked");
    produce(
        &stacked,
        "M31_stacking.json",
        &[("M31_natural.tif", 3_000), ("M31_soft.tif", 3_100)],
        None,
    );
    let both = [
        stacked.join("M31_natural.tif"),
        stacked.join("M31_soft.tif"),
    ];
    let sent = sent_files(&queue_with_sent(&world, &[&both[0], &both[1]]));
    let night = || {
        let scan = scan(&world.root, &world.data, &sent);
        let nights = category(&scan, CategoryKind::NightResults).clone();
        (nights.sent_count, nights.unsent_count)
    };
    assert_eq!(night(), (1, 1));

    // Saved over by the person.
    let written = fs::read(&both[1]).unwrap();
    fs::write(&both[1], vec![b'y'; 3_100]).unwrap();
    touch_later(&both[1]);
    assert_eq!(night(), (0, 2));
    fs::write(&both[1], written).unwrap();
    assert_eq!(night(), (1, 1));

    // Moved away.
    fs::remove_file(&both[1]).unwrap();
    assert_eq!(night(), (0, 2));
    clean(&world.root, &world.data, &sent, &[CleanKind::SentResults]).unwrap();
    assert!(both[0].is_file());
}

#[test]
fn a_folder_that_changed_since_it_was_measured_is_kept_and_said() {
    let world = world();
    let tif = world.night_one.join("M31/stacked/M31_natural.tif");
    let sent = sent_files(&queue_with_sent(&world, &[&tif]));
    let none = HashSet::new();
    let both = [CleanKind::SentResults, CleanKind::UnsentResults];
    let kept = |held: &HashSet<String>, measured: &[MeasuredFolder], kinds: &[CleanKind]| {
        let outcome = super::clean(&world.root, &world.data, held, measured, kinds).unwrap();
        assert!(tif.is_file());
        assert!(!outcome.removed.contains(&tif));
        outcome
            .failed
            .iter()
            .any(|failure| failure.path == tif && failure.code == "changed_since")
    };

    // Counted as sent, then the space no longer holds it.
    let as_sent = scan(&world.root, &world.data, &sent).measured;
    assert!(kept(&none, &as_sent, &[CleanKind::SentResults]));
    assert!(kept(&none, &as_sent, &both));
    // Night two did not change: it went with the box the person ticked.
    assert!(!world.night_two.join("M42/stacked/M42_natural.tif").exists());

    // Counted as not sent, then sent.
    let as_unsent = scan(&world.root, &world.data, &none).measured;
    assert!(kept(&sent, &as_unsent, &both));

    // Another image under the same name, or a folder the scan did not read.
    let mut other = as_sent.clone();
    for folder in &mut other {
        folder.images = vec!["0".repeat(64)];
    }
    assert!(kept(&sent, &other, &[CleanKind::SentResults]));
    assert!(kept(&sent, &[], &[CleanKind::SentResults]));

    // As it was measured: it goes.
    super::clean(&world.root, &world.data, &sent, &as_sent, &both).unwrap();
    assert!(!tif.exists());
}

#[test]
fn masters_whose_poses_went_away_since_the_scan_are_kept() {
    let world = world();
    let stacked = world.night_one.join("M31/stacked");
    let master = stacked.join("IRCUT_30s_integration.fit");
    says_poses(&stacked.join("M31_stacking.json"), 3);
    let none = HashSet::new();
    let measured = scan(&world.root, &world.data, &none).measured;
    fs::remove_file(&world.outside_frame).unwrap();
    let outcome = super::clean(
        &world.root,
        &world.data,
        &none,
        &measured,
        &[CleanKind::Masters],
    )
    .unwrap();
    assert!(master.is_file());
    assert_eq!(outcome.failed[0].code, "changed_since");

    // The person ticks them knowing the poses are gone: their choice.
    clean(&world.root, &world.data, &none, &[CleanKind::Masters]).unwrap();
    assert!(!master.exists());
}
