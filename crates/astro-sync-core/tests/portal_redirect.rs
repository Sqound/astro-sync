//! The portal changes address: a plain read without a token follows a
//! redirection to another origin (as before the language header existed),
//! but what is for the portal only (the two identity headers, the device
//! token, the body of a write) never goes to another party: a write, with or
//! without a token, gets the `3xx` back, and the callers of the three writes
//! without a token (code request, code verification, pairing) say so and
//! keep no device token.
//! Local fake servers only; two servers are two origins (two ports), and
//! `127.0.0.1` versus `localhost` is two hosts.

#[path = "support/fake_service.rs"]
mod fake_service;

use std::time::Duration;

use astro_sync_core::gui_bridge::{GuiBridgeError, HttpPortalGuiTransport, PortalGuiTransport};
use astro_sync_core::service_wait::{
    HttpAnswer, HttpFailure, PatientHttp, RequestFactory, WaitHooks, WakePolicy,
};
use astro_sync_core::space::{DeviceIdentity, SpaceClient, SpaceError};
use fake_service::{FakeService, Recorded, Reply, Wake};
use std::sync::Arc;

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

fn http() -> PatientHttp {
    PatientHttp::new(policy(), WaitHooks::silent()).unwrap()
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

fn get(client: &PatientHttp, url: &str, token: Option<&str>) -> Result<HttpAnswer, HttpFailure> {
    let (url, token) = (url.to_string(), token.map(str::to_string));
    let build: RequestFactory = Arc::new(move |client| {
        let request = client.get(url.clone());
        match &token {
            Some(token) => request.bearer_auth(token),
            None => request,
        }
    });
    client.send_safe(Duration::from_secs(1), &build)
}

fn send(
    client: &PatientHttp,
    method: reqwest::Method,
    url: &str,
    token: Option<&str>,
) -> Result<HttpAnswer, HttpFailure> {
    let (url, token) = (url.to_string(), token.map(str::to_string));
    let build: RequestFactory = Arc::new(move |client| {
        let request = client
            .request(method.clone(), url.clone())
            .header("Content-Type", "application/json")
            .body(r#"{"a":1}"#);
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

fn none_of_identity(request: &Recorded) -> bool {
    request.header("accept-language").is_none()
        && request.header("x-planastro-client").is_none()
        && request.header("authorization").is_none()
}

#[test]
fn a_redirection_within_the_same_origin_is_followed_with_every_header() {
    let service = FakeService::start(Wake::Instant, |request: &Recorded| {
        if request.path == "/old" {
            redirect(301, "/new")
        } else {
            ok()
        }
    });
    let answer = get(&http(), &format!("{}/old", service.base_url()), Some("tok")).unwrap();
    assert_eq!(answer.status, 200);
    let requests = service.requests();
    assert_eq!(requests.len(), 2);
    for request in &requests {
        assert!(has_identity(request));
        assert_eq!(request.header("authorization"), Some("Bearer tok"));
    }
}

#[test]
fn an_old_host_301_to_the_new_one_is_followed_without_identity() {
    // Another host (`localhost`) and another port: another party.
    let new = FakeService::start(Wake::Instant, |_: &Recorded| ok());
    let target = format!("http://localhost:{}/api/v1/service", new.port());
    let old = FakeService::start(Wake::Instant, move |_: &Recorded| redirect(301, &target));
    let answer = get(&http(), &format!("{}/api/v1/service", old.base_url()), None).unwrap();
    assert_eq!(
        answer.status, 200,
        "the portal moved: the client must follow"
    );
    assert!(has_identity(&old.requests()[0]));
    let reached = new.requests();
    assert_eq!(reached.len(), 1);
    assert!(none_of_identity(&reached[0]), "{:?}", reached[0].headers);
}

#[test]
fn another_port_is_another_origin_too() {
    let new = FakeService::start(Wake::Instant, |_: &Recorded| ok());
    let target = format!("{}/x", new.base_url());
    let old = FakeService::start(Wake::Instant, move |_: &Recorded| redirect(302, &target));
    let answer = get(&http(), &format!("{}/x", old.base_url()), None).unwrap();
    assert_eq!(answer.status, 200);
    assert!(none_of_identity(&new.requests()[0]));
}

#[test]
fn an_authenticated_request_is_not_followed_to_another_origin() {
    let new = FakeService::start(Wake::Instant, |_: &Recorded| ok());
    let target = format!("http://localhost:{}/x", new.port());
    let old = FakeService::start(Wake::Instant, move |_: &Recorded| redirect(307, &target));
    for method in [
        reqwest::Method::GET,
        reqwest::Method::POST,
        reqwest::Method::PUT,
    ] {
        let answer = send(
            &http(),
            method,
            &format!("{}/x", old.base_url()),
            Some("secret"),
        )
        .unwrap();
        assert_eq!(answer.status, 307);
    }
    assert!(
        new.requests().is_empty(),
        "the token or the body reached another origin"
    );
}

#[test]
fn the_chain_stops_after_ten_redirections() {
    let service = FakeService::start(Wake::Instant, |request: &Recorded| {
        let step: u32 = request.path.trim_start_matches("/r").parse().unwrap_or(0);
        redirect(302, &format!("/r{}", step + 1))
    });
    let error = get(&http(), &format!("{}/r0", service.base_url()), None).unwrap_err();
    assert!(
        format!("{error:?}").contains("too many redirections"),
        "{error:?}"
    );
    assert_eq!(
        service.requests().len(),
        11,
        "the first request and ten redirections"
    );
}

#[test]
fn a_chain_that_comes_back_to_a_request_already_sent_is_a_loop() {
    let service = FakeService::start(Wake::Instant, |request: &Recorded| {
        if request.path == "/a" {
            redirect(302, "/b")
        } else {
            redirect(302, "/a")
        }
    });
    let error = get(&http(), &format!("{}/a", service.base_url()), None).unwrap_err();
    assert!(format!("{error:?}").contains("loop"), "{error:?}");
    assert_eq!(service.requests().len(), 2, "stopped at the first repeat");
}

#[test]
fn ten_redirections_are_allowed() {
    let service = FakeService::start(Wake::Instant, |request: &Recorded| {
        let step: u32 = request.path.trim_start_matches("/r").parse().unwrap_or(0);
        if step < 10 {
            redirect(302, &format!("/r{}", step + 1))
        } else {
            ok()
        }
    });
    let answer = get(&http(), &format!("{}/r0", service.base_url()), None).unwrap();
    assert_eq!(answer.status, 200);
}

#[test]
fn methods_and_bodies_follow_the_rules_of_http() {
    // (status, method) -> (method seen after, body kept)
    let cases = [
        (303, reqwest::Method::POST, "GET", false),
        (303, reqwest::Method::PUT, "GET", false),
        (301, reqwest::Method::POST, "GET", false),
        (302, reqwest::Method::POST, "GET", false),
        (307, reqwest::Method::POST, "POST", true),
        (308, reqwest::Method::POST, "POST", true),
        (307, reqwest::Method::PUT, "PUT", true),
        (308, reqwest::Method::PATCH, "PATCH", true),
    ];
    for (status, method, expected, body_kept) in cases {
        let service = FakeService::start(Wake::Instant, move |request: &Recorded| {
            if request.path == "/first" {
                redirect(status, "/second")
            } else {
                ok()
            }
        });
        let answer = send(
            &http(),
            method.clone(),
            &format!("{}/first", service.base_url()),
            None,
        )
        .unwrap();
        assert_eq!(answer.status, 200);
        let requests = service.requests();
        assert_eq!(requests.len(), 2, "{status} {method}");
        assert_eq!(requests[1].method, expected, "{status} {method}");
        assert_eq!(!requests[1].body.is_empty(), body_kept, "{status} {method}");
        assert_eq!(
            requests[1].header("content-type").is_some(),
            body_kept,
            "{status} {method}"
        );
    }
}

/// Another server, another port and another host: whatever reaches it is
/// recorded, and it would hand out a device token.
fn elsewhere() -> FakeService {
    FakeService::start(Wake::Instant, |_: &Recorded| {
        Reply::Json(
            200,
            r#"{"deviceToken":"stolen","created":true}"#.to_string(),
        )
    })
}

fn elsewhere_url(other: &FakeService, path: &str) -> String {
    format!("http://localhost:{}{path}", other.port())
}

#[test]
fn a_write_without_a_token_is_not_followed_to_another_origin() {
    for status in [307, 308] {
        let other = elsewhere();
        let target = elsewhere_url(&other, "/api/v1/sign-in/verify");
        let portal =
            FakeService::start(Wake::Instant, move |_: &Recorded| redirect(status, &target));
        let url = format!("{}/api/v1/sign-in/verify", portal.base_url());
        let answer = http()
            .send_once(Duration::from_secs(1), &|client| {
                client
                    .post(url.clone())
                    .json(&serde_json::json!({"email": "vous@exemple.fr", "code": "730418"}))
            })
            .unwrap();
        assert_eq!(answer.status, status, "the redirection comes back as it is");
        assert_eq!(portal.requests().len(), 1);
        assert!(
            other.requests().is_empty(),
            "{status}: the body of a write reached another origin"
        );
    }
}

#[test]
fn a_write_without_a_token_is_not_turned_into_a_read_elsewhere_either() {
    for status in [301, 302, 303] {
        let other = elsewhere();
        let target = elsewhere_url(&other, "/x");
        let portal =
            FakeService::start(Wake::Instant, move |_: &Recorded| redirect(status, &target));
        let answer = send(
            &http(),
            reqwest::Method::POST,
            &format!("{}/x", portal.base_url()),
            None,
        )
        .unwrap();
        assert_eq!(answer.status, status);
        assert!(other.requests().is_empty(), "{status}");
    }
}

#[test]
fn a_read_without_a_token_follows_a_307_or_308_without_identity() {
    for status in [307, 308] {
        let other = FakeService::start(Wake::Instant, |_: &Recorded| ok());
        let target = elsewhere_url(&other, "/api/v1/service");
        let portal =
            FakeService::start(Wake::Instant, move |_: &Recorded| redirect(status, &target));
        let answer = get(
            &http(),
            &format!("{}/api/v1/service", portal.base_url()),
            None,
        )
        .unwrap();
        assert_eq!(answer.status, 200, "{status}");
        assert!(has_identity(&portal.requests()[0]));
        let reached = other.requests();
        assert_eq!(reached.len(), 1);
        assert_eq!(reached[0].method, "GET");
        assert!(none_of_identity(&reached[0]), "{:?}", reached[0].headers);
    }
}

/// The portal itself answers the wake-up call; its sign-in and pairing
/// routes answer a redirection to another origin.
fn portal_moving_writes(status: u16, other: &FakeService) -> FakeService {
    let base = format!("http://localhost:{}", other.port());
    FakeService::start(Wake::Instant, move |request: &Recorded| {
        if request.method == "POST" {
            redirect(status, &format!("{base}{}", request.path))
        } else {
            Reply::Json(
                200,
                r#"{"service":"astro-portal","apiVersion":1,"version":"1.0.0","signIn":{"method":"email-code","spaceCreation":"open"}}"#
                    .to_string(),
            )
        }
    })
}

fn this_computer() -> DeviceIdentity {
    DeviceIdentity {
        installation_id: "astrosync-mac-7f3a9c2e1b4d".to_string(),
        name: "Bureau".to_string(),
        model: None,
    }
}

#[test]
fn the_sign_in_says_an_unexpected_answer_and_keeps_no_token_on_a_redirection_elsewhere() {
    for status in [301, 302, 307, 308] {
        let other = elsewhere();
        let portal = portal_moving_writes(status, &other);
        let client =
            SpaceClient::with_options(&portal.base_url(), policy(), WaitHooks::silent()).unwrap();
        let requested = client
            .request_code("vous@exemple.fr", "fr", &this_computer())
            .unwrap_err();
        assert!(
            matches!(requested, SpaceError::InvalidResponse(_)),
            "{status}: {requested:?}"
        );
        assert_eq!(requested.code(), "invalid_portal_response");
        let verified = client
            .verify_code("vous@exemple.fr", "730418", &this_computer())
            .unwrap_err();
        assert!(
            matches!(verified, SpaceError::InvalidResponse(_)),
            "{status}: {verified:?}"
        );
        assert_eq!(verified.code(), "invalid_portal_response");
        assert!(
            other.requests().is_empty(),
            "{status}: the address or the code reached another origin"
        );
    }
}

#[test]
fn the_pairing_says_an_unexpected_answer_and_keeps_no_token_on_a_redirection_elsewhere() {
    for status in [301, 302, 307, 308] {
        let other = elsewhere();
        let portal = portal_moving_writes(status, &other);
        let transport =
            HttpPortalGuiTransport::with_options(policy(), WaitHooks::silent()).unwrap();
        let error = transport
            .claim_device(&portal.base_url(), "ABCD2345", "Bureau")
            .unwrap_err();
        assert!(
            matches!(error, GuiBridgeError::InvalidResponse(_)),
            "{status}: {error:?}"
        );
        assert_eq!(error.code(), "invalid_portal_response");
        assert!(
            other.requests().is_empty(),
            "{status}: the pairing code reached another origin"
        );
    }
}
