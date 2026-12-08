//! Redirections of the portal, followed by hand.
//!
//! The portal changes address (an old domain answers `301` to the new one,
//! `http://` to `https://`, a host with `www` to one without), and a person
//! whose Astro Sync still points at the old address must still reach it
//! when it only reads without a token (the wake-up call, the announcement of
//! the sign-in): such a redirection to another origin is followed, up to
//! [`MAX_REDIRECTIONS`] of them, as reqwest does by default.
//!
//! What must not follow is what is for the portal only: the two identity
//! headers (`Accept-Language`, `X-PlanAstro-Client`), the application's own
//! credential, the device token (`Authorization: Bearer ...`; there is no
//! cookie jar), and the body of a write (an e-mail address, a sign-in code, a
//! pairing code). reqwest 0.12 keeps custom headers across origins, strips
//! only `Authorization`, `Cookie`, `Proxy-Authorization` and
//! `WWW-Authenticate`, and only when the host or the port changes (not for
//! a change of scheme alone), and resends the body on `307` and `308`. A
//! redirect policy cannot edit headers, so the client is built with
//! `Policy::none()` and the chain is walked here, the headers being worked
//! out again at every hop:
//!
//! - same party (same scheme, host and port; or the upgrade of the same host
//!   from `http` to `https` on the default ports): every header is kept, and
//!   any method follows;
//! - another party (another host, `www` or not, another port): only a `GET`
//!   or a `HEAD` without a body and without an `Authorization` is followed,
//!   with the identity headers and the other sensitive headers removed. Any
//!   other request (a write, with or without a token, or a request with a
//!   token) is **not followed at all**: the `3xx` answer is returned to the
//!   caller, so a token or a body never leaves for another party;
//! - another address of **our own service** ([`crate::known_service`]: from
//!   one `https` host of the compiled list to another host of the same
//!   service, `portal.planastro.space` to `portal.omnastro.space`): the
//!   same party. Every header (the token included) and any method follow,
//!   with the body of a `307` or a `308`, and a `POST` answered `301` stays a
//!   `POST` with its body (see below);
//! - `https` to `http` is never followed, whatever the request.
//!
//! Methods follow reqwest and RFC 9110: `303` becomes a `GET` without body
//! (`HEAD` stays `HEAD`), `301` and `302` turn a `POST` into a `GET` without
//! body, `307` and `308` keep method and body. One exception: a `POST`
//! answered `301` towards another address of our own service is sent again
//! as a `POST` with its body. The move of the service is a `301` of a whole
//! domain, which does not look at the method; turned into a `GET`, the
//! sign-in by code (`POST /api/v1/sign-in/verify`), the creation of an
//! upload and every other write would reach the new address without their
//! body and fail there. RFC 9110 (15.4.2) allows the change to `GET` for
//! historical reasons, it does not require it. A `302` keeps the usual rule.
//!
//! A chain is at most [`MAX_REDIRECTIONS`] long, and one that comes back to
//! a request it already sent is a loop ([`RedirectError::Loop`]).
//!
//! A chain is compared without the fragments of its addresses (a fragment is
//! never sent): `/a#1` then `/a#2` is a loop too.
//!
//! When a request ends with a success after only permanent redirections
//! (`301`, `308`) that took it to another address of our service **in
//! force** ([`crate::known_service::is_in_force`]), on the same path,
//! [`Followed::moved`] says so: the caller can save the new address
//! ([`crate::space::adopt_moved_service`]). A move back to an address that
//! is not in force (`omnastro.space` to `planastro.space`) is followed for
//! the request and never reported.
//!
//! ## The move, remembered by the process
//!
//! Such a move is also **remembered for the rest of the process** (the
//! application and the command line alike): every later request to the old
//! address, whatever transport built it, even one opened before the move, is
//! sent **directly** to the new one, path and query kept. A large body (a
//! chunk of a file, several MiB) then never crosses the network twice, and
//! never meets an old address that answers before reading it. Such a
//! request still reports the move when it succeeds, so a saved address that
//! could not follow yet follows at the next request.
//!
//! An old address may answer `301` **before reading the body** and close the
//! connection: the body cannot be written (`Broken pipe`, a reset), and the
//! redirection is never seen. When a request with a body held in memory, sent
//! to one of our addresses, breaks that way, the chain asks the old address
//! once with a light request (`GET` [`crate::service_wait::SERVICE_IDENTITY_PATH`],
//! no body, **no token**, the identity headers only). If that teaches a move
//! to an address in force, the request is sent again there, once. The old
//! address never had the whole body, so it did nothing with it; the uploads
//! are idempotent besides (create and finalize by content, chunks guarded by
//! their offset). Otherwise the transport error is returned as it was.

