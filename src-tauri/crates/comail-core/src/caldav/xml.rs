//! WebDAV 207 multistatus parsing (namespace-agnostic: servers use `D:`,
//! `d:`, default namespaces, `C:`/`caldav:` interchangeably, so elements are
//! matched by local name only) plus the small XML request bodies we send.
//! CardDAV (`crate::carddav`) shares this parser and the HTTP layer.

use crate::error::Result;
use quick_xml::events::Event;
use quick_xml::name::{Namespace, ResolveResult};
use quick_xml::reader::NsReader;
use std::collections::HashSet;

use super::err;

/// One <response> inside a multistatus.
#[derive(Debug, Clone, Default)]
pub struct DavItem {
    pub href: String,
    /// Per-response status ("HTTP/1.1 404 Not Found" -> 404); 200 when only
    /// propstat statuses are present and one of them is 2xx.
    pub status: u16,
    /// Resource-level status. A missing property is not a missing resource.
    pub response_status: Option<u16>,
    pub saw_resourcetype: bool,
    pub etag: Option<String>,
    pub calendar_data: Option<String>,
    // -- discovery props --
    pub displayname: Option<String>,
    pub color: Option<String>,
    pub current_user_principal: Option<String>,
    pub calendar_home_set: Option<String>,
    pub is_calendar: bool,
    pub supports_vevent: bool,
    /// whether a supported-calendar-component-set was present at all (absent
    /// means the server didn't say; treat as VEVENT-capable)
    pub saw_component_set: bool,
    pub ctag: Option<String>,
    pub sync_token: Option<String>,
    // -- CardDAV --
    pub address_data: Option<String>,
    pub addressbook_home_set: Option<String>,
    pub is_addressbook: bool,
    /// `<collection/>` in resourcetype: a folder, not a vCard resource.
    pub is_collection: bool,
}

/// The whole multistatus: items + top-level sync-token (RFC 6578).
#[derive(Debug, Clone, Default)]
pub struct Multistatus {
    pub items: Vec<DavItem>,
    /// A provider can report an expired token inside the multistatus.
    pub invalid_sync_token: bool,
    pub sync_token: Option<String>,
}

fn local_name(qname: &[u8]) -> String {
    let s = String::from_utf8_lossy(qname);
    s.rsplit(':').next().unwrap_or(&s).to_ascii_lowercase()
}

fn parse_status_line(s: &str) -> u16 {
    s.split_whitespace()
        .nth(1)
        .and_then(|c| c.parse().ok())
        .unwrap_or(0)
}

