//! Every request the real `astro-sync` binary sends to the service says which
//! version of Astro Sync sent it (`X-PlanAstro-Client:
//! astro-sync-<platform>/<version>...`): the service answers the move of its
//! address only to the versions that follow it.

#[path = "../../astro-sync-core/tests/support/fake_service.rs"]
mod fake_service;

use std::process::Command;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use fake_service::{FakeService, UploadModel, Wake, error_reply};

#[test]
fn every_request_of_the_command_line_announces_its_version() {
    let model = Arc::new(UploadModel::default());
    let app_model = Arc::clone(&model);
    let service = FakeService::start(Wake::Instant, move |request| {
        app_model
            .reply(request, 100)
            .unwrap_or_else(|| error_reply(404, "not_found", "no such route"))
    });

    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "astro-sync-cli-identity-{}-{nanos}",
        std::process::id()
    ));
    let folder = dir.join("night");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("frame.tif"), vec![5_u8; 250]).unwrap();
    let token = dir.join("token.txt");
    std::fs::write(&token, "fake-token").unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_astro-sync"))
        .arg("upload")
        .arg("--queue")
        .arg(dir.join("queue.sqlite"))
        .arg("--portal")
        .arg(service.base_url())
        .arg("--token")
        .arg(&token)
        .arg("--folder")
        .arg(&folder)
        .arg("--json")
        .output()
        .expect("run the astro-sync binary");
    let _ = std::fs::remove_dir_all(&dir);

    assert!(output.status.success(), "{output:?}");
    assert_eq!(model.captures_created(), 1);
    let expected = format!(
        "astro-sync-{}/{}",
        astro_sync_core::space::current_platform(),
        env!("CARGO_PKG_VERSION")
    );
    let requests = service.requests();
    // Create, three chunks, finalize at the least.
    assert!(requests.len() >= 5, "{}", requests.len());
    for request in &requests {
        let value = request.header("x-planastro-client").unwrap_or_default();
        assert!(
            value.starts_with(&expected),
            "{} {}: {value:?}",
            request.method,
            request.path
        );
    }
}