use std::sync::RwLock;
use std::time::{Duration, Instant};

use reqwest::blocking::{Client, Request, Response};
use reqwest::header::{
    ACCEPT_LANGUAGE, AUTHORIZATION, CONTENT_ENCODING, CONTENT_LENGTH, CONTENT_TYPE, COOKIE,
    HeaderMap, HeaderName, LOCATION, PROXY_AUTHORIZATION, TRANSFER_ENCODING, WWW_AUTHENTICATE,
};
use reqwest::{Method, StatusCode, Url};

/// The longest chain of redirections followed (reqwest's own default).
pub const MAX_REDIRECTIONS: usize = 10;

/// Why a chain could not be completed.
#[derive(Debug)]
pub enum RedirectError {
    /// A transport error of one hop.
    Transport(reqwest::Error),
    /// More than [`MAX_REDIRECTIONS`] redirections.
    TooMany,
    /// The time limit of the whole chain ran out between two hops: the
    /// service answered (a redirection), the next hop is not sent with no
    /// time left.
    OutOfTime,
    /// The chain came back to a request it had already sent.
    Loop,
}

/// Our service answered from another of its addresses, for good: the origin
/// the request was sent to and the one that answered (`https://host`, no
/// final `/`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceMove {
    pub from: String,
    pub to: String,
}

/// The answer at the end of a chain.
#[derive(Debug)]
pub struct Followed {
    pub response: Response,
    /// See [`ServiceMove`] and the module documentation.
    pub moved: Option<ServiceMove>,
}

fn same_origin(left: &Url, right: &Url) -> bool {
    left.origin() == right.origin()
}

/// The moves of our service this process has seen succeed, old origin to new
/// origin (`https://host`, no final `/`). Only ever written with a move to
/// an address in force of the same part of our service.
static MOVES: RwLock<Vec<ServiceMove>> = RwLock::new(Vec::new());

fn remember(moved: &ServiceMove) {
    let mut moves = MOVES
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    moves.retain(|known| known.from != moved.from);
    moves.push(moved.clone());
}

/// Where the process sends a request for `url`: the same path and query at
/// the new address of our service when this process saw it move there for
/// good, else none. Checked again here, whatever was remembered: the new
/// address is an address in force of the same part of our service.
#[must_use]
pub fn moved_address(url: &Url) -> Option<Url> {
    let from = url.origin().ascii_serialization();
    let to = MOVES
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .iter()
        .find(|known| known.from == from)
        .map(|known| known.to.clone())?;
    let mut target = Url::parse(&to).ok()?;
    target.set_path(url.path());
    target.set_query(url.query());
    target.set_fragment(None);
    (crate::known_service::same_known_service(url, &target)
        && crate::known_service::is_in_force(&target)
        && !same_origin(url, &target))
    .then_some(target)
}

/// Whether a transport error broke the connection while the request was
/// being written or just after (`Broken pipe`, a reset, an abort): what an
/// old address that answers before reading the body leaves behind.
fn broke_the_connection(error: &reqwest::Error) -> bool {
    if error.is_connect() || error.is_timeout() {
        return false;
    }
    let mut source = std::error::Error::source(error);
    while let Some(inner) = source {
        if let Some(io) = inner.downcast_ref::<std::io::Error>()
            && matches!(
                io.kind(),
                std::io::ErrorKind::BrokenPipe
                    | std::io::ErrorKind::ConnectionReset
                    | std::io::ErrorKind::ConnectionAborted
            )
        {
            return true;
        }
        source = inner.source();
    }
    false
}

/// The most a discovery of a move may take, whatever time is left to the
/// request: it is one light read, and the retry of the caller must not wait
/// behind it.
const DISCOVERY_LIMIT: Duration = Duration::from_secs(4);

