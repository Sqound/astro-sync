//! Our service moves to another of its addresses (`portal.planastro.space`
//! answers `301` to `portal.omnastro.space`): every request of Astro Sync
//! follows it with its token, its body and its method, and after a permanent
//! move the address saved on the computer follows too, without losing the
//! sign-in. Any other origin keeps the rule of `portal_redirect`.
//!
//! Local fake servers only. The compiled list holds `https` hosts that no
//! test can reach, so each test registers two loopback origins of its own as
//! one service (`known_service::trust_loopback_for_tests`): the old address
//! on `127.0.0.1`, the new one, in force, on `localhost` (another host,
//! another port).
//!
//! The process remembers a move it saw succeed (`portal_redirect`): every
//! test uses servers of its own, on ports of their own, so what one test
//! taught the process never sends another test's request elsewhere.
//! The matching of the compiled list itself is tested in `known_service`.

#[path = "support/fake_service.rs"]
mod fake_service;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use astro_sync_core::gui_bridge::{
    self, GuiBridgeError, GuiSettings, HttpPortalGuiTransport, PortalGuiTransport,
};
use astro_sync_core::known_service;
use astro_sync_core::portal_redirect::ServiceMove;
use astro_sync_core::service_wait::{
    HttpAnswer, HttpFailure, PatientHttp, RequestFactory, WaitHooks, WakePolicy,
};
use astro_sync_core::space::{
    self, AccountTokens, DeviceIdentity, RegisteredDevice, SpaceClient, SpaceFiles, SpaceInfo,
    SpaceLink, SpaceRecord,
};
use astro_sync_core::uploader::{HttpUploadTransport, PutOutcome, UploadTransport};
use fake_service::{FakeService, Recorded, Reply, Wake};

fn policy() -> WakePolicy {
    WakePolicy {
        total_budget: Duration::from_millis(3_000),
        attempt_timeout: Duration::from_millis(1_000),
        write_timeout: Duration::from_millis(1_000),
        chunk_timeout: Duration::from_millis(1_000),
        retry_pause: Duration::from_millis(40),
        notice_after: Duration::from_millis(500),
        connect_timeout: Duration::from_millis(500),
    }
}

fn redirect(status: u16, to: &str) -> Reply {
    Reply::JsonWith(
        status,
        vec![("Location".to_string(), to.to_string())],
        String::new(),
    )
}

fn ok() -> Reply {
    Reply::Json(200, "{}".to_string())
}

/// The new address of the service, and the old one answering `status` to
/// it on every request (same path). Both registered as one service.
struct Moved {
    new: FakeService,
    old: FakeService,
}

impl Moved {
    fn start(status: u16, new: impl Fn(&Recorded) -> Reply + Send + Sync + 'static) -> Self {
        let new = FakeService::start(Wake::Instant, new);
        let new_base = new_origin(&new);
        let old = FakeService::start(Wake::Instant, move |request: &Recorded| {
            redirect(status, &format!("{new_base}{}", request.path))
        });
        known_service::trust_loopback_for_tests(&[&new_origin(&new)], &[&old.base_url()]).unwrap();
        Self { new, old }
    }

    fn old_url(&self, path: &str) -> String {
        format!("{}{path}", self.old.base_url())
    }

    fn new_base(&self) -> String {
        new_origin(&self.new)
    }
}

/// `localhost` rather than `127.0.0.1`: another host as well as another port.
fn new_origin(service: &FakeService) -> String {
    format!("http://localhost:{}", service.port())
}

/// The moves a client reported.
#[derive(Clone, Default)]
struct Seen(Arc<Mutex<Vec<ServiceMove>>>);

impl Seen {
    fn hooks(&self) -> WaitHooks {
        let seen = self.clone();
        WaitHooks::silent()
            .with_service_moves(move |moved| seen.0.lock().unwrap().push(moved.clone()))
    }

    fn moves(&self) -> Vec<ServiceMove> {
        self.0.lock().unwrap().clone()
    }
}

fn http(hooks: WaitHooks) -> PatientHttp {
    PatientHttp::new(policy(), hooks).unwrap()
}

fn send(
    client: &PatientHttp,
    method: reqwest::Method,
    url: &str,
    token: Option<&str>,
    body: Option<&'static str>,
) -> Result<HttpAnswer, HttpFailure> {
    let (url, token) = (url.to_string(), token.map(str::to_string));
    let build: RequestFactory = Arc::new(move |client| {
        let mut request = client.request(method.clone(), url.clone());
        if let Some(body) = body {
            request = request
                .header("Content-Type", "application/json")
                .body(body);
        }
        match &token {
            Some(token) => request.bearer_auth(token),
            None => request,
        }
    });
    client.send_safe(Duration::from_secs(1), &build)
}

fn has_identity(request: &Recorded) -> bool {
    request.header("accept-language").is_some() && request.header("x-planastro-client").is_some()
}

