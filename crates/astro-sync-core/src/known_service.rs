//! The addresses of our own service, compiled in: the only other origins a
//! request that carries a token or a body may follow a redirection to.
//!
//! The service moves from `planastro.space` to `omnastro.space`: the old
//! address answers `301` to the new one. A request of Astro Sync that still
//! goes to the old address (the address saved on the computer) must reach
//! the new one with its token, its body and its method, or the sign-in by
//! code, the uploads and every read of the space stop working. Any other
//! origin keeps the rule of [`crate::portal_redirect`]: nothing that is for
//! the service alone leaves for it.
//!
//! The list is a list of **exact host names**, with no wildcard, each tied to
//! the service it serves: a redirection is followed as "the same service"
//! only from one host of a service to another host of **the same service**
//! (the portal to the portal, never the portal to its staging copy), and only
//! over `https` on the default port. The host name is compared after the URL
//! parser has put it in its canonical form (lower case, IDNA): what is
//! compared is the name the client would actually connect to.
//!
//! Each host is also marked **in force** or not. A redirection is followed
//! both ways between two hosts of the same service, but the address saved on
//! the computer (and the move remembered by the process,
//! [`crate::portal_redirect`]) only ever follows it **to a host in force**
//! (`omnastro.space`): a `301` from the new domain back to the old one is
//! followed for that request and never kept.
//!
//! | Address | Decision |
//! |---|---|
//! | `https://portal.omnastro.space`, `https://PORTAL.OmnAstro.space:443` | known (case and the default port do not matter) |
//! | `http://portal.omnastro.space` | not known (`http`) |
//! | `https://portal.omnastro.space:8443` | not known (another port) |
//! | `https://portal.omnastro.space.` (final dot) | not known: the list has no final dot, and the certificate and the saved address would not be the canonical ones |
//! | `https://evil-omnastro.space`, `https://omnastro.space.evil.test`, `https://xportal.omnastro.space` | not known (another registrable domain, label boundary) |
//! | `https://evil.omnastro.space`, `https://omnastro.space`, `https://www.omnastro.space`, `https://dl.omnastro.space` | not known (ours, but not a host of the service) |
//! | `https://pоrtal.omnastro.space` (Cyrillic `о`) | not known (IDNA gives `xn--...`) |
//! | `https://user:secret@portal.omnastro.space` | not known (credentials in the address) |
//! | an IP address | not known |
//!
//! The download host (`dl.*`) is not in the list: no request that carries a
//! token or a body goes there, and the downloads of tools keep a policy of
//! their own (`tools`).
//!
//! Tests that run local servers register loopback origins of their own
//! (`trust_loopback_for_tests`, compiled only for the tests and the
//! `test-support` feature, never in the shipped program): only `127.0.0.1`,
//! `::1` or `localhost` can be registered, so nothing outside the computer is
//! ever trusted that way.

#[cfg(any(test, feature = "test-support"))]
use std::sync::RwLock;

use reqwest::Url;

/// One host of the service, which part of the service it is, and whether it
/// is the address in force (the one a saved address may move to).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KnownHost {
    pub host: &'static str,
    pub service: &'static str,
    pub in_force: bool,
}

/// Our service's hosts: the portal and its staging copy, under the new domain
/// (in force) and the old one. Exact names, no wildcard.
pub const KNOWN_SERVICE_HOSTS: &[KnownHost] = &[
    KnownHost {
        host: "portal.omnastro.space",
        service: "portal",
        in_force: true,
    },
    KnownHost {
        host: "portal.planastro.space",
        service: "portal",
        in_force: false,
    },
    KnownHost {
        host: "portal-staging.omnastro.space",
        service: "portal-staging",
        in_force: true,
    },
    KnownHost {
        host: "portal-staging.planastro.space",
        service: "portal-staging",
        in_force: false,
    },
];