/// A well-formed 207 can report failures for individual resources and properties.
/// Use only successful property blocks, even when the status follows the values.
pub fn parse_multistatus(body: &str) -> Result<Multistatus> {
    let mut reader = NsReader::from_str(body);
    reader.config_mut().expand_empty_elements = true;

    let mut out = Multistatus::default();
    let mut root_seen = false;
    let mut path: Vec<String> = Vec::new();
    let mut value = String::new();
    let mut item = DavItem::default();
    let mut propstat_status = None;
    let mut properties: Vec<(String, String)> = Vec::new();
    loop {
        match reader.read_event().map_err(|e| err(format!("xml: {e}")))? {
            Event::Start(e) => {
                let name = local_name(e.name().as_ref());
                let parent = path.last().map(String::as_str);
                if path.is_empty() {
                    let (namespace, _) = reader.resolver().resolve_element(e.name());
                    if root_seen
                        || name != "multistatus"
                        || namespace != ResolveResult::Bound(Namespace(b"DAV:"))
                    {
                        return Err(err("expected a DAV multistatus response"));
                    }
                    root_seen = true;
                } else if name == "valid-sync-token" && parent == Some("error") {
                    out.invalid_sync_token = true;
                } else if name == "response" {
                    if path.len() != 1 {
                        return Err(err("unexpected nested DAV response"));
                    }
                    item = DavItem::default();
                } else if name == "propstat" && parent == Some("response") {
                    properties.clear();
                    propstat_status = None;
                } else if name == "comp" && parent == Some("supported-calendar-component-set") {
                    for attr in e.attributes() {
                        let attr = attr.map_err(|e| err(format!("xml attribute: {e}")))?;
                        if local_name(attr.key.as_ref()) == "name"
                            && attr.value.eq_ignore_ascii_case(b"VEVENT")
                        {
                            properties.push(("vevent".into(), String::new()));
                        }
                    }
                }
                path.push(name);
                value.clear();
            }
            Event::Text(t) => {
                let decoded = t.decode().map_err(|e| err(format!("xml text: {e}")))?;
                if path.is_empty() && !decoded.trim().is_empty() {
                    return Err(err("unexpected text outside DAV multistatus"));
                }
                value.push_str(&decoded);
            }
            Event::GeneralRef(r) => value.push_str(
                &crate::preview::xml_entity(&r).ok_or_else(|| err(format!("xml entity: {r:?}")))?,
            ),
            Event::CData(t) => {
                value.push_str(&t.decode().map_err(|e| err(format!("xml text: {e}")))?)
            }
            Event::End(_) => {
                let name = path.pop().ok_or_else(|| err("unmatched DAV end tag"))?;
                let parent = path.last().map(String::as_str);
                let text = value.trim();
                match (name.as_str(), parent) {
                    ("response", Some("multistatus")) => {
                        if item.href.is_empty() || item.status == 0 {
                            return Err(err("DAV response missing href or status"));
                        }
                        out.items.push(std::mem::take(&mut item));
                    }
                    ("href", Some("response")) => {
                        if !item.href.is_empty() {
                            return Err(err("ambiguous DAV response href"));
                        }
                        item.href = text.to_string();
                    }
                    ("status", Some("response" | "propstat")) => {
                        let code = parse_status_line(text);
                        if !(100..600).contains(&code) {
                            return Err(err("invalid DAV status"));
                        }
                        if parent == Some("response") {
                            if item.response_status.replace(code).is_some() {
                                return Err(err("duplicate DAV response status"));
                            }
                            item.status = code;
                        } else if propstat_status.replace(code).is_some() {
                            return Err(err("duplicate DAV property status"));
                        }
                    }
                    ("propstat", Some("response")) => {
                        let code = propstat_status
                            .take()
                            .ok_or_else(|| err("DAV properties missing status"))?;
                        if item.response_status.is_none()
                            && (item.status == 0 || (200..300).contains(&code))
                        {
                            item.status = code;
                        }
                        if (200..300).contains(&code) {
                            for (property, value) in properties.drain(..) {
                                item.set_property(&property, value);
                            }
                        }
                    }
                    ("sync-token", Some("multistatus")) => {
                        if text.is_empty() || out.sync_token.replace(text.to_owned()).is_some() {
                            return Err(err("invalid DAV sync token"));
                        }
                    }
                    (
                        "href",
                        Some(
                            wrapper @ ("current-user-principal"
                            | "calendar-home-set"
                            | "addressbook-home-set"),
                        ),
                    ) => {
                        properties.push((wrapper.to_owned(), text.to_owned()));
                    }
                    ("calendar" | "collection" | "addressbook", Some("resourcetype")) => {
                        properties.push((name, String::new()));
                    }
                    (
                        "current-user-principal" | "calendar-home-set" | "addressbook-home-set",
                        _,
                    ) => {}
                    (_, Some("prop")) => properties.push((name, text.to_owned())),
                    _ => {}
                }
                value.clear();
            }
            Event::Eof => break,
            _ => {}
        }
    }
    if !root_seen || !path.is_empty() {
        return Err(err("incomplete DAV multistatus"));
    }
    Ok(out)
}

impl DavItem {
    fn set_property(&mut self, name: &str, value: String) {
        match name {
            "getetag" if !value.is_empty() => self.etag = Some(value),
            "calendar-data" => self.calendar_data = Some(value),
            "address-data" => self.address_data = Some(value),
            "displayname" if !value.is_empty() => self.displayname = Some(value),
            "calendar-color" if !value.is_empty() => self.color = Some(value),
            "current-user-principal" if !value.is_empty() => {
                self.current_user_principal = Some(value)
            }
            "calendar-home-set" if !value.is_empty() => self.calendar_home_set = Some(value),
            "addressbook-home-set" if !value.is_empty() => self.addressbook_home_set = Some(value),
            "getctag" if !value.is_empty() => self.ctag = Some(value),
            "sync-token" if !value.is_empty() => self.sync_token = Some(value),
            "resourcetype" => self.saw_resourcetype = true,
            "calendar" => self.is_calendar = true,
            "collection" => self.is_collection = true,
            "addressbook" => self.is_addressbook = true,
            "supported-calendar-component-set" => self.saw_component_set = true,
            "vevent" => self.supports_vevent = true,
            _ => {}
        }
    }