/// Asks `url`'s origin whether our service moved, with a light request: the
/// public identity route, no body, no token, only the identity headers of
/// `headers` (the service tells a version that follows a move by
/// `X-PlanAstro-Client`). Returns where the process now sends `url`.
fn discover_move(client: &Client, url: &Url, headers: &HeaderMap, left: Duration) -> Option<Url> {
    if left.is_zero() {
        return None;
    }
    let probe_url = url.join(crate::service_wait::SERVICE_IDENTITY_PATH).ok()?;
    let mut probe = Request::new(Method::GET, probe_url);
    for name in identity_headers() {
        if let Some(value) = headers.get(&name) {
            probe.headers_mut().insert(name, value.clone());
        }
    }
    *probe.timeout_mut() = Some(left);
    // A read without a body: it never asks again itself. A move it sees is
    // remembered by the call itself.
    let _answer = send_following(client, probe, left).ok()?;
    moved_address(url)
}

/// What the body of the request just sent is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SentBody {
    /// No body.
    None,
    /// A body held in memory, which can be sent again.
    Resendable,
    /// A body read from a stream, which cannot be sent again.
    OneShot,
}

/// Whether `target` is the same party as `start`, the URL the chain began
/// with: same scheme, host (any case) and port, or the `http` to `https`
/// upgrade of the same host on the default ports (80 to 443).
#[must_use]
pub fn same_party(start: &Url, target: &Url) -> bool {
    let host = |url: &Url| url.host_str().map(str::to_ascii_lowercase);
    if host(start) != host(target) {
        return false;
    }
    if start.scheme() == target.scheme() {
        return start.port_or_known_default() == target.port_or_known_default();
    }
    start.scheme() == "http"
        && target.scheme() == "https"
        && start.port_or_known_default() == Some(80)
        && target.port_or_known_default() == Some(443)
}

fn identity_headers() -> [HeaderName; 2] {
    [
        ACCEPT_LANGUAGE,
        HeaderName::from_static(crate::client_identity::HEADER_NAME),
    ]
}

/// Removes from `headers` what must not leave for another party.
fn strip_for_other_party(headers: &mut HeaderMap) {
    for name in identity_headers() {
        headers.remove(name);
    }
    for name in [AUTHORIZATION, COOKIE, PROXY_AUTHORIZATION, WWW_AUTHENTICATE] {
        headers.remove(name);
    }
}

/// The method of the next hop and whether the body is dropped, or none when
/// `status` is not a redirection.
fn next_method(status: StatusCode, method: &Method) -> Option<(Method, bool)> {
    match status.as_u16() {
        303 => Some(if method == Method::HEAD {
            (Method::HEAD, true)
        } else {
            (Method::GET, true)
        }),
        301 | 302 if method == Method::POST => Some((Method::GET, true)),
        301 | 302 | 307 | 308 => Some((method.clone(), false)),
        _ => None,
    }
}

/// What to do after an answer.
#[derive(Debug, PartialEq, Eq)]
pub enum Step {
    /// Not a redirection, or one that must not be followed: the answer is
    /// the result.
    Done,
    /// Send this method (with the body, unless dropped) to this URL, with
    /// headers worked out for it.
    Hop {
        method: Method,
        url: Url,
        drop_body: bool,
        other_party: bool,
    },
}

/// Decides the next hop from the answer to a request. `start` is the URL
/// of the first request of the chain, `sent_url` and `method` the request
/// just answered, `authenticated` whether it carries an `Authorization`,
/// `body` what its body is.
#[must_use]
pub fn decide(
    start: &Url,
    sent_url: &Url,
    method: &Method,
    status: StatusCode,
    location: Option<&str>,
    authenticated: bool,
    body: SentBody,
) -> Step {
    let Some((next, drop_body)) = next_method(status, method) else {
        return Step::Done;
    };
    let Some(target) = location.and_then(|value| sent_url.join(value.trim()).ok()) else {
        return Step::Done;
    };
    if !matches!(target.scheme(), "http" | "https") {
        return Step::Done;
    }
    // Never down from `https` to `http`, whatever is sent.
    if target.scheme() == "http" && (sent_url.scheme() == "https" || start.scheme() == "https") {
        return Step::Done;
    }
    // Another address of our own service, reached from one of its
    // addresses: the same party (see the module documentation).
    let our_service =
        !same_party(start, &target) && crate::known_service::same_known_service(sent_url, &target);
    let (next, drop_body) = if our_service && status == StatusCode::MOVED_PERMANENTLY {
        (method.clone(), false)
    } else {
        (next, drop_body)
    };
    if !drop_body && body == SentBody::OneShot {
        return Step::Done;
    }
    let other_party = !same_party(start, &target) && !our_service;
    let plain_read = (method == Method::GET || method == Method::HEAD) && body == SentBody::None;
    if other_party && (authenticated || !plain_read) {
        return Step::Done;
    }
    Step::Hop {
        method: next,
        url: target,
        drop_body,
        other_party,
    }
}