/// Which service an origin belongs to, and whether it is in force.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Service {
    Compiled(&'static str),
    #[cfg(any(test, feature = "test-support"))]
    Test(usize),
}

/// Loopback origins registered by tests, each group one service: the
/// origins in force, then the others.
#[cfg(any(test, feature = "test-support"))]
#[allow(clippy::type_complexity)]
static TEST_ORIGINS: RwLock<Vec<(Vec<String>, Vec<String>)>> = RwLock::new(Vec::new());

fn compiled(url: &Url) -> Option<&'static KnownHost> {
    if url.scheme() != "https"
        || url.port_or_known_default() != Some(443)
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return None;
    }
    let host = url.host_str()?;
    KNOWN_SERVICE_HOSTS.iter().find(|known| known.host == host)
}

#[cfg(any(test, feature = "test-support"))]
fn origin_of(url: &Url) -> Option<String> {
    let origin = url.origin();
    origin.is_tuple().then(|| origin.ascii_serialization())
}

/// The service of `url` and whether `url` is in force.
fn service_of(url: &Url) -> Option<(Service, bool)> {
    if let Some(known) = compiled(url) {
        return Some((Service::Compiled(known.service), known.in_force));
    }
    #[cfg(any(test, feature = "test-support"))]
    {
        if !url.username().is_empty() || url.password().is_some() {
            return None;
        }
        let origin = origin_of(url)?;
        let groups = TEST_ORIGINS
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for (index, (in_force, others)) in groups.iter().enumerate() {
            if in_force.contains(&origin) {
                return Some((Service::Test(index), true));
            }
            if others.contains(&origin) {
                return Some((Service::Test(index), false));
            }
        }
    }
    None
}

/// Whether `url` is an address of our service (see the module documentation
/// for what matches).
#[must_use]
pub fn is_known(url: &Url) -> bool {
    service_of(url).is_some()
}

/// Whether `url` is an address of our service **in force**: the only kind
/// of address a saved address, or the move a process remembers, may follow.
#[must_use]
pub fn is_in_force(url: &Url) -> bool {
    service_of(url).is_some_and(|(_, in_force)| in_force)
}

/// [`is_in_force`] for an address as it is saved. Anything that does not
/// parse is not.
#[must_use]
pub fn is_in_force_text(text: &str) -> bool {
    Url::parse(text.trim()).is_ok_and(|url| is_in_force(&url))
}

/// Whether `left` and `right` are two addresses of the same part of our
/// service: a request may follow a redirection from one to the other with
/// its token and its body.
#[must_use]
pub fn same_known_service(left: &Url, right: &Url) -> bool {
    match (service_of(left), service_of(right)) {
        (Some((left, _)), Some((right, _))) => left == right,
        _ => false,
    }
}

/// [`same_known_service`] for two addresses as they are saved (an origin,
/// perhaps with a final `/`). Anything that does not parse is not known.
#[must_use]
pub fn same_known_service_text(left: &str, right: &str) -> bool {
    match (Url::parse(left.trim()), Url::parse(right.trim())) {
        (Ok(left), Ok(right)) => same_known_service(&left, &right),
        _ => false,
    }
}

/// The other compiled addresses of the same part of our service as `saved`
/// (an address as it is saved), each written both ways a keyring account
/// may hold it (`https://host` and `https://host/`). Empty when `saved` is
/// not one of our addresses (a private server). What a keyring entry may be
/// left under after a move ([`crate::space::adopt_moved_service`]).
#[must_use]
pub fn other_addresses(saved: &str) -> Vec<String> {
    let Ok(url) = Url::parse(saved.trim()) else {
        return Vec::new();
    };
    let Some(saved_host) = compiled(&url) else {
        return Vec::new();
    };
    KNOWN_SERVICE_HOSTS
        .iter()
        .filter(|known| known.service == saved_host.service && known.host != saved_host.host)
        .flat_map(|known| {
            [
                format!("https://{}", known.host),
                format!("https://{}/", known.host),
            ]
        })
        .collect()
}