    pub fn is_vevent_calendar(&self) -> bool {
        self.is_calendar && (self.supports_vevent || !self.saw_component_set)
    }
}

impl Multistatus {
    /// Match each requested resource exactly once before trusting a multiget.
    pub(crate) fn requested_items(self, hrefs: &[String]) -> Result<Vec<DavItem>> {
        let mut missing: HashSet<_> = hrefs.iter().map(String::as_str).collect();
        for item in &self.items {
            if !missing.remove(super::sync::href_path(&item.href).as_str()) {
                return Err(err("unexpected or duplicate resource in DAV multiget"));
            }
        }
        if !missing.is_empty() {
            return Err(err("DAV multiget omitted a requested resource"));
        }
        Ok(self.items)
    }
}

// ---------- request bodies (we control these; templates are fine) ----------

pub fn propfind_principal() -> String {
    r#"<?xml version="1.0" encoding="utf-8"?>
<d:propfind xmlns:d="DAV:"><d:prop><d:current-user-principal/><d:resourcetype/></d:prop></d:propfind>"#
        .into()
}

pub fn propfind_home_set() -> String {
    r#"<?xml version="1.0" encoding="utf-8"?>
<d:propfind xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav"><d:prop><c:calendar-home-set/></d:prop></d:propfind>"#
        .into()
}

pub fn propfind_collections() -> String {
    r#"<?xml version="1.0" encoding="utf-8"?>
<d:propfind xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav" xmlns:cs="http://calendarserver.org/ns/" xmlns:a="http://apple.com/ns/ical/">
<d:prop><d:resourcetype/><d:displayname/><a:calendar-color/><c:supported-calendar-component-set/><cs:getctag/><d:sync-token/><d:current-user-privilege-set/></d:prop>
</d:propfind>"#
        .into()
}

pub fn propfind_ctag() -> String {
    r#"<?xml version="1.0" encoding="utf-8"?>
<d:propfind xmlns:d="DAV:" xmlns:cs="http://calendarserver.org/ns/"><d:prop><cs:getctag/><d:sync-token/></d:prop></d:propfind>"#
        .into()
}

pub fn report_sync_collection(token: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<d:sync-collection xmlns:d="DAV:"><d:sync-token>{}</d:sync-token><d:sync-level>1</d:sync-level><d:prop><d:getetag/></d:prop></d:sync-collection>"#,
        xml_escape(token)
    )
}

/// Lists every VEVENT resource in a collection (etags only). Deliberately
/// unbounded: a time-range filter would leave events outside the window
/// unsynced forever, since the incremental sync-collection pass that follows
/// only ever reports *changes* to what the initial pull already saw.
pub fn report_calendar_query() -> String {
    r#"<?xml version="1.0" encoding="utf-8"?>
<c:calendar-query xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav">
<d:prop><d:getetag/></d:prop>
<c:filter><c:comp-filter name="VCALENDAR"><c:comp-filter name="VEVENT"/></c:comp-filter></c:filter>
</c:calendar-query>"#
        .into()
}

pub fn report_multiget(hrefs: &[String]) -> String {
    let hrefs_xml: String = hrefs
        .iter()
        .map(|h| format!("<d:href>{}</d:href>", xml_escape(h)))
        .collect();
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<c:calendar-multiget xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav">
<d:prop><d:getetag/><c:calendar-data/></d:prop>{hrefs_xml}
</c:calendar-multiget>"#
    )
}

// ---------- CardDAV (RFC 6352) ----------

pub fn propfind_addressbook_home_set() -> String {
    r#"<?xml version="1.0" encoding="utf-8"?>
<d:propfind xmlns:d="DAV:" xmlns:card="urn:ietf:params:xml:ns:carddav"><d:prop><card:addressbook-home-set/></d:prop></d:propfind>"#
        .into()
}

pub fn propfind_addressbooks() -> String {
    r#"<?xml version="1.0" encoding="utf-8"?>
<d:propfind xmlns:d="DAV:" xmlns:cs="http://calendarserver.org/ns/">
<d:prop><d:resourcetype/><d:displayname/><cs:getctag/><d:sync-token/></d:prop>
</d:propfind>"#
        .into()
}

