//! Read-only CardDAV contact sync (RFC 6352): discovery from a server URL to
//! the user's address books, then per-book pulls through sync-collection
//! (RFC 6578) or, without a sync token, a PROPFIND etag listing, fetching
//! changed vCards with addressbook-multiget. Nothing is written back to the
//! server.
//!
//! The WebDAV plumbing (HTTP transport, multistatus parser, href helpers) is
//! shared with [`crate::caldav`].

pub mod discovery;
pub mod sync;
pub mod task;
pub mod vcard;

use crate::error::CoreError;

pub fn err(msg: impl Into<String>) -> CoreError {
    CoreError::CardDav(msg.into())
}

/// Failures from the shared WebDAV layer read as CardDAV errors here.
pub(crate) fn as_carddav(e: CoreError) -> CoreError {
    match e {
        CoreError::CalDav(m) => CoreError::CardDav(m),
        other => other,
    }
}

/// A typed server URL, trimmed, with https:// assumed when no scheme is given.
pub fn normalize_url(url: &str) -> Option<String> {
    let url = url.trim();
    if url.is_empty() {
        return None;
    }
    Some(if url.contains("://") {
        url.to_string()
    } else {
        format!("https://{url}")
    })
}

/// Origin of a typed DAV server URL, including scheme and effective port.
pub fn origin_of(url: &str) -> Option<String> {
    let url = crate::caldav::http::parse_dav_url(&normalize_url(url)?)?;
    Some(url.origin().ascii_serialization())
}

pub fn same_server(target: &str, configured: &str) -> bool {
    use crate::caldav::http::{parse_dav_url, trusted_destination};

    let (Some(base), Some(target)) = (parse_dav_url(configured), parse_dav_url(target)) else {
        return false;
    };
    base.scheme() == "https"
        && target.scheme() == "https"
        && trusted_destination(&base, &target, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_typed_urls() {
        assert_eq!(normalize_url("  "), None);
        assert_eq!(
            normalize_url(" dav.example.com/ ").as_deref(),
            Some("https://dav.example.com/")
        );
        assert_eq!(
            origin_of("HTTP://Cloud.Example.org:8443/remote.php/dav").as_deref(),
            Some("http://cloud.example.org:8443")
        );
        assert_eq!(origin_of(""), None);
    }

    #[test]
    fn reuse_is_limited_to_configured_origin_and_known_providers() {
        for (target, configured, allowed) in [
            (
                "https://dav.example.org:443/path",
                "https://dav.example.org",
                true,
            ),
            (
                "https://dav.example.org:8443",
                "https://dav.example.org",
                false,
            ),
            ("http://dav.example.org", "https://dav.example.org", false),
            ("http://dav.example.org", "http://dav.example.org", false),
            ("https://dav.example.org", "https://example.org", false),
            (
                "https://contacts.example.org",
                "https://calendar.example.org",
                false,
            ),
            ("https://example2.co.uk", "https://example.co.uk", false),
            (
                "https://carddav.fastmail.com",
                "https://caldav.fastmail.com",
                true,
            ),
            (
                "https://contacts.icloud.com",
                "https://p42-caldav.icloud.com",
                true,
            ),
        ] {
            assert_eq!(same_server(target, configured), allowed, "{target}");
        }
    }
}