/// For tests that run local servers: makes `in_force` and `others` (each
/// `http` or `https`, on `127.0.0.1`, `[::1]` or `localhost`) one service of
/// the list, the first ones in force. Anything else is refused, so this can
/// never trust a host outside the computer. Registrations add up and are
/// never removed: tests running side by side each use their own ports.
/// Compiled only for the tests (`test-support`), never in the shipped
/// program.
#[cfg(any(test, feature = "test-support"))]
pub fn trust_loopback_for_tests(in_force: &[&str], others: &[&str]) -> Result<(), String> {
    let check = |texts: &[&str]| -> Result<Vec<String>, String> {
        let mut group = Vec::new();
        for text in texts {
            let url = Url::parse(text).map_err(|error| format!("{text}: {error}"))?;
            let loopback = matches!(url.host_str(), Some("127.0.0.1" | "[::1]" | "localhost"));
            if !loopback || !matches!(url.scheme(), "http" | "https") {
                return Err(format!("{text}: only a loopback origin can be trusted"));
            }
            group.push(origin_of(&url).ok_or_else(|| format!("{text}: no origin"))?);
        }
        Ok(group)
    };
    let group = (check(in_force)?, check(others)?);
    TEST_ORIGINS
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .push(group);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn known(text: &str) -> bool {
        Url::parse(text).is_ok_and(|url| is_known(&url))
    }

    #[test]
    fn our_service_hosts_are_known_over_https_on_the_default_port() {
        for text in [
            "https://portal.omnastro.space",
            "https://portal.planastro.space/api/v1/service",
            "https://portal-staging.omnastro.space",
            "https://portal-staging.planastro.space",
            "https://PORTAL.OmnAstro.SPACE/",
            "https://portal.omnastro.space:443/",
        ] {
            assert!(known(text), "{text}");
        }
    }

    #[test]
    fn nothing_else_is_known() {
        for text in [
            "http://portal.omnastro.space",
            "http://portal.omnastro.space:443",
            "https://portal.omnastro.space:8443",
            "https://portal.omnastro.space.",
            "https://portal.omnastro.space./api",
            "https://evil-omnastro.space",
            "https://portal.evil-omnastro.space",
            "https://omnastro.space.evil.test",
            "https://portal.omnastro.space.evil.test",
            "https://xportal.omnastro.space",
            "https://portal.omnastro.spacex",
            "https://evil.omnastro.space",
            "https://evil.portal.omnastro.space",
            "https://omnastro.space",
            "https://www.omnastro.space",
            "https://planastro.space",
            "https://www.planastro.space",
            "https://omnastro.app",
            "https://dl.omnastro.space/x",
            "https://dl.planastro.space/x",
            // Cyrillic о instead of the Latin o.
            "https://p\u{43e}rtal.omnastro.space",
            "https://portal.omn\u{430}stro.space",
            "https://user:secret@portal.omnastro.space",
            "https://user@portal.omnastro.space",
            "https://127.0.0.1",
            "https://[::1]",
            "ftp://portal.omnastro.space",
        ] {
            assert!(!known(text), "{text}");
        }
    }

    #[test]
    fn a_host_is_compared_in_its_canonical_form() {
        // Full-width letters are mapped by IDNA to the plain ones: the client
        // connects to the plain name, so it is the same host.
        let wide = Url::parse("https://portal.\u{ff4f}mnastro.space/").unwrap();
        assert_eq!(wide.host_str(), Some("portal.omnastro.space"));
        assert!(is_known(&wide));
        for text in [
            "https://portal%2eomnastro.space/",
            "https://portal%2Eomnastro%2Espace/",
            "https://portal\u{3002}omnastro.space/",
            "https://\u{ff50}\u{ff4f}rtal.omnastro.space/",
        ] {
            let url = Url::parse(text).unwrap();
            assert_eq!(url.host_str(), Some("portal.omnastro.space"), "{text}");
            assert!(is_known(&url), "{text}");
        }
        let idn = Url::parse("https://p\u{43e}rtal.omnastro.space/").unwrap();
        assert!(idn.host_str().unwrap().starts_with("xn--"));
    }

    #[test]
    fn only_hosts_of_the_same_service_are_the_same_service() {
        let url = |text: &str| Url::parse(text).unwrap();
        let old = url("https://portal.planastro.space/api/v1/service");
        let new = url("https://portal.omnastro.space/api/v1/service");
        assert!(same_known_service(&old, &new));
        assert!(same_known_service(&new, &new));
        assert!(!same_known_service(
            &old,
            &url("https://portal-staging.omnastro.space/")
        ));
        assert!(!same_known_service(
            &old,
            &url("https://dl.omnastro.space/")
        ));
        assert!(!same_known_service(
            &old,
            &url("https://evil-omnastro.space/")
        ));
        assert!(same_known_service_text(
            "https://portal.planastro.space/",
            " https://portal.omnastro.space"
        ));
        assert!(!same_known_service_text(
            "https://portal.planastro.space",
            "not an address"
        ));
    }

    #[test]
    fn only_the_new_domain_is_in_force() {
        let url = |text: &str| Url::parse(text).unwrap();
        assert!(is_in_force(&url(
            "https://portal.omnastro.space/api/v1/service"
        )));
        assert!(is_in_force(&url("https://portal-staging.omnastro.space")));
        assert!(is_in_force_text(" https://PORTAL.omnastro.space/ "));
        for text in [
            "https://portal.planastro.space",
            "https://portal-staging.planastro.space",
            "http://portal.omnastro.space",
            "https://portal.omnastro.space:8443",
            "https://evil.omnastro.space",
        ] {
            assert!(!is_in_force(&url(text)), "{text}");
        }
        assert!(!is_in_force_text("not an address"));
    }

    #[test]
    fn the_other_addresses_of_a_saved_one_are_those_of_its_own_part() {
        assert_eq!(
            other_addresses("https://portal.omnastro.space/"),
            [
                "https://portal.planastro.space",
                "https://portal.planastro.space/"
            ]
        );
        assert_eq!(
            other_addresses("https://portal.planastro.space"),
            [
                "https://portal.omnastro.space",
                "https://portal.omnastro.space/"
            ]
        );
        assert_eq!(
            other_addresses("https://portal-staging.omnastro.space"),
            [
                "https://portal-staging.planastro.space",
                "https://portal-staging.planastro.space/"
            ]
        );
        assert!(other_addresses("https://portal.example.test").is_empty());
        assert!(other_addresses("http://portal.omnastro.space").is_empty());
        assert!(other_addresses("").is_empty());
    }

    #[test]
    fn tests_can_only_trust_loopback_origins() {
        assert!(trust_loopback_for_tests(&["https://portal.example.test"], &[]).is_err());
        assert!(trust_loopback_for_tests(&[], &["http://192.168.1.2:80"]).is_err());
        assert!(trust_loopback_for_tests(&["http://127.0.0.1:1"], &["http://evil.test"]).is_err());
        trust_loopback_for_tests(&["http://localhost:3"], &["http://127.0.0.1:2"]).unwrap();
        let url = |text: &str| Url::parse(text).unwrap();
        assert!(same_known_service(
            &url("http://127.0.0.1:2/a"),
            &url("http://localhost:3/b")
        ));
        assert!(is_in_force(&url("http://localhost:3/b")));
        assert!(!is_in_force(&url("http://127.0.0.1:2/a")));
        assert!(!same_known_service(
            &url("http://127.0.0.1:2/a"),
            &url("http://127.0.0.1:4/b")
        ));
        assert!(!same_known_service(
            &url("http://127.0.0.1:2/a"),
            &url("https://portal.omnastro.space/")
        ));
    }
}