/// Depth:1 listing of a collection's members with their etags - the full
/// listing CardDAV falls back to when sync-collection is unavailable.
pub fn propfind_etags() -> String {
    r#"<?xml version="1.0" encoding="utf-8"?>
<d:propfind xmlns:d="DAV:"><d:prop><d:resourcetype/><d:getetag/></d:prop></d:propfind>"#
        .into()
}

pub fn report_addressbook_multiget(hrefs: &[String]) -> String {
    let hrefs_xml: String = hrefs
        .iter()
        .map(|h| format!("<d:href>{}</d:href>", xml_escape(h)))
        .collect();
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<card:addressbook-multiget xmlns:d="DAV:" xmlns:card="urn:ietf:params:xml:ns:carddav">
<d:prop><d:getetag/><card:address-data/></d:prop>{hrefs_xml}
</card:addressbook-multiget>"#
    )
}

pub fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Google style: `D:` prefixes, principal discovery.
    const GOOGLE_PRINCIPAL: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<D:multistatus xmlns:D="DAV:">
 <D:response>
  <D:href>/caldav/v2/</D:href>
  <D:propstat>
   <D:status>HTTP/1.1 200 OK</D:status>
   <D:prop>
    <D:current-user-principal><D:href>/caldav/v2/bd%40nextwaves.com/user</D:href></D:current-user-principal>
    <D:resourcetype><D:principal/></D:resourcetype>
   </D:prop>
  </D:propstat>
 </D:response>
</D:multistatus>"#;

    /// SabreDAV style: default `d:`/`cal:` prefixes, collection listing.
    const SABRE_COLLECTIONS: &str = r#"<?xml version="1.0"?>
<d:multistatus xmlns:d="DAV:" xmlns:s="http://sabredav.org/ns" xmlns:cal="urn:ietf:params:xml:ns:caldav" xmlns:cs="http://calendarserver.org/ns/" xmlns:x1="http://apple.com/ns/ical/">
 <d:response>
  <d:href>/dav/calendars/user/me/</d:href>
  <d:propstat>
   <d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop>
   <d:status>HTTP/1.1 200 OK</d:status>
  </d:propstat>
 </d:response>
 <d:response>
  <d:href>/dav/calendars/user/me/default/</d:href>
  <d:propstat>
   <d:prop>
    <d:resourcetype><d:collection/><cal:calendar/></d:resourcetype>
    <d:displayname>Personal</d:displayname>
    <x1:calendar-color>#3B87E0FF</x1:calendar-color>
    <cal:supported-calendar-component-set><cal:comp name="VEVENT"/><cal:comp name="VTODO"/></cal:supported-calendar-component-set>
    <cs:getctag>ctag-123</cs:getctag>
    <d:sync-token>http://sabre.io/ns/sync/55</d:sync-token>
   </d:prop>
   <d:status>HTTP/1.1 200 OK</d:status>
  </d:propstat>
 </d:response>
 <d:response>
  <d:href>/dav/calendars/user/me/tasks/</d:href>
  <d:propstat>
   <d:prop>
    <d:resourcetype><d:collection/><cal:calendar/></d:resourcetype>
    <d:displayname>Tasks</d:displayname>
    <cal:supported-calendar-component-set><cal:comp name="VTODO"/></cal:supported-calendar-component-set>
   </d:prop>
   <d:status>HTTP/1.1 200 OK</d:status>
  </d:propstat>
 </d:response>
</d:multistatus>"#;

    /// Fastmail/Cyrus style sync-collection response with a 404 removal.
    const CYRUS_SYNC: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<D:multistatus xmlns:D="DAV:">
 <D:response>
  <D:href>/dav/calendars/user/me/default/abc.ics</D:href>
  <D:propstat>
   <D:prop><D:getetag>"e-1"</D:getetag></D:prop>
   <D:status>HTTP/1.1 200 OK</D:status>
  </D:propstat>
 </D:response>
 <D:response>
  <D:href>/dav/calendars/user/me/default/gone.ics</D:href>
  <D:status>HTTP/1.1 404 Not Found</D:status>
 </D:response>
 <D:sync-token>data:,sync-99</D:sync-token>
