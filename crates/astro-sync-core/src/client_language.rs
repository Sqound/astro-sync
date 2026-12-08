//! The language Astro Sync is shown in, said to the Astro portal.
//!
//! Every request to the portal carries the standard `Accept-Language`
//! header, so that the service knows which language to answer in. The value
//! is one single BCP 47 tag (`fr`, `de`, `pt-BR`, `zh-Hans`, `zh-Hant`):
//! never a list, never a `q=` weight, at most [`MAX_CHARS`] characters, the
//! same rule as the mobile application. It is the language the window
//! shows now: the window tells the core at start-up and on every change
//! ([`set`]), so a change of language is followed without a restart. Until
//! the window has said (the command line, a request made before it is
//! up) it is English, the interface's own fallback language.
//!
//! Like `X-PlanAstro-Client` ([`crate::client_identity`]) it goes to the
//! portal only: the downloads of tools and of the reference catalogue go to
//! third parties, and the local network's devices, which must learn nothing
//! about the application. [`headers_for`] is the host guard.

use std::sync::RwLock;

use reqwest::Url;
use reqwest::header::{ACCEPT_LANGUAGE, HeaderMap, HeaderValue};

/// The longest header value the service reads.
pub const MAX_CHARS: usize = 35;

/// The language of the interface when nothing else is known.
pub const DEFAULT_TAG: &str = "en";

static CURRENT: RwLock<Option<String>> = RwLock::new(None);

/// Records the language the window now shows. `tag` is a tag such as `fr`,
/// `pt-BR` or `zh-Hant` (the case is put right); anything that is not one
/// single short BCP 47 tag is refused, and nothing changes. Returns whether
/// it was kept.
pub fn set(tag: &str) -> bool {
    match normalize(tag) {
        Some(tag) => {
            *CURRENT.write().unwrap_or_else(|e| e.into_inner()) = Some(tag);
            true
        }
        None => false,
    }
}

/// The language to announce now.
#[must_use]
pub fn tag() -> String {
    CURRENT
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
        .unwrap_or_else(|| DEFAULT_TAG.to_string())
}

/// `tag` as the one canonical short tag (language in lower case, script
/// with a capital, region in capitals), or none: a language of 2 or 3
/// letters, then an optional script of 4 letters, then an optional region
/// of 2 letters or 3 digits, joined by `-`, and no longer than
/// [`MAX_CHARS`]. A list, a `q=` weight, `_`, spaces: refused.
#[must_use]
pub fn normalize(tag: &str) -> Option<String> {
    let tag = tag.trim();
    if tag.is_empty() || tag.chars().count() > MAX_CHARS {
        return None;
    }
    let mut parts = tag.split('-');
    let language = parts.next()?;
    if !(2..=3).contains(&language.len()) || !language.chars().all(|c| c.is_ascii_alphabetic()) {
        return None;
    }
    let mut out = language.to_ascii_lowercase();
    let mut rest: Vec<&str> = parts.collect();
    if let Some(script) = rest
        .first()
        .copied()
        .filter(|part| part.len() == 4 && part.chars().all(|c| c.is_ascii_alphabetic()))
    {
        let mut chars = script.chars();
        let first = chars.next()?.to_ascii_uppercase();
        out.push('-');
        out.push(first);
        out.push_str(&chars.as_str().to_ascii_lowercase());
        rest.remove(0);
    }
    if let Some(region) = rest.first().copied().filter(|part| {
        (part.len() == 2 && part.chars().all(|c| c.is_ascii_alphabetic()))
            || (part.len() == 3 && part.chars().all(|c| c.is_ascii_digit()))
    }) {
        out.push('-');
        out.push_str(&region.to_ascii_uppercase());
        rest.remove(0);
    }
    rest.is_empty().then_some(out)
}

/// The header value for the language shown now.
#[must_use]
pub fn value() -> String {
    tag()
}

/// Whether `target` is on the portal's own origin: [`portal`] is the base
/// address the request is built from. Same scheme, host and port, or another
/// address of the same part of our own service ([`crate::known_service`]):
/// a client that first spoke to the old address of the service still
/// speaks to the service at the new one, after a move.
#[must_use]
pub fn same_portal(target: &Url, portal: &Url) -> bool {
    (target.scheme() == portal.scheme()
        && target.host_str().map(str::to_ascii_lowercase)
            == portal.host_str().map(str::to_ascii_lowercase)
        && target.port_or_known_default() == portal.port_or_known_default())
        || crate::known_service::same_known_service(target, portal)
}

/// The `Accept-Language` header for a request to `target`, or an empty map
/// when `target` is not on the portal's origin.
#[must_use]
pub fn headers_for(target: &Url, portal: &Url) -> HeaderMap {
    headers_for_tag(&tag(), target, portal)
}

fn headers_for_tag(tag: &str, target: &Url, portal: &Url) -> HeaderMap {
    let mut map = HeaderMap::new();
    if same_portal(target, portal)
        && let Ok(value) = HeaderValue::from_str(tag)
    {
        map.insert(ACCEPT_LANGUAGE, value);
    }
    map
}