fn without_fragment(url: &Url) -> Url {
    let mut url = url.clone();
    url.set_fragment(None);
    url
}

/// Sends `request` with `client` (which must have been built with
/// `redirect(Policy::none())`) and follows its redirections as described in
/// the module documentation. `overall` bounds the whole chain.
pub fn send_following(
    client: &Client,
    request: Request,
    overall: Duration,
) -> Result<Followed, RedirectError> {
    let started = Instant::now();
    // The address the caller asked for; the request goes to the new address
    // of our service at once when this process saw it move there.
    let asked = request.url().clone();
    let mut request = request;
    if let Some(target) = moved_address(&asked) {
        *request.url_mut() = target;
    }
    let start = request.url().clone();
    let mut method = request.method().clone();
    let mut url = start.clone();
    let mut chain: Vec<(Method, Url)> = vec![(method.clone(), without_fragment(&url))];
    // Whether the old address was already asked about a move (once a chain).
    let mut asked_about_a_move = false;
    // Whether every change of origin so far was a permanent redirection
    // within our service (or the `https` upgrade of the same host).
    let mut moved_for_good = true;
    let mut headers = request.headers().clone();
    // A copy kept for the hops: a body in memory is shared, not copied, so
    // nothing is duplicated when there is no redirection. None when the body
    // is a stream, which cannot be sent twice.
    let mut spare = request.try_clone();
    let mut body = match (request.body().is_some(), spare.is_some()) {
        (false, _) => SentBody::None,
        (true, true) => SentBody::Resendable,
        (true, false) => SentBody::OneShot,
    };
    let mut hops = 0;
    let mut request = Some(request);
    loop {
        let sent = match request.take() {
            Some(first) => first,
            None => {
                let left = overall.saturating_sub(started.elapsed());
                if left.is_zero() {
                    return Err(RedirectError::OutOfTime);
                }
                let mut next = Request::new(method.clone(), url.clone());
                *next.headers_mut() = headers.clone();
                if body == SentBody::Resendable {
                    *next.body_mut() = spare
                        .as_ref()
                        .and_then(Request::try_clone)
                        .and_then(|mut copy| copy.body_mut().take());
                }
                *next.timeout_mut() = Some(left);
                next
            }
        };
        let response = match client.execute(sent) {
            Ok(response) => response,
            Err(error) => {
                let replay = (!asked_about_a_move
                    && body == SentBody::Resendable
                    && broke_the_connection(&error)
                    && crate::known_service::is_known(&url)
                    && !crate::known_service::is_in_force(&url))
                .then(|| {
                    asked_about_a_move = true;
                    let left = overall
                        .saturating_sub(started.elapsed())
                        .min(DISCOVERY_LIMIT);
                    discover_move(client, &url, &headers, left)
                })
                .flatten();
                let Some(target) = replay else {
                    return Err(RedirectError::Transport(error));
                };
                // Sent once more, at the new address, with the same method,
                // headers and body.
                if hops >= MAX_REDIRECTIONS {
                    return Err(RedirectError::TooMany);
                }
                if chain
                    .iter()
                    .any(|(was, at)| *was == method && *at == target)
                {
                    return Err(RedirectError::Loop);
                }
                chain.push((method.clone(), target.clone()));
                hops += 1;
                url = target;
                continue;
            }
        };
        let location = response
            .headers()
            .get(LOCATION)
            .and_then(|value| value.to_str().ok());
        let step = decide(
            &start,
            &url,
            &method,
            response.status(),
            location,
            headers.contains_key(AUTHORIZATION),
            body,
        );
        let Step::Hop {
            method: next_method,
            url: next_url,
            drop_body,
            other_party,
        } = step
        else {
            let moved = (moved_for_good
                && !same_origin(&asked, &url)
                && response.status().is_success()
                && url.path() == asked.path()
                && url.query() == asked.query()
                && crate::known_service::is_in_force(&url)
                && (same_origin(&asked, &start)
                    || crate::known_service::same_known_service(&asked, &url)))
            .then(|| ServiceMove {
                from: asked.origin().ascii_serialization(),
                to: url.origin().ascii_serialization(),
            });
            if let Some(moved) = &moved {
                remember(moved);
            }
            return Ok(Followed { response, moved });
        };
        if hops >= MAX_REDIRECTIONS {
            return Err(RedirectError::TooMany);
        }
        // A fragment is never sent: `/a#1` and `/a#2` are the same request.
        let next_url = without_fragment(&next_url);
        if chain
            .iter()
            .any(|(was, at)| *was == next_method && *at == next_url)
        {
            return Err(RedirectError::Loop);
        }
        chain.push((next_method.clone(), next_url.clone()));
        hops += 1;
        if !same_origin(&url, &next_url) {
            let permanent = matches!(response.status().as_u16(), 301 | 308);
            moved_for_good &= permanent && !other_party;
        }
        if drop_body {
            body = SentBody::None;
            spare = None;
            for name in [
                TRANSFER_ENCODING,
                CONTENT_ENCODING,
                CONTENT_TYPE,
                CONTENT_LENGTH,
            ] {
                headers.remove(name);
            }
        }
        if other_party {
            strip_for_other_party(&mut headers);
        }
        method = next_method;
        url = next_url;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(text: &str) -> Url {
        Url::parse(text).unwrap()
    }

    /// A read is sent without a body, anything else with one.
    fn hop(status: u16, method: &Method, from: &str, location: &str, auth: bool) -> Step {
        let from = url(from);
        let body = if method == Method::GET || method == Method::HEAD {
            SentBody::None
        } else {
            SentBody::Resendable
        };
        decide(
            &from,
            &from,
            method,
            StatusCode::from_u16(status).unwrap(),
            Some(location),
            auth,
            body,
        )
    }

    #[test]
    fn the_same_party_is_the_same_origin_or_the_https_upgrade_of_the_host() {
        let start = url("https://portal.example.test/a");
        assert!(same_party(
            &start,
            &url("https://PORTAL.example.test:443/b")
        ));
        assert!(!same_party(
            &start,
            &url("https://www.portal.example.test/")
        ));
        assert!(!same_party(
            &start,
            &url("https://portal.example.test:8443/")
        ));
        assert!(!same_party(&start, &url("http://portal.example.test/")));
        let plain = url("http://portal.example.test/a");
        assert!(same_party(&plain, &url("https://portal.example.test/a")));
        assert!(!same_party(
            &plain,
            &url("https://portal.example.test:8443/a")
        ));
        assert!(!same_party(&plain, &url("https://other.example.test/a")));
        let dev = url("http://127.0.0.1:4700/a");
        assert!(!same_party(&dev, &url("https://127.0.0.1/a")));
    }

    #[test]
    fn an_old_domain_301_to_the_new_one_is_followed_without_a_token() {
        let step = hop(
            301,
            &Method::GET,
            "https://portal.old.test/api/v1/service",
            "https://portal.new.test/api/v1/service",
            false,
        );
        assert!(matches!(
            step,
            Step::Hop { ref method, other_party: true, .. } if method == Method::GET
        ));
    }

    #[test]
    fn http_to_https_and_www_changes_are_followed() {
        assert!(matches!(
            hop(
                301,
                &Method::GET,
                "http://p.test/x",
                "https://p.test/x",
                true
            ),
            Step::Hop {
                other_party: false,
                ..
            }
        ));
        assert!(matches!(
            hop(
                308,
                &Method::GET,
                "https://www.p.test/x",
                "https://p.test/x",
                false
            ),
            Step::Hop {
                other_party: true,
                ..
            }
        ));
        assert_eq!(
            hop(
                308,
                &Method::GET,
                "https://www.p.test/x",
                "https://p.test/x",
                true
            ),
            Step::Done
        );
    }

    #[test]
    fn an_authenticated_request_is_not_followed_to_another_party_nor_downgraded() {
        assert_eq!(
            hop(
                307,
                &Method::POST,
                "https://p.test/x",
                "https://q.test/x",
                true
            ),
            Step::Done
        );
        assert_eq!(
            hop(
                302,
                &Method::GET,
                "https://p.test/x",
                "http://p.test/x",
                true
            ),
            Step::Done
        );
    }

    #[test]
    fn methods_follow_the_rules_of_http() {
        let get = |step: Step| match step {
            Step::Hop {
                method, drop_body, ..
            } => (method, drop_body),
            Step::Done => panic!("not followed"),
        };
        let (from, to) = ("https://p.test/a", "/b");
        assert_eq!(
            get(hop(303, &Method::POST, from, to, true)),
            (Method::GET, true)
        );
        assert_eq!(
            get(hop(303, &Method::PUT, from, to, true)),
            (Method::GET, true)
        );
        assert_eq!(
            get(hop(303, &Method::HEAD, from, to, true)),
            (Method::HEAD, true)
        );
        assert_eq!(
            get(hop(301, &Method::POST, from, to, true)),
            (Method::GET, true)
        );
        assert_eq!(
            get(hop(302, &Method::POST, from, to, true)),
            (Method::GET, true)
        );
        assert_eq!(
            get(hop(301, &Method::PUT, from, to, true)),
            (Method::PUT, false)
        );
        assert_eq!(
            get(hop(307, &Method::POST, from, to, true)),
            (Method::POST, false)
        );
        assert_eq!(
            get(hop(308, &Method::PATCH, from, to, true)),
            (Method::PATCH, false)
        );
        assert_eq!(hop(304, &Method::GET, from, to, false), Step::Done);
        assert_eq!(hop(300, &Method::GET, from, to, false), Step::Done);
    }

    #[test]
    fn a_body_that_cannot_be_sent_again_stops_a_307() {
        let from = url("https://p.test/a");
        let step = decide(
            &from,
            &from,
            &Method::POST,
            StatusCode::TEMPORARY_REDIRECT,
            Some("/b"),
            false,
            SentBody::OneShot,
        );
        assert_eq!(step, Step::Done);
    }

    #[test]
    fn a_missing_or_foreign_location_is_not_followed() {
        let from = url("https://p.test/a");
        let status = StatusCode::FOUND;
        assert_eq!(
            decide(
                &from,
                &from,
                &Method::GET,
                status,
                None,
                false,
                SentBody::None
            ),
            Step::Done
        );
        assert_eq!(
            decide(
                &from,
                &from,
                &Method::GET,
                status,
                Some("ftp://p.test/"),
                false,
                SentBody::None
            ),
            Step::Done
        );
    }

    #[test]
    fn a_write_without_a_token_is_not_followed_to_another_party() {
        for status in [301, 302, 303, 307, 308] {
            for method in [Method::POST, Method::PUT, Method::PATCH, Method::DELETE] {
                for to in [
                    "https://q.test/api/v1/sign-in/verify",
                    "https://www.p.test/api/v1/sign-in/verify",
                    "https://p.test:8443/api/v1/sign-in/verify",
                ] {
                    assert_eq!(
                        hop(
                            status,
                            &method,
                            "https://p.test/api/v1/sign-in/verify",
                            to,
                            false
                        ),
                        Step::Done,
                        "{status} {method} {to}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_read_with_a_body_is_not_followed_to_another_party() {
        let from = url("https://p.test/a");
        let step = decide(
            &from,
            &from,
            &Method::GET,
            StatusCode::FOUND,
            Some("https://q.test/a"),
            false,
            SentBody::Resendable,
        );
        assert_eq!(step, Step::Done);
    }

    #[test]
    fn a_plain_read_follows_another_party_and_head_stays_head() {
        assert!(matches!(
            hop(308, &Method::HEAD, "https://p.test/a", "https://q.test/a", false),
            Step::Hop { ref method, other_party: true, .. } if method == Method::HEAD
        ));
    }

    #[test]
    fn https_is_never_downgraded_to_http() {
        for (from, to) in [
            ("https://p.test/a", "http://p.test/a"),
            ("https://p.test/a", "http://q.test/a"),
            ("https://p.test/a", "http://p.test:443/a"),
        ] {
            for method in [Method::GET, Method::HEAD, Method::POST] {
                assert_eq!(
                    hop(301, &method, from, to, false),
                    Step::Done,
                    "{from} {to}"
                );
                assert_eq!(hop(307, &method, from, to, true), Step::Done, "{from} {to}");
            }
        }
        // Nor later in a chain that began with `https`.
        let start = url("https://p.test/a");
        let sent = url("https://q.test/a");
        assert_eq!(
            decide(
                &start,
                &sent,
                &Method::GET,
                StatusCode::FOUND,
                Some("http://r.test/a"),
                false,
                SentBody::None,
            ),
            Step::Done
        );
    }

    #[test]
    fn the_same_party_keeps_every_method_and_the_https_upgrade() {
        assert!(matches!(
            hop(307, &Method::POST, "https://p.test/a", "/b", false),
            Step::Hop {
                other_party: false,
                drop_body: false,
                ..
            }
        ));
        assert!(matches!(
            hop(
                308,
                &Method::POST,
                "http://p.test/a",
                "https://p.test/a",
                true
            ),
            Step::Hop {
                other_party: false,
                drop_body: false,
                ..
            }
        ));
    }

    #[test]
    fn our_service_is_followed_with_its_token_and_any_method() {
        let from = "https://portal.planastro.space/api/v1/uploads";
        let to = "https://portal.omnastro.space/api/v1/uploads";
        for status in [301, 302, 307, 308] {
            for method in [Method::GET, Method::POST, Method::PUT, Method::DELETE] {
                assert!(
                    matches!(
                        hop(status, &method, from, to, true),
                        Step::Hop {
                            other_party: false,
                            ..
                        }
                    ),
                    "{status} {method}"
                );
            }
        }
        // Back from the new address to the old one too.
        assert!(matches!(
            hop(308, &Method::POST, to, from, true),
            Step::Hop { .. }
        ));
    }

    #[test]
    fn a_post_answered_301_by_our_service_stays_a_post_with_its_body() {
        let from = "https://portal.planastro.space/api/v1/sign-in/verify";
        let to = "https://portal.omnastro.space/api/v1/sign-in/verify";
        let step = hop(301, &Method::POST, from, to, false);
        assert!(matches!(
            step,
            Step::Hop { ref method, drop_body: false, other_party: false, .. } if method == Method::POST
        ));
        // A 302 keeps the usual rule, and a 301 within one origin too.
        assert!(matches!(
            hop(302, &Method::POST, from, to, false),
            Step::Hop { ref method, drop_body: true, .. } if method == Method::GET
        ));
        assert!(matches!(
            hop(301, &Method::POST, from, "/elsewhere", false),
            Step::Hop { ref method, drop_body: true, .. } if method == Method::GET
        ));
    }

    #[test]
    fn nothing_but_our_service_gets_the_token_or_a_write() {
        let from = "https://portal.planastro.space/x";
        for to in [
            "https://evil-omnastro.space/x",
            "https://portal.omnastro.space.evil.test/x",
            "https://portal.omnastro.space./x",
            "https://portal.omnastro.space:8443/x",
            "https://p\u{43e}rtal.omnastro.space/x",
            "https://evil.omnastro.space/x",
            "https://www.omnastro.space/x",
            "https://user:pw@portal.omnastro.space/x",
            // Another part of our service: the staging copy, downloads.
            "https://portal-staging.omnastro.space/x",
            "https://dl.omnastro.space/x",
        ] {
            assert_eq!(hop(308, &Method::GET, from, to, true), Step::Done, "{to}");
            assert_eq!(hop(307, &Method::POST, from, to, false), Step::Done, "{to}");
        }
    }

    #[test]
    fn our_service_is_never_followed_down_to_http() {
        for to in [
            "http://portal.omnastro.space/x",
            "http://portal.omnastro.space:443/x",
        ] {
            assert_eq!(
                hop(
                    301,
                    &Method::GET,
                    "https://portal.planastro.space/x",
                    to,
                    true
                ),
                Step::Done,
                "{to}"
            );
            assert_eq!(
                hop(
                    301,
                    &Method::GET,
                    "https://portal.planastro.space/x",
                    to,
                    false
                ),
                Step::Done,
                "{to}"
            );
        }
    }

    #[test]
    fn only_an_address_of_our_service_hands_the_token_on() {
        // From an address that is not ours (a private server, a mistyped
        // address) to ours: another party, as before.
        assert_eq!(
            hop(
                301,
                &Method::GET,
                "https://portal.example.test/x",
                "https://portal.omnastro.space/x",
                true
            ),
            Step::Done
        );
    }
}