</D:multistatus>"#;

    const MULTIGET: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<d:multistatus xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav">
 <d:response>
  <d:href>/cal/abc.ics</d:href>
  <d:propstat>
   <d:prop>
    <d:getetag>"e-2"</d:getetag>
    <c:calendar-data>BEGIN:VCALENDAR
VERSION:2.0
BEGIN:VEVENT
UID:abc@server
SUMMARY:Fetched &amp; parsed
DTSTART:20260720T090000Z
END:VEVENT
END:VCALENDAR</c:calendar-data>
   </d:prop>
   <d:status>HTTP/1.1 200 OK</d:status>
  </d:propstat>
 </d:response>
</d:multistatus>"#;

    #[test]
    fn requires_complete_dav_xml_and_member_status() {
        for body in [
            "",
            "<html>Oops</html>",
            "<multistatus xmlns=\"wrong\"/>",
            "<multistatus xmlns=\"DAV:\"><response><href>/one</href></response></multistatus>",
            "<multistatus xmlns=\"DAV:\"><response><status>HTTP/1.1 404 Gone</status></response></multistatus>",
            "<multistatus xmlns=\"DAV:\"><response><href>/one</href><status>HTTP/1.1 503 Retry</status></response>",
            "<multistatus xmlns=\"DAV:\"/><multistatus xmlns=\"DAV:\"/>",
        ] {
            assert!(parse_multistatus(body).is_err(), "accepted: {body}");
        }
        assert!(
            parse_multistatus(r#"<multistatus xmlns="DAV:"/>"#)
                .unwrap()
                .items
                .is_empty()
        );
    }

    #[test]
    fn failed_property_does_not_supply_data_or_delete_resource() {
        let body = r#"<multistatus xmlns="DAV:"><response><href>/one</href>
        <propstat><prop><getetag>new</getetag></prop><status>HTTP/1.1 200 OK</status></propstat>
        <propstat><prop><calendar-data>partial</calendar-data><resourcetype><collection/></resourcetype></prop>
        <status>HTTP/1.1 404 Not Found</status></propstat></response></multistatus>"#;
        let item = parse_multistatus(body).unwrap().items.remove(0);
        assert_eq!(item.status, 200);
        assert_eq!(item.response_status, None);
        assert_eq!(item.etag.as_deref(), Some("new"));
        assert!(item.calendar_data.is_none());
        assert!(!item.saw_resourcetype && !item.is_collection);
    }

    #[test]
    fn parses_google_principal() {
        let ms = parse_multistatus(GOOGLE_PRINCIPAL).unwrap();
        assert_eq!(ms.items.len(), 1);
        assert_eq!(
            ms.items[0].current_user_principal.as_deref(),
            Some("/caldav/v2/bd%40nextwaves.com/user")
        );
        assert_eq!(ms.items[0].href, "/caldav/v2/");
        assert_eq!(ms.items[0].status, 200);
    }

    #[test]
    fn parses_sabre_collections() {
        let ms = parse_multistatus(SABRE_COLLECTIONS).unwrap();
        assert_eq!(ms.items.len(), 3);
        let home = &ms.items[0];
        assert!(!home.is_calendar);
        let cal = &ms.items[1];
        assert!(cal.is_calendar);
        assert!(cal.supports_vevent);
        assert_eq!(cal.displayname.as_deref(), Some("Personal"));
        assert_eq!(cal.color.as_deref(), Some("#3B87E0FF"));
        assert_eq!(cal.ctag.as_deref(), Some("ctag-123"));
        assert_eq!(
            cal.sync_token.as_deref(),
            Some("http://sabre.io/ns/sync/55")
        );
        let tasks = &ms.items[2];
        assert!(tasks.is_calendar);
        assert!(!tasks.supports_vevent); // VTODO-only collection filtered out
        assert!(cal.is_vevent_calendar());
        assert!(!tasks.is_vevent_calendar());
        assert!(!home.is_vevent_calendar());
    }

    #[test]
    fn parses_sync_collection_with_removal() {
        let ms = parse_multistatus(CYRUS_SYNC).unwrap();
        assert_eq!(ms.sync_token.as_deref(), Some("data:,sync-99"));
        assert_eq!(ms.items.len(), 2);
        assert_eq!(ms.items[0].status, 200);
        assert_eq!(ms.items[0].etag.as_deref(), Some("\"e-1\""));
        assert_eq!(ms.items[1].status, 404);
        assert!(ms.items[1].href.ends_with("gone.ics"));
    }

    #[test]
    fn parses_multiget_calendar_data() {
        let ms = parse_multistatus(MULTIGET).unwrap();
        let item = &ms.items[0];
        assert_eq!(item.etag.as_deref(), Some("\"e-2\""));
        let ics = item.calendar_data.as_deref().unwrap();
        assert!(ics.contains("SUMMARY:Fetched & parsed"));
        let events = crate::calendar::parse_ics(ics);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].uid, "abc@server");
    }

    /// Nextcloud-style address book home listing: the home itself, then one
    /// address book written self-closing and one spelled out.
    const NEXTCLOUD_ADDRESSBOOKS: &str = r#"<?xml version="1.0"?>