/// Puts the header on a request that is about to leave, if it is bound for
/// the portal's origin and the caller did not state a language itself.
/// `portal` is the origin the client talks to: it is the one of the first
/// request the client sends, which is always to the portal.
pub(crate) fn stamp(request: &mut reqwest::blocking::Request, portal: &std::sync::OnceLock<Url>) {
    let portal = portal.get_or_init(|| request.url().clone());
    if request.headers().contains_key(ACCEPT_LANGUAGE) {
        return;
    }
    let map = headers_for(request.url(), portal);
    request.headers_mut().extend(map);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(text: &str) -> Url {
        Url::parse(text).unwrap()
    }

    #[test]
    fn the_canonical_tag_of_each_shipped_language() {
        for tag in [
            "en", "fr", "ja", "de", "es", "it", "pt-BR", "zh-Hans", "zh-Hant", "ru",
        ] {
            assert_eq!(normalize(tag).as_deref(), Some(tag));
        }
        assert_eq!(normalize("ZH-hant").as_deref(), Some("zh-Hant"));
        assert_eq!(normalize("pt-br").as_deref(), Some("pt-BR"));
        assert_eq!(normalize("es-419").as_deref(), Some("es-419"));
        assert_eq!(normalize("zh-Hant-TW").as_deref(), Some("zh-Hant-TW"));
    }

    #[test]
    fn a_list_a_weight_or_a_malformed_tag_is_refused() {
        for bad in [
            "",
            "e",
            "fran",
            "fr,en",
            "fr;q=0.8",
            "fr, en;q=0.5",
            "fr_CA",
            "fr CA",
            "fr-",
            "fr-C",
            "fr-CA-x",
            "*",
            "fr\r\nX-Evil: 1",
            "été",
            &format!("fr-{}", "a".repeat(40)),
        ] {
            assert_eq!(normalize(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn the_header_of_three_or_more_languages_is_one_tag_within_the_limit() {
        let portal = url("https://portal.example.test");
        let target = url("https://portal.example.test/api/v1/sessions");
        for tag in ["fr", "de", "pt-BR", "zh-Hans", "zh-Hant"] {
            let map = headers_for_tag(tag, &target, &portal);
            let value = map.get(ACCEPT_LANGUAGE).unwrap().to_str().unwrap();
            assert_eq!(value, tag);
            assert!(!value.contains(',') && !value.contains(';'));
            assert!(value.len() <= MAX_CHARS);
            assert_eq!(map.len(), 1);
        }
    }

    #[test]
    fn only_the_portals_own_origin_gets_the_header() {
        let portal = url("https://portal.example.test");
        for other in [
            "https://github.com/x/y/releases",
            "https://portal.example.test.evil.test/",
            "https://evil.test/portal.example.test",
            "https://sub.portal.example.test/",
            "http://portal.example.test/",
            "https://portal.example.test:8443/",
            "http://192.168.1.20:11111/",
            "http://127.0.0.1:4700/",
        ] {
            assert!(
                headers_for_tag("fr", &url(other), &portal).is_empty(),
                "{other}"
            );
        }
        // Nor another part of our own service.
        let ours = url("https://portal.planastro.space");
        assert!(
            headers_for_tag("fr", &url("https://portal-staging.omnastro.space/"), &ours).is_empty()
        );
        // Case of the host and the default port do not matter.
        assert!(
            !headers_for_tag("fr", &url("https://PORTAL.example.test:443/a"), &portal).is_empty()
        );
    }

    #[test]
    fn the_language_is_followed_and_a_bad_one_changes_nothing() {
        // The only test that touches the process-wide language.
        assert_eq!(tag(), DEFAULT_TAG);
        assert!(set("zh-Hant"));
        assert_eq!(value(), "zh-Hant");
        assert!(set("fr"));
        assert_eq!(value(), "fr");
        assert!(!set("fr,en;q=0.5"));
        assert_eq!(value(), "fr");
        let mut request = reqwest::blocking::Client::new()
            .get("https://portal.example.test/api/v1/service")
            .build()
            .unwrap();
        let pinned = std::sync::OnceLock::new();
        stamp(&mut request, &pinned);
        assert_eq!(request.headers().get(ACCEPT_LANGUAGE).unwrap(), "fr");
        // The client is now tied to the first origin it spoke to.
        let mut elsewhere = reqwest::blocking::Client::new()
            .get("https://github.com/x")
            .build()
            .unwrap();
        stamp(&mut elsewhere, &pinned);
        assert!(elsewhere.headers().get(ACCEPT_LANGUAGE).is_none());
    }

    #[test]
    fn a_client_of_the_old_address_still_speaks_to_the_new_one() {
        // The client first spoke to the old address of the service; the
        // service moved: the new address is still the portal.
        let old = url("https://portal.planastro.space");
        let new = url("https://portal.omnastro.space/api/v1/space");
        let map = headers_for_tag("fr", &new, &old);
        assert_eq!(map.get(ACCEPT_LANGUAGE).unwrap(), "fr");
        let back = headers_for_tag("fr", &old, &url("https://portal.omnastro.space"));
        assert_eq!(back.get(ACCEPT_LANGUAGE).unwrap(), "fr");
    }

    #[test]
    fn a_language_stated_by_the_caller_is_kept() {
        let mut request = reqwest::blocking::Client::new()
            .get("https://portal.example.test/x")
            .header(ACCEPT_LANGUAGE, "ja")
            .build()
            .unwrap();
        stamp(&mut request, &std::sync::OnceLock::new());
        assert_eq!(request.headers().get(ACCEPT_LANGUAGE).unwrap(), "ja");
    }
}