#[test]
fn a_write_with_a_token_follows_our_service_with_its_method_and_body() {
    for status in [307, 308] {
        for method in [
            reqwest::Method::POST,
            reqwest::Method::PUT,
            reqwest::Method::PATCH,
        ] {
            let moved = Moved::start(status, |_: &Recorded| ok());
            let answer = send(
                &http(WaitHooks::silent()),
                method.clone(),
                &moved.old_url("/api/v1/uploads"),
                Some("tok"),
                Some(r#"{"a":1}"#),
            )
            .unwrap();
            assert_eq!(answer.status, 200, "{status} {method}");
            let reached = moved.new.requests();
            assert_eq!(reached.len(), 1, "{status} {method}");
            assert_eq!(reached[0].method, method.as_str());
            assert_eq!(reached[0].path, "/api/v1/uploads");
            assert_eq!(reached[0].body, br#"{"a":1}"#);
            assert_eq!(reached[0].header("authorization"), Some("Bearer tok"));
            assert!(has_identity(&reached[0]), "{:?}", reached[0].headers);
        }
    }
}

#[test]
fn a_post_answered_301_by_our_service_stays_a_post_and_a_302_follows_the_usage() {
    let moved = Moved::start(301, |_: &Recorded| ok());
    let answer = send(
        &http(WaitHooks::silent()),
        reqwest::Method::POST,
        &moved.old_url("/api/v1/sign-in/verify"),
        None,
        Some(r#"{"code":"730418"}"#),
    )
    .unwrap();
    assert_eq!(answer.status, 200);
    let reached = moved.new.requests();
    assert_eq!(reached[0].method, "POST");
    assert_eq!(reached[0].body, br#"{"code":"730418"}"#);

    let moved = Moved::start(302, |_: &Recorded| ok());
    send(
        &http(WaitHooks::silent()),
        reqwest::Method::POST,
        &moved.old_url("/x"),
        Some("tok"),
        Some(r#"{"a":1}"#),
    )
    .unwrap();
    let reached = moved.new.requests();
    assert_eq!(reached[0].method, "GET");
    assert!(reached[0].body.is_empty());
    assert_eq!(reached[0].header("authorization"), Some("Bearer tok"));
}

#[test]
fn a_read_with_a_token_follows_301_and_302_of_our_service() {
    for status in [301, 302] {
        let moved = Moved::start(status, |_: &Recorded| ok());
        let answer = send(
            &http(WaitHooks::silent()),
            reqwest::Method::GET,
            &moved.old_url("/api/v1/sessions"),
            Some("tok"),
            None,
        )
        .unwrap();
        assert_eq!(answer.status, 200, "{status}");
        assert_eq!(
            moved.new.requests()[0].header("authorization"),
            Some("Bearer tok")
        );
    }
}

#[test]
fn our_service_never_hands_a_token_on_to_another_origin() {
    // The new address of the service redirects again, to an origin that is
    // not ours: the token stops there.
    let outsider = FakeService::start(Wake::Instant, |_: &Recorded| ok());
    let outside = format!("http://localhost:{}/x", outsider.port());
    let moved = Moved::start(307, move |_: &Recorded| redirect(307, &outside));
    let answer = send(
        &http(WaitHooks::silent()),
        reqwest::Method::POST,
        &moved.old_url("/x"),
        Some("tok"),
        Some("{}"),
    )
    .unwrap();
    assert_eq!(answer.status, 307);
    assert_eq!(moved.new.requests().len(), 1);
    assert!(outsider.requests().is_empty());
}

#[test]
fn two_parts_of_our_service_are_not_one_service() {
    // Two registered services (the portal and its staging copy, say): a
    // token of one never goes to the other.
    let staging = FakeService::start(Wake::Instant, |_: &Recorded| ok());
    let staging_base = new_origin(&staging);
    known_service::trust_loopback_for_tests(&[&staging_base], &[]).unwrap();
    let target = format!("{staging_base}/x");
    let portal = FakeService::start(Wake::Instant, move |_: &Recorded| redirect(307, &target));
    known_service::trust_loopback_for_tests(&[&portal.base_url(), "http://localhost:1"], &[])
        .unwrap();
    let answer = send(
        &http(WaitHooks::silent()),
        reqwest::Method::GET,
        &format!("{}/x", portal.base_url()),
        Some("tok"),
        None,
    )
    .unwrap();
    assert_eq!(answer.status, 307);
    assert!(staging.requests().is_empty());
}

#[test]
fn a_loop_between_two_addresses_of_our_service_is_stopped() {
    // Both ends are the same service and send the request back to each
    // other forever.
    let back = Arc::new(Mutex::new(String::new()));
    let back_in = Arc::clone(&back);
    let old = FakeService::start(Wake::Instant, move |request: &Recorded| {
        redirect(308, &format!("{}{}", back_in.lock().unwrap(), request.path))
    });
    let old_base = old.base_url();
    let forth = FakeService::start(Wake::Instant, move |request: &Recorded| {
        redirect(308, &format!("{old_base}{}", request.path))
    });
    *back.lock().unwrap() = new_origin(&forth);
    known_service::trust_loopback_for_tests(&[&new_origin(&forth)], &[&old.base_url()]).unwrap();
    let error = send(
        &http(WaitHooks::silent()),
        reqwest::Method::POST,
        &format!("{}/x", old.base_url()),
        Some("tok"),
        Some("{}"),
    )
    .unwrap_err();
    assert!(format!("{error:?}").contains("loop"), "{error:?}");
    assert_eq!(old.requests().len(), 1, "stopped before going round again");
    assert_eq!(forth.requests().len(), 1);
}

#[test]
fn a_permanent_move_is_reported_once_the_answer_is_a_success() {
    for (status, reported) in [(301, true), (308, true), (302, false), (307, false)] {
        let moved = Moved::start(status, |_: &Recorded| ok());
        let seen = Seen::default();
        send(
            &http(seen.hooks()),
            reqwest::Method::GET,
            &moved.old_url("/api/v1/service"),
            None,
            None,
        )
        .unwrap();
        let expected = reported.then(|| ServiceMove {
            from: moved.old.base_url(),
            to: moved.new_base(),
        });
        assert_eq!(seen.moves().first().cloned(), expected, "{status}");
        assert!(seen.moves().len() <= 1);
    }
}

#[test]
fn no_move_is_reported_for_a_failure_another_path_or_another_origin() {
    // The new address answers with an error.
    let moved = Moved::start(301, |_: &Recorded| Reply::Json(404, "{}".to_string()));
    let seen = Seen::default();
    let answer = send(
        &http(seen.hooks()),
        reqwest::Method::GET,
        &moved.old_url("/x"),
        Some("tok"),
        None,
    )
    .unwrap();
    assert_eq!(answer.status, 404);
    assert!(seen.moves().is_empty());

    // The old address sends every request to the home page of the new one.
    let new = FakeService::start(Wake::Instant, |_: &Recorded| ok());
    let home = format!("{}/", new_origin(&new));
    let old = FakeService::start(Wake::Instant, move |_: &Recorded| redirect(301, &home));
    known_service::trust_loopback_for_tests(&[&new_origin(&new)], &[&old.base_url()]).unwrap();
    let seen = Seen::default();
    send(
        &http(seen.hooks()),
        reqwest::Method::GET,
        &format!("{}/api/v1/service", old.base_url()),
        None,
        None,
    )
    .unwrap();
    assert!(seen.moves().is_empty());

    // An origin that is not ours.
    let outsider = FakeService::start(Wake::Instant, |_: &Recorded| ok());
    let target = format!("http://localhost:{}/x", outsider.port());
    let portal = FakeService::start(Wake::Instant, move |_: &Recorded| redirect(301, &target));
    let seen = Seen::default();
    let answer = send(
        &http(seen.hooks()),
        reqwest::Method::GET,
        &format!("{}/x", portal.base_url()),
        None,
        None,
    )
    .unwrap();
    assert_eq!(answer.status, 200, "a plain read still follows");
    assert!(seen.moves().is_empty());
}

fn this_computer() -> DeviceIdentity {
    DeviceIdentity {
        installation_id: "astrosync-mac-7f3a9c2e1b4d".to_string(),
        name: "Bureau".to_string(),
        model: None,
    }
}

const IDENTITY: &str = r#"{"service":"astro-portal","apiVersion":1,"version":"1.0.0","signIn":{"method":"email-code","spaceCreation":"open"}}"#;

const VERIFIED: &str = r#"{"created":false,"space":{"id":"4ec83832-fbb7-4f8d-91ca-8c7eefd8ab71","email":"vous@exemple.fr","webUrl":"https://portal.example.test"},"device":{"id":"98dc0200-d02c-44a3-899b-129fa99f3e0c","name":"Astro Sync — Bureau"},"deviceToken":"QJR3D-0HcwGBdSXJ8IpOIuINTTIPAl2OHFyn1hIeyUQ"}"#;

#[test]
fn the_sign_in_by_code_works_at_the_old_address() {
    for status in [301, 308] {
        let moved = Moved::start(status, |request: &Recorded| match request.path.as_str() {
            "/api/v1/service" => Reply::Json(200, IDENTITY.to_string()),
            "/api/v1/sign-in/code" => Reply::Json(202, r#"{"sent":true}"#.to_string()),
            _ => Reply::Json(200, VERIFIED.to_string()),
        });
        let client =
            SpaceClient::with_options(&moved.old.base_url(), policy(), WaitHooks::silent())
                .unwrap();
        let signed_in = client
            .verify_code("vous@exemple.fr", "730418", &this_computer())
            .unwrap();
        assert_eq!(
            signed_in.device_token.expose(),
            "QJR3D-0HcwGBdSXJ8IpOIuINTTIPAl2OHFyn1hIeyUQ"
        );
        let verify: Vec<Recorded> = moved
            .new
            .requests()
            .into_iter()
            .filter(|request| request.path == "/api/v1/sign-in/verify")
            .collect();
        assert_eq!(verify.len(), 1, "{status}: sent once");
        assert_eq!(verify[0].method, "POST");
        assert!(
            String::from_utf8_lossy(&verify[0].body).contains("730418"),
            "{status}"
        );
    }
}

#[test]
fn the_pairing_works_at_the_old_address() {
    let moved = Moved::start(308, |request: &Recorded| {
        if request.method == "GET" {
            Reply::Json(200, IDENTITY.to_string())
        } else {
            Reply::Json(201, r#"{"deviceToken":"paired-token"}"#.to_string())
        }
    });
    let transport = HttpPortalGuiTransport::with_options(policy(), WaitHooks::silent()).unwrap();
    let token = transport
        .claim_device(&moved.old.base_url(), "ABCD2345", "Bureau")
        .unwrap();
    assert_eq!(token, "paired-token");
}

#[test]
fn a_chunk_of_a_file_follows_our_service_with_its_bytes() {
    let moved = Moved::start(308, |_: &Recorded| {
        Reply::Json(
            200,
            r#"{"uploadId":"u1","offset":4,"byteSize":4,"chunkSize":4,"completed":true}"#
                .to_string(),
        )
    });
    let transport =
        HttpUploadTransport::with_options(moved.old.base_url(), policy(), WaitHooks::silent())
            .unwrap();
    let outcome = transport
        .put_chunk("tok", "u1", 0, b"\x00\x01\x02\x03")
        .unwrap();
    assert!(matches!(outcome, PutOutcome::Advanced(session) if session.completed));
    let reached = moved.new.requests();
    assert_eq!(reached[0].method, "PUT");
    assert_eq!(reached[0].body, b"\x00\x01\x02\x03");
    assert_eq!(reached[0].header("authorization"), Some("Bearer tok"));
}

/// The files of a sign-in in a directory of their own, removed at the end.
struct Files {
    dir: PathBuf,
    files: SpaceFiles,
}

impl Files {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "astro-sync-known-service-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let files = SpaceFiles {
            settings: dir.join("settings.json"),
            device_token: dir.join("device-token"),
            record: dir.join("space.json"),
            installation_id: dir.join("installation-id"),
        };
        Self { dir, files }
    }

    /// Signed in to `portal` by e-mail code.
    fn signed_in(&self, portal: &str) {
        gui_bridge::save_settings(
            &self.files.settings,
            &GuiSettings {
                portal_url: Some(portal.to_string()),
                device_label: Some("Bureau".to_string()),
                ..GuiSettings::default()
            },
        )
        .unwrap();
        space::save_record(
            &self.files.record,
            &SpaceRecord {
                link: Some(SpaceLink {
                    portal_url: portal.to_string(),
                    space: SpaceInfo {
                        id: "space-1".to_string(),
                        email: "vous@exemple.fr".to_string(),
                        web_url: "https://portal.example.test".to_string(),
                    },
                    device: RegisteredDevice {
                        id: "device-1".to_string(),
                        name: "Bureau".to_string(),
                    },
                }),
                ended: None,
            },
        )
        .unwrap();
    }

    fn saved_address(&self) -> Option<String> {
        gui_bridge::load_settings(&self.files.settings)
            .unwrap()
            .portal_url
    }
}

impl Drop for Files {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// A keyring in memory, by account; `failing` refuses every save.
#[derive(Default)]
struct Keyring {
    by_account: Mutex<Vec<(String, String)>>,
    failing: std::sync::atomic::AtomicBool,
}

impl Keyring {
    fn get(&self, account: &str) -> Option<String> {
        self.by_account
            .lock()
            .unwrap()
            .iter()
            .find(|(at, _)| at == account)
            .map(|(_, token)| token.clone())
    }
}

impl AccountTokens for Keyring {
    fn load(&self, account: &str) -> Result<Option<String>, GuiBridgeError> {
        Ok(self.get(account))
    }

    fn load_in_keyring(&self, account: &str) -> Option<String> {
        self.get(account)
    }

    fn save(&self, account: &str, token: &str) -> Result<(), GuiBridgeError> {
        if self.failing.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(GuiBridgeError::KeyringUnavailable("refused (test)".into()));
        }
        let mut by_account = self.by_account.lock().unwrap();
        by_account.retain(|(at, _)| at != account);
        by_account.push((account.to_string(), token.to_string()));
        Ok(())
    }

    fn forget_in_keyring(&self, account: &str) {
        self.by_account
            .lock()
            .unwrap()
            .retain(|(at, _)| at != account);
    }
}

fn adopting_hooks(files: &Files, keyring: &Arc<Keyring>) -> WaitHooks {
    let (files, keyring) = (files.files.clone(), Arc::clone(keyring));
    WaitHooks::silent().with_service_moves(move |moved| {
        let _ = space::adopt_moved_service(&files, &*keyring, moved);
    })
}

#[test]
fn after_a_permanent_move_the_saved_address_follows_and_the_sign_in_is_kept() {
    let moved = Moved::start(301, |_: &Recorded| ok());
    let files = Files::new("adopt");
    let old = moved.old.base_url();
    files.signed_in(&old);
    let keyring = Arc::new(Keyring::default());
    keyring.save(&old, "tok").unwrap();

    let answer = send(
        &http(adopting_hooks(&files, &keyring)),
        reqwest::Method::GET,
        &moved.old_url("/api/v1/space"),
        Some("tok"),
        None,
    )
    .unwrap();
    assert_eq!(answer.status, 200);
    let new = moved.new_base();
    assert_eq!(files.saved_address(), Some(new.clone()));
    assert_eq!(keyring.get(&new).as_deref(), Some("tok"));
    assert_eq!(keyring.get(&old), None, "the old entry is forgotten");
    let record = space::load_record(&files.files.record).unwrap();
    assert_eq!(record.link.unwrap().portal_url, new);
    let status = space::space_status(&files.files, true).unwrap();
    assert_eq!(status.service_url, new);
    assert_eq!(status.space.unwrap().id, "space-1", "still signed in");

    // Requests now go to the new address directly: nothing more changes.
    let again = send(
        &http(adopting_hooks(&files, &keyring)),
        reqwest::Method::GET,
        &format!("{new}/api/v1/space"),
        Some("tok"),
        None,
    )
    .unwrap();
    assert_eq!(again.status, 200);
    assert_eq!(moved.old.requests().len(), 1);
    assert_eq!(files.saved_address(), Some(new));
}

#[test]
fn a_temporary_move_changes_nothing_saved() {
    for status in [302, 307] {
        let moved = Moved::start(status, |_: &Recorded| ok());
        let files = Files::new(&format!("temporary-{status}"));
        let old = moved.old.base_url();
        files.signed_in(&old);
        let keyring = Arc::new(Keyring::default());
        keyring.save(&old, "tok").unwrap();
        send(
            &http(adopting_hooks(&files, &keyring)),
            reqwest::Method::GET,
            &moved.old_url("/api/v1/space"),
            Some("tok"),
            None,
        )
        .unwrap();
        assert_eq!(files.saved_address(), Some(old.clone()), "{status}");
        assert_eq!(keyring.get(&old).as_deref(), Some("tok"));
    }
}

#[test]
fn a_move_that_cannot_be_saved_still_answers_and_is_saved_at_the_next_request() {
    let moved = Moved::start(308, |_: &Recorded| ok());
    let files = Files::new("retry");
    let old = moved.old.base_url();
    files.signed_in(&old);
    let keyring = Arc::new(Keyring::default());
    keyring.save(&old, "tok").unwrap();
    keyring
        .failing
        .store(true, std::sync::atomic::Ordering::SeqCst);

    let answer = send(
        &http(adopting_hooks(&files, &keyring)),
        reqwest::Method::GET,
        &moved.old_url("/api/v1/space"),
        Some("tok"),
        None,
    )
    .unwrap();
    assert_eq!(answer.status, 200, "the request succeeds anyway");
    assert_eq!(
        files.saved_address(),
        Some(old.clone()),
        "nothing half done"
    );
    assert_eq!(keyring.get(&old).as_deref(), Some("tok"));
    assert_eq!(
        space::space_status(&files.files, true)
            .unwrap()
            .space
            .unwrap()
            .id,
        "space-1"
    );

    keyring
        .failing
        .store(false, std::sync::atomic::Ordering::SeqCst);
    send(
        &http(adopting_hooks(&files, &keyring)),
        reqwest::Method::GET,
        &moved.old_url("/api/v1/space"),
        Some("tok"),
        None,
    )
    .unwrap();
    assert_eq!(files.saved_address(), Some(moved.new_base()));
    assert_eq!(keyring.get(&moved.new_base()).as_deref(), Some("tok"));
}

#[test]
fn a_move_is_only_adopted_from_the_address_actually_saved() {
    let moved = Moved::start(301, |_: &Recorded| ok());
    let files = Files::new("other-saved");
    // The person points at a private server meanwhile.
    files.signed_in("https://portal.example.test");
    let keyring = Arc::new(Keyring::default());
    let adopted = space::adopt_moved_service(
        &files.files,
        &*keyring,
        &ServiceMove {
            from: moved.old.base_url(),
            to: moved.new_base(),
        },
    )
    .unwrap();
    assert!(!adopted);
    assert_eq!(
        files.saved_address().as_deref(),
        Some("https://portal.example.test")
    );
    // Nor towards an address outside the service of the saved one.
    files.signed_in(&moved.old.base_url());
    let adopted = space::adopt_moved_service(
        &files.files,
        &*keyring,
        &ServiceMove {
            from: moved.old.base_url(),
            to: "https://portal.example.test".to_string(),
        },
    )
    .unwrap();
    assert!(!adopted);
    assert_eq!(files.saved_address(), Some(moved.old.base_url()));
}

#[test]
fn the_compiled_addresses_of_the_portal_are_one_hosted_service() {
    assert!(space::is_hosted_service("https://portal.planastro.space"));
    assert!(space::is_hosted_service("https://portal.omnastro.space/"));
    assert!(!space::is_hosted_service(
        "https://portal-staging.omnastro.space"
    ));
    assert!(!space::is_hosted_service("https://evil-omnastro.space"));
}

#[test]
fn an_error_report_follows_our_service_and_nothing_else() {
    use astro_sync_core::error_report::{Delivery, ErrorReportTransport, HttpErrorReportTransport};
    let moved = Moved::start(308, |_: &Recorded| ok());
    let transport = HttpErrorReportTransport::new().unwrap();
    let body = serde_json::json!({"reports": []});
    assert!(matches!(
        transport.deliver(&moved.old.base_url(), "tok", &body),
        Delivery::Accepted
    ));
    let reached = moved.new.requests();
    assert_eq!(reached[0].method, "POST");
    assert_eq!(reached[0].header("authorization"), Some("Bearer tok"));
    assert!(has_identity(&reached[0]));

    let outsider = FakeService::start(Wake::Instant, |_: &Recorded| ok());
    let target = format!("http://localhost:{}/x", outsider.port());
    let portal = FakeService::start(Wake::Instant, move |_: &Recorded| redirect(308, &target));
    assert!(matches!(
        transport.deliver(&portal.base_url(), "tok", &body),
        Delivery::Refused
    ));
    assert!(outsider.requests().is_empty());
}

/* ---------------- I1: a body the old address never reads ---------------- */

/// An old address of the service that answers `301` to the new one as soon
/// as it has read the head of a request, **without reading the body**, then
/// closes the connection: what a redirector in front of the old domain may
/// do. A large body then cannot be written (`Broken pipe`, a reset), and
/// whether the client still reads the `301` first depends on timing. With
/// `lose_the_answer`, the answer to a request with a body is never seen at
/// all (the connection is only reset), which is what the review measured:
/// that case is then played every time. A request without a body always
/// gets its `301`.
struct RudeRedirector {
    addr: std::net::SocketAddr,
    stop: Arc<std::sync::atomic::AtomicBool>,
    seen: Arc<Mutex<Vec<Recorded>>>,
    accept: Option<std::thread::JoinHandle<()>>,
}

impl RudeRedirector {
    fn start(new_base: String, lose_the_answer: bool) -> Self {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let seen: Arc<Mutex<Vec<Recorded>>> = Arc::default();
        let (stop_in, seen_in) = (Arc::clone(&stop), Arc::clone(&seen));
        let accept = std::thread::spawn(move || {
            while !stop_in.load(std::sync::atomic::Ordering::SeqCst) {
                let Ok((mut stream, _)) = listener.accept() else {
                    std::thread::sleep(Duration::from_millis(5));
                    continue;
                };
                stream.set_nonblocking(false).unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                let mut head = Vec::new();
                let mut byte = [0_u8; 1];
                // The head only, byte by byte: nothing of the body is read.
                while !head.ends_with(b"\r\n\r\n") {
                    match stream.read(&mut byte) {
                        Ok(1) => head.push(byte[0]),
                        _ => break,
                    }
                }
                let text = String::from_utf8_lossy(&head).into_owned();
                let mut lines = text.split("\r\n");
                let mut first = lines.next().unwrap_or_default().split(' ');
                let method = first.next().unwrap_or_default().to_string();
                let path = first.next().unwrap_or_default().to_string();
                let headers: Vec<(String, String)> = lines
                    .filter_map(|line| {
                        let (name, value) = line.split_once(':')?;
                        Some((name.trim().to_ascii_lowercase(), value.trim().to_string()))
                    })
                    .collect();
                seen_in.lock().unwrap().push(Recorded {
                    method,
                    path: path.clone(),
                    headers,
                    body: Vec::new(),
                    reached_app: false,
                    at: std::time::Instant::now(),
                });
                let has_body = text.to_ascii_lowercase().contains("content-length: ")
                    && !text.to_ascii_lowercase().contains("content-length: 0\r\n");
                if !(has_body && lose_the_answer) {
                    let answer = format!(
                        "HTTP/1.1 301 Moved Permanently\r\nLocation: {new_base}{path}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    );
                    let _ = stream.write_all(answer.as_bytes());
                }
                // Closed with the body unread.
                drop(stream);
            }
        });
        Self {
            addr,
            stop,
            seen,
            accept: Some(accept),
        }
    }

    fn base_url(&self) -> String {
        format!("http://{}", self.addr)
    }

    fn requests(&self) -> Vec<Recorded> {
        self.seen.lock().unwrap().clone()
    }
}

impl Drop for RudeRedirector {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::SeqCst);
        if let Some(handle) = self.accept.take() {
            let _ = handle.join();
        }
    }
}

/// `astro-sync-<platform>/<version>`: what every request of Astro Sync
/// announces, the version included (the service answers the move only to
/// the versions that follow it).
fn identity_prefix() -> String {
    format!(
        "astro-sync-{}/{}",
        space::current_platform(),
        env!("CARGO_PKG_VERSION")
    )
}

fn announces_its_version(request: &Recorded) -> bool {
    request
        .header("x-planastro-client")
        .is_some_and(|value| value.starts_with(&identity_prefix()))
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(bytes))
}

#[test]
fn a_chunk_of_8_mib_the_old_address_answers_301_before_reading_reaches_the_new_one_once() {
    upload_a_file_of_two_chunks_through_a_rude_old_address(false);
}

#[test]
fn a_chunk_whose_301_is_lost_in_a_broken_connection_is_sent_again_at_the_new_address() {
    upload_a_file_of_two_chunks_through_a_rude_old_address(true);
}

/// A file of two chunks (the first of 8 MiB), its upload already created at
/// the new address, sent by a transport that still points at the old one.
fn upload_a_file_of_two_chunks_through_a_rude_old_address(lose_the_answer: bool) {
    const CHUNK: usize = 8 * 1024 * 1024;
    let model = Arc::new(fake_service::UploadModel::default());
    let in_model = Arc::clone(&model);
    let new = FakeService::start(Wake::Instant, move |request: &Recorded| {
        if request.path == "/api/v1/service" {
            return fake_service::identity_reply();
        }
        in_model
            .reply(request, CHUNK as u64)
            .unwrap_or_else(|| Reply::Json(404, "{}".to_string()))
    });
    let new_base = new_origin(&new);
    let old = RudeRedirector::start(new_base.clone(), lose_the_answer);
    known_service::trust_loopback_for_tests(&[&new_base], &[&old.base_url()]).unwrap();

    // A file of two chunks, its upload created at the new address (by the
    // transport of a file that started there).
    let data: Vec<u8> = (0..CHUNK + 1000).map(|index| (index % 251) as u8).collect();
    let sha256 = sha256_hex(&data);
    let body: &'static str =
        Box::leak(format!(r#"{{"sha256":"{sha256}","byteSize":{}}}"#, data.len()).into_boxed_str());
    let answer = send(
        &http(WaitHooks::silent()),
        reqwest::Method::POST,
        &format!("{new_base}/api/v1/uploads"),
        Some("tok"),
        Some(body),
    )
    .unwrap();
    assert_eq!(answer.status, 201);
    let upload_id = serde_json::from_slice::<serde_json::Value>(&answer.body).unwrap()["uploadId"]
        .as_str()
        .unwrap()
        .to_string();
    struct Session {
        upload_id: String,
    }
    let session = Session { upload_id };

    // The transport of this file still points at the old address.
    let seen = Seen::default();
    let transport =
        HttpUploadTransport::with_options(old.base_url(), policy(), seen.hooks()).unwrap();
    let outcome = transport
        .put_chunk("tok", &session.upload_id, 0, &data[..CHUNK])
        .unwrap();
    assert!(matches!(outcome, PutOutcome::Advanced(ref s) if s.offset == CHUNK as u64));
    assert_eq!(
        seen.moves(),
        [ServiceMove {
            from: old.base_url(),
            to: new_base.clone(),
        }],
        "the move is reported, so the saved address can follow it"
    );

    // What the old address saw: the chunk (unread), then, when its answer
    // was lost, one light request to learn where the service went, without
    // the token.
    let at_old = old.requests();
    assert_eq!(at_old[0].method, "PUT");
    if lose_the_answer {
        assert_eq!(at_old.len(), 2, "{at_old:?}");
    }
    assert!(at_old.len() <= 2, "{at_old:?}");
    if let Some(probe) = at_old.get(1) {
        assert_eq!(probe.method, "GET");
        assert_eq!(probe.path, "/api/v1/service");
        assert_eq!(
            probe.header("authorization"),
            None,
            "no token to learn the move"
        );
        assert!(
            probe
                .header("content-length")
                .is_none_or(|length| length == "0")
        );
    }
    let seen_at_old = at_old.len();

    // The rest of the file goes straight to the new address, on the same
    // transport: nothing more reaches the old one.
    let rest = transport
        .put_chunk("tok", &session.upload_id, CHUNK as u64, &data[CHUNK..])
        .unwrap();
    assert!(matches!(rest, PutOutcome::Advanced(ref s) if s.offset == data.len() as u64));
    let finalized = transport.finalize("tok", &session.upload_id).unwrap();
    assert!(matches!(
        finalized,
        astro_sync_core::uploader::FinalizeOutcome::Completed(_)
    ));
    assert_eq!(
        old.requests().len(),
        seen_at_old,
        "nothing more at the old address"
    );

    // A transport opened afterwards, an error report: straight to the new
    // address too.
    let later =
        HttpUploadTransport::with_options(old.base_url(), policy(), WaitHooks::silent()).unwrap();
    later.status("tok", &session.upload_id).unwrap();
    use astro_sync_core::error_report::{Delivery, ErrorReportTransport, HttpErrorReportTransport};
    let reports = HttpErrorReportTransport::new().unwrap();
    assert!(matches!(
        reports.deliver(&old.base_url(), "tok", &serde_json::json!({"reports": []})),
        Delivery::Refused | Delivery::Accepted
    ));
    assert_eq!(
        old.requests().len(),
        seen_at_old,
        "nothing more at the old address"
    );

    // Idempotent all along: one upload, one capture, every byte once.
    assert_eq!(model.sessions_created(), 1);
    assert_eq!(model.captures_created(), 1);
    assert_eq!(model.bytes_for(&sha256).unwrap(), data);
    let puts = new.raw_hits("PUT", "/api/v1/uploads/");
    assert_eq!(puts, 2, "each chunk reached the new address once");

    // Every request, at both addresses, said which version of Astro Sync
    // sent it.
    for request in old.requests().iter().chain(new.requests().iter()) {
        assert!(
            announces_its_version(request),
            "{} {} {:?}",
            request.method,
            request.path,
            request.header("x-planastro-client")
        );
    }
    assert!(
        new.requests()
            .iter()
            .any(|request| request.path == "/api/v1/diagnostics/errors"),
        "the error report reached the new address"
    );
}

#[test]
fn a_broken_body_to_an_address_that_did_not_move_is_not_sent_elsewhere() {
    // The light request finds no move: the transport error stays, and
    // nothing is sent anywhere else.
    let outsider = FakeService::start(Wake::Instant, |_: &Recorded| ok());
    let old = RudeRedirector::start(format!("http://localhost:{}", outsider.port()), true);
    known_service::trust_loopback_for_tests(&[], &[&old.base_url()]).unwrap();
    let transport =
        HttpUploadTransport::with_options(old.base_url(), policy(), WaitHooks::silent()).unwrap();
    let chunk = vec![7_u8; 8 * 1024 * 1024];
    assert!(transport.put_chunk("tok", "u1", 0, &chunk).is_err());
    assert!(!outsider.requests().is_empty(), "the light read was sent");
    assert!(
        outsider
            .requests()
            .iter()
            .all(|request| request.method == "GET"
                && request.header("authorization").is_none()
                && request.header("x-planastro-client").is_none()),
        "only the light read without a token or identity follows to another origin"
    );
}

#[test]
fn a_broken_body_to_the_address_in_force_asks_nothing_about_a_move() {
    // The request already aimed at the address in force: no light read, to it
    // or to anything it could point at.
    let outsider = FakeService::start(Wake::Instant, |_: &Recorded| ok());
    let current = RudeRedirector::start(format!("http://localhost:{}", outsider.port()), true);
    known_service::trust_loopback_for_tests(&[&current.base_url()], &[]).unwrap();
    let transport =
        HttpUploadTransport::with_options(current.base_url(), policy(), WaitHooks::silent())
            .unwrap();
    let chunk = vec![7_u8; 8 * 1024 * 1024];
    assert!(transport.put_chunk("tok", "u1", 0, &chunk).is_err());
    // The patient transport tries the chunk again as it always did; none of
    // what the address saw is a light read.
    assert!(!current.requests().is_empty());
    assert!(
        current
            .requests()
            .iter()
            .all(|request| request.method == "PUT"),
        "no light read to the address in force"
    );
    assert!(outsider.requests().is_empty());
}

/* ---------------- I2: never adopted back to the old domain ---------------- */

#[test]
fn a_301_back_to_an_address_not_in_force_is_followed_and_never_kept() {
    // The address in force answers 301 to the old domain (a rule written the
    // wrong way round): the request still gets its answer, nothing moves.
    let back = FakeService::start(Wake::Instant, |_: &Recorded| ok());
    let back_base = new_origin(&back);
    let to = back_base.clone();
    let front = FakeService::start(Wake::Instant, move |request: &Recorded| {
        redirect(301, &format!("{to}{}", request.path))
    });
    known_service::trust_loopback_for_tests(&[&front.base_url()], &[&back_base]).unwrap();
    let files = Files::new("never-back");
    files.signed_in(&front.base_url());
    let keyring = Arc::new(Keyring::default());
    keyring.save(&front.base_url(), "tok").unwrap();
    let seen = Seen::default();
    let hooks = {
        // Both: the moves reported, and the adoption.
        let seen = seen.clone();
        let files = files.files.clone();
        let keyring = Arc::clone(&keyring);
        WaitHooks::silent().with_service_moves(move |moved| {
            seen.0.lock().unwrap().push(moved.clone());
            let _ = space::adopt_moved_service(&files, &*keyring, moved);
        })
    };
    let client = http(hooks);
    for _ in 0..2 {
        let answer = send(
            &client,
            reqwest::Method::GET,
            &format!("{}/api/v1/space", front.base_url()),
            Some("tok"),
            None,
        )
        .unwrap();
        assert_eq!(answer.status, 200, "followed for the request");
    }
    assert!(seen.moves().is_empty(), "never reported as a move");
    assert_eq!(files.saved_address(), Some(front.base_url()));
    assert_eq!(keyring.get(&front.base_url()).as_deref(), Some("tok"));
    assert_eq!(keyring.get(&back_base), None);
    assert_eq!(
        front.requests().len(),
        2,
        "not remembered either: the next request asks the address in force again"
    );
    // And an adoption asked directly refuses it.
    assert!(
        !space::adopt_moved_service(
            &files.files,
            &*keyring,
            &ServiceMove {
                from: front.base_url(),
                to: back_base,
            },
        )
        .unwrap()
    );
}

/* ---------------- M5: a fragment does not hide a loop ---------------- */

#[test]
fn a_chain_that_only_changes_the_fragment_is_a_loop() {
    let next = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let service = FakeService::start(Wake::Instant, move |request: &Recorded| {
        let index = next.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let path = request
            .path
            .split('#')
            .next()
            .unwrap_or_default()
            .to_string();
        redirect(308, &format!("{path}#{index}"))
    });
    let error = send(
        &http(WaitHooks::silent()),
        reqwest::Method::GET,
        &format!("{}/x", service.base_url()),
        None,
        None,
    )
    .unwrap_err();
    assert!(format!("{error:?}").contains("loop"), "{error:?}");
    assert_eq!(service.requests().len(), 1);
}

/* ---------------- M1, M2: what a stop or a sign-out leaves behind ---------------- */

const OLD_PORTAL: &str = "https://portal.planastro.space";
const NEW_PORTAL: &str = "https://portal.omnastro.space";

#[test]
fn a_token_left_under_the_old_address_is_only_forgotten_at_start() {
    // Stopped between steps 3 and 4 of the adoption: the settings name the
    // new address, which already holds its token (step 1); the old entry is
    // only forgotten, whichever way it is written.
    let files = Files::new("recover");
    files.signed_in(NEW_PORTAL);
    let keyring = Keyring::default();
    keyring.save(NEW_PORTAL, "tok").unwrap();
    keyring.save(OLD_PORTAL, "stale").unwrap();
    assert!(space::recover_moved_token(&files.files, &keyring).unwrap());
    assert_eq!(keyring.get(NEW_PORTAL).as_deref(), Some("tok"));
    assert_eq!(keyring.get(OLD_PORTAL), None);
    assert!(!space::recover_moved_token(&files.files, &keyring).unwrap());
    keyring.save(&format!("{OLD_PORTAL}/"), "stale").unwrap();
    assert!(space::recover_moved_token(&files.files, &keyring).unwrap());
    assert_eq!(keyring.get(NEW_PORTAL).as_deref(), Some("tok"));
    assert_eq!(keyring.get(&format!("{OLD_PORTAL}/")), None);

    // After a detachment or a sign-out the person chose, no token comes
    // back under the saved address: the old entry is forgotten and nothing
    // is copied (the new address has none).
    let detached = Files::new("recover-detached");
    detached.signed_in(NEW_PORTAL);
    let keyring = Keyring::default();
    keyring.save(OLD_PORTAL, "tok").unwrap();
    assert!(space::recover_moved_token(&detached.files, &keyring).unwrap());
    assert_eq!(keyring.get(NEW_PORTAL), None);
    assert_eq!(keyring.get(OLD_PORTAL), None);

    // After a sign-out the service ended, nothing is taken back.
    let ended = Files::new("recover-ended");
    gui_bridge::save_settings(
        &ended.files.settings,
        &GuiSettings {
            portal_url: Some(NEW_PORTAL.to_string()),
            ..GuiSettings::default()
        },
    )
    .unwrap();
    space::save_record(
        &ended.files.record,
        &SpaceRecord {
            link: None,
            ended: Some(space::SignInEndedNotice {
                reason: space::SignInEnd::DeviceDetached,
                at: "2026-12-07T00:00:00Z".to_string(),
            }),
        },
    )
    .unwrap();
    let keyring = Keyring::default();
    keyring.save(OLD_PORTAL, "tok").unwrap();
    assert!(space::recover_moved_token(&ended.files, &keyring).unwrap());
    assert_eq!(keyring.get(NEW_PORTAL), None);
    assert_eq!(keyring.get(OLD_PORTAL), None);

    // A private server is never touched.
    let private = Files::new("recover-private");
    private.signed_in("https://portal.example.test");
    let keyring = Keyring::default();
    keyring.save(OLD_PORTAL, "tok").unwrap();
    assert!(!space::recover_moved_token(&private.files, &keyring).unwrap());
    assert_eq!(keyring.get(OLD_PORTAL).as_deref(), Some("tok"));
}

#[test]
fn a_stop_between_the_record_and_the_settings_is_finished_at_the_next_request() {
    let moved = Moved::start(301, |_: &Recorded| ok());
    let files = Files::new("stop-2-3");
    let (old, new) = (moved.old.base_url(), moved.new_base());
    files.signed_in(&old);
    let keyring = Arc::new(Keyring::default());
    keyring.save(&old, "tok").unwrap();
    // Steps 1 and 2 done, then the application stopped.
    keyring.save(&new, "tok").unwrap();
    let mut record = space::load_record(&files.files.record).unwrap();
    record.link.as_mut().unwrap().portal_url.clone_from(&new);
    space::save_record(&files.files.record, &record).unwrap();
    // Still signed in.
    let status = space::space_status(&files.files, true).unwrap();
    assert_eq!(status.service_url, old);
    assert_eq!(status.space.unwrap().id, "space-1");

    send(
        &http(adopting_hooks(&files, &keyring)),
        reqwest::Method::GET,
        &moved.old_url("/api/v1/space"),
        Some("tok"),
        None,
    )
    .unwrap();
    assert_eq!(files.saved_address(), Some(new.clone()));
    assert_eq!(keyring.get(&new).as_deref(), Some("tok"));
    assert_eq!(keyring.get(&old), None);
    let status = space::space_status(&files.files, true).unwrap();
    assert_eq!(status.space.unwrap().id, "space-1");
}

/// A token store over the keyring in memory, for one account, that forgets
/// the other addresses of our service the way the system one does.
struct KeyringStore {
    keyring: Arc<Keyring>,
    account: String,
}

impl space::TokenStore for KeyringStore {
    fn save(&self, token: &str) -> Result<(), GuiBridgeError> {
        self.keyring.save(&self.account, token)
    }

    fn clear(&self) -> Result<(), GuiBridgeError> {
        self.keyring.forget_in_keyring(&self.account);
        Ok(())
    }

    fn forget_other_addresses(&self) {
        for other in known_service::other_addresses(&self.account) {
            self.keyring.forget_in_keyring(&other);
        }
    }
}

#[test]
fn a_sign_out_that_crosses_an_adoption_leaves_no_token() {
    // The sign-out read the settings (the old address), then the service
    // moved and the token followed it, then the sign-out ran.
    let files = Files::new("sign-out-crossing");
    files.signed_in(OLD_PORTAL);
    let keyring = Arc::new(Keyring::default());
    keyring.save(OLD_PORTAL, "tok").unwrap();
    let store = KeyringStore {
        keyring: Arc::clone(&keyring),
        account: OLD_PORTAL.to_string(),
    };
    assert!(
        space::adopt_moved_service(
            &files.files,
            &*keyring,
            &ServiceMove {
                from: OLD_PORTAL.to_string(),
                to: NEW_PORTAL.to_string(),
            },
        )
        .unwrap()
    );
    assert_eq!(keyring.get(NEW_PORTAL).as_deref(), Some("tok"));
    space::end_sign_in(&files.files, &store, space::SignInEnd::DeviceDetached).unwrap();
    assert_eq!(keyring.get(NEW_PORTAL), None, "the token does not survive");
    assert_eq!(keyring.get(OLD_PORTAL), None);

    // The other way round: the sign-out first, then the move: nothing is
    // brought back to life.
    let files = Files::new("sign-out-first");
    files.signed_in(OLD_PORTAL);
    let keyring = Arc::new(Keyring::default());
    keyring.save(OLD_PORTAL, "tok").unwrap();
    let store = KeyringStore {
        keyring: Arc::clone(&keyring),
        account: OLD_PORTAL.to_string(),
    };
    space::end_sign_in(&files.files, &store, space::SignInEnd::DeviceDetached).unwrap();
    space::adopt_moved_service(
        &files.files,
        &*keyring,
        &ServiceMove {
            from: OLD_PORTAL.to_string(),
            to: NEW_PORTAL.to_string(),
        },
    )
    .unwrap();
    assert_eq!(keyring.get(NEW_PORTAL), None);
    assert_eq!(keyring.get(OLD_PORTAL), None);
}

#[test]
fn the_compiled_list_adopts_only_towards_the_new_domain() {
    let files = Files::new("compiled-back");
    files.signed_in(NEW_PORTAL);
    let keyring = Keyring::default();
    keyring.save(NEW_PORTAL, "tok").unwrap();
    assert!(
        !space::adopt_moved_service(
            &files.files,
            &keyring,
            &ServiceMove {
                from: NEW_PORTAL.to_string(),
                to: OLD_PORTAL.to_string(),
            },
        )
        .unwrap()
    );
    assert_eq!(files.saved_address().as_deref(), Some(NEW_PORTAL));
    assert_eq!(keyring.get(OLD_PORTAL), None);
}

/* ---------------- The version in every request ---------------- */

#[test]
fn every_kind_of_request_announces_the_version_of_astro_sync() {
    let service = FakeService::start(Wake::Instant, |request: &Recorded| {
        if request.method == "GET" {
            Reply::Json(200, IDENTITY.to_string())
        } else if request.path == "/api/v1/devices/claim" {
            Reply::Json(201, r#"{"deviceToken":"paired-token"}"#.to_string())
        } else {
            ok()
        }
    });
    // A read and a write that may be sent again.
    let client = http(WaitHooks::silent());
    send(
        &client,
        reqwest::Method::GET,
        &format!("{}/api/v1/space", service.base_url()),
        Some("tok"),
        None,
    )
    .unwrap();
    send(
        &client,
        reqwest::Method::POST,
        &format!("{}/api/v1/uploads", service.base_url()),
        Some("tok"),
        Some("{}"),
    )
    .unwrap();
    // A write sent once, after the wake-up read.
    let transport = HttpPortalGuiTransport::with_options(policy(), WaitHooks::silent()).unwrap();
    transport
        .claim_device(&service.base_url(), "ABCD2345", "Bureau")
        .unwrap();
    // The sign-in.
    let space_client =
        SpaceClient::with_options(&service.base_url(), policy(), WaitHooks::silent()).unwrap();
    space_client.announcement().unwrap();
    // An error report.
    use astro_sync_core::error_report::{ErrorReportTransport, HttpErrorReportTransport};
    HttpErrorReportTransport::new().unwrap().deliver(
        &service.base_url(),
        "tok",
        &serde_json::json!({"reports": []}),
    );
    let requests = service.requests();
    assert!(requests.len() >= 5, "{}", requests.len());
    for request in &requests {
        assert!(
            announces_its_version(request),
            "{} {} {:?}",
            request.method,
            request.path,
            request.header("x-planastro-client")
        );
    }
}