<d:multistatus xmlns:d="DAV:" xmlns:s="http://sabredav.org/ns" xmlns:card="urn:ietf:params:xml:ns:carddav" xmlns:cs="http://calendarserver.org/ns/">
 <d:response>
  <d:href>/remote.php/dav/addressbooks/users/me/</d:href>
  <d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat>
  <d:propstat><d:prop><d:displayname/><cs:getctag/></d:prop><d:status>HTTP/1.1 404 Not Found</d:status></d:propstat>
 </d:response>
 <d:response>
  <d:href>/remote.php/dav/addressbooks/users/me/contacts/</d:href>
  <d:propstat>
   <d:prop>
    <d:resourcetype><d:collection/><card:addressbook/></d:resourcetype>
    <d:displayname>Contacts</d:displayname>
    <cs:getctag>http://sabre.io/ns/sync/12</cs:getctag>
    <d:sync-token>http://sabre.io/ns/sync/12</d:sync-token>
   </d:prop>
   <d:status>HTTP/1.1 200 OK</d:status>
  </d:propstat>
 </d:response>
 <d:response>
  <d:href>/remote.php/dav/addressbooks/users/me/work/</d:href>
  <d:propstat>
   <d:prop>
    <d:resourcetype><d:collection></d:collection><card:addressbook></card:addressbook></d:resourcetype>
    <d:displayname>Work &amp; friends</d:displayname>
   </d:prop>
   <d:status>HTTP/1.1 200 OK</d:status>
  </d:propstat>
 </d:response>
</d:multistatus>"#;

    /// addressbook-multiget with a CDATA vCard, an escaped one and a 404.
    const CARD_MULTIGET: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<D:multistatus xmlns:D="DAV:" xmlns:C="urn:ietf:params:xml:ns:carddav">
 <D:response>
  <D:href>/ab/a.vcf</D:href>
  <D:propstat>
   <D:prop><D:getetag>"a1"</D:getetag><C:address-data><![CDATA[BEGIN:VCARD
VERSION:3.0
FN:Ann <Admin>
EMAIL:ann@example.com
END:VCARD]]></C:address-data></D:prop>
   <D:status>HTTP/1.1 200 OK</D:status>
  </D:propstat>
 </D:response>
 <D:response>
  <D:href>/ab/b.vcf</D:href>
  <D:propstat>
   <D:prop><D:getetag>"b1"</D:getetag><C:address-data>BEGIN:VCARD
VERSION:4.0
FN:Bob &amp; Co
END:VCARD</C:address-data></D:prop>
   <D:status>HTTP/1.1 200 OK</D:status>
  </D:propstat>
 </D:response>
 <D:response>
  <D:href>/ab/gone.vcf</D:href>
  <D:status>HTTP/1.1 404 Not Found</D:status>
 </D:response>
</D:multistatus>"#;

    #[test]
    fn parses_addressbook_home_set() {
        let body = r#"<d:multistatus xmlns:d="DAV:" xmlns:card="urn:ietf:params:xml:ns:carddav"><d:response><d:href>/principals/me/</d:href><d:propstat><d:prop><card:addressbook-home-set><d:href>/ab/me/</d:href></card:addressbook-home-set></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response></d:multistatus>"#;
        let ms = parse_multistatus(body).unwrap();
        assert_eq!(ms.items[0].href, "/principals/me/");
        assert_eq!(ms.items[0].addressbook_home_set.as_deref(), Some("/ab/me/"));
        assert!(ms.items[0].calendar_home_set.is_none());
    }

    #[test]
    fn parses_addressbook_listing() {
        let ms = parse_multistatus(NEXTCLOUD_ADDRESSBOOKS).unwrap();
        assert_eq!(ms.items.len(), 3);
        let home = &ms.items[0];
        assert!(home.is_collection && !home.is_addressbook);
        // A 404 propstat for unknown props doesn't fail the response.
        assert_eq!(home.status, 200);
        let contacts = &ms.items[1];
        assert!(contacts.is_addressbook && contacts.is_collection);
        assert_eq!(contacts.displayname.as_deref(), Some("Contacts"));
        assert_eq!(
            contacts.sync_token.as_deref(),
            Some("http://sabre.io/ns/sync/12")
        );
        let work = &ms.items[2];
        assert!(work.is_addressbook, "spelled-out element counts too");
        assert_eq!(work.displayname.as_deref(), Some("Work & friends"));
        assert!(!work.is_calendar);
    }

    #[test]
    fn parses_addressbook_multiget() {
        let ms = parse_multistatus(CARD_MULTIGET).unwrap();
        assert_eq!(ms.items.len(), 3);
        let a = ms.items[0].address_data.as_deref().unwrap();
        assert!(a.contains("FN:Ann <Admin>"));
        assert_eq!(ms.items[0].etag.as_deref(), Some("\"a1\""));
        let b = ms.items[1].address_data.as_deref().unwrap();
        assert!(b.contains("FN:Bob & Co"));
        assert!(b.ends_with("END:VCARD"));
        assert_eq!(ms.items[2].status, 404);
        assert!(ms.items[2].address_data.is_none());
    }

    #[test]
    fn request_bodies_are_wellformed() {
        for body in [
            propfind_principal(),
            propfind_home_set(),
            propfind_collections(),
            propfind_ctag(),
            report_sync_collection("tok&<>"),
            report_calendar_query(),
            report_multiget(&["/a b.ics".into(), "/c&d.ics".into()]),
            propfind_addressbook_home_set(),
            propfind_addressbooks(),
            propfind_etags(),
            report_addressbook_multiget(&["/a b.vcf".into(), "/c&d.vcf".into()]),
        ] {
            let mut reader = quick_xml::Reader::from_str(&body);
            let mut buf = Vec::new();
            loop {
                match reader.read_event_into(&mut buf) {
                    Ok(Event::Eof) => break,
                    Ok(_) => {}
                    Err(e) => panic!("malformed request body: {e}\n{body}"),
                }
                buf.clear();
            }
        }
    }

    #[test]
    fn markers_with_explicit_end_tags() {
        // Go's encoding/xml (go-webdav, e.g. carbonate) never self-closes.
        let body = r#"<?xml version="1.0" encoding="UTF-8"?><multistatus xmlns="DAV:"><response xmlns="DAV:"><href>/caldav/principal/calendars/</href><propstat xmlns="DAV:"><prop xmlns="DAV:"><resourcetype xmlns="DAV:"><collection xmlns="DAV:"></collection></resourcetype></prop><status>HTTP/1.1 200 OK</status></propstat></response><response xmlns="DAV:"><href>/caldav/principal/calendars/abc/</href><propstat xmlns="DAV:"><prop xmlns="DAV:"><resourcetype xmlns="DAV:"><collection xmlns="DAV:"></collection><calendar xmlns="urn:ietf:params:xml:ns:caldav"></calendar></resourcetype><displayname xmlns="DAV:">Work</displayname><supported-calendar-component-set xmlns="urn:ietf:params:xml:ns:caldav"><comp xmlns="urn:ietf:params:xml:ns:caldav" name="VEVENT"></comp></supported-calendar-component-set></prop><status>HTTP/1.1 200 OK</status></propstat></response></multistatus>"#;
        let ms = parse_multistatus(body).unwrap();
        assert_eq!(ms.items.len(), 2);
        assert!(!ms.items[0].is_vevent_calendar());
        assert!(ms.items[1].is_collection);
        assert!(ms.items[1].is_calendar);
        assert!(ms.items[1].supports_vevent);
        assert!(ms.items[1].is_vevent_calendar());
    }
}
