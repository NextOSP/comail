//! Modified UTF-7 mailbox names (RFC 3501 §5.1.3).
//!
//! Servers send non-ASCII folder names as modified UTF-7 (`&BBAEQARFBDgEMg-`
//! for `Архив`). The raw wire name stays the folder's identity and is what
//! every IMAP command uses; decoding only yields the human-readable form for
//! display and name-based role detection.

use std::borrow::Cow;

/// Decode a modified UTF-7 mailbox name. Input that is not valid modified
/// UTF-7 (e.g. a server that already sends raw UTF-8, or a stray `&`) is
/// returned unchanged, so decoding never loses or garbles a name.
pub fn decode(name: &str) -> Cow<'_, str> {
    if !name.contains('&') {
        return Cow::Borrowed(name);
    }
    match try_decode(name) {
        Some(decoded) => Cow::Owned(decoded),
        None => Cow::Borrowed(name),
    }
}

/// Modified base64 (RFC 3501): `,` replaces `/`, no `=` padding.
fn sextet(b: u8) -> Option<u32> {
    let v = match b {
        b'A'..=b'Z' => b - b'A',
        b'a'..=b'z' => b - b'a' + 26,
        b'0'..=b'9' => b - b'0' + 52,
        b'+' => 62,
        b',' => 63,
        _ => return None,
    };
    Some(u32::from(v))
}

fn try_decode(name: &str) -> Option<String> {
    let mut out = String::with_capacity(name.len());
    let mut rest = name;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        let end = after.find('-')?;
        rest = &after[end + 1..];
        let encoded = &after.as_bytes()[..end];
        if encoded.is_empty() {
            out.push('&');
            continue;
        }
        let mut units = Vec::with_capacity(encoded.len() * 6 / 16);
        let (mut acc, mut bits) = (0u32, 0u32);
        for &c in encoded {
            acc = (acc << 6) | sextet(c)?;
            bits += 6;
            if bits >= 16 {
                bits -= 16;
                units.push((acc >> bits) as u16);
                acc &= (1 << bits) - 1;
            }
        }
        // Only fewer than 6 zero padding bits may remain after the last unit.
        if bits >= 6 || acc != 0 {
            return None;
        }
        out.push_str(&String::from_utf16(&units).ok()?);
    }
    out.push_str(rest);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::decode;

    /// Test-only reference encoder (RFC 3501 §5.1.3) for round-trip checks.
    fn encode(s: &str) -> String {
        fn flush(out: &mut String, pending: &mut Vec<u16>) {
            if pending.is_empty() {
                return;
            }
            const ALPHABET: &[u8; 64] =
                b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+,";
            out.push('&');
            let (mut acc, mut bits) = (0u32, 0u32);
            for unit in pending.drain(..) {
                acc = (acc << 16) | u32::from(unit);
                bits += 16;
                while bits >= 6 {
                    bits -= 6;
                    out.push(ALPHABET[((acc >> bits) & 63) as usize] as char);
                }
                acc &= (1 << bits) - 1;
            }
            if bits > 0 {
                out.push(ALPHABET[((acc << (6 - bits)) & 63) as usize] as char);
            }
            out.push('-');
        }
        let mut out = String::new();
        let mut pending = Vec::new();
        for ch in s.chars() {
            if (' '..='~').contains(&ch) {
                flush(&mut out, &mut pending);
                out.push(ch);
                if ch == '&' {
                    out.push('-');
                }
            } else {
                pending.extend(ch.encode_utf16(&mut [0; 2]).iter());
            }
        }
        flush(&mut out, &mut pending);
        out
    }

    #[test]
    fn decodes_known_names() {
        for (wire, display) in [
            ("&BBAEQARFBDgEMg-", "Архив"),
            ("&BB4EQgQ,BEAEMAQyBDsENQQ9BD0ESwQ1-", "Отправленные"),
            ("&BCcENQRABD0EPgQyBDgEOgQ4-", "Черновики"),
            ("&BCMENAQwBDsENQQ9BD0ESwQ1-", "Удаленные"),
            ("&BCMENAQwBDsEUQQ9BD0ESwQ1-", "Удалённые"),
            ("&BCEEPwQwBDw-", "Спам"),
            ("&BBoEPgRABDcEOAQ9BDA-", "Корзина"),
            (
                "&BBIERQQ+BDQETwRJBDgENQ-/&BCAEMAQxBD4EQgQw-",
                "Входящие/Работа",
            ),
            ("~peter/mail/&U,BTFw-/&ZeVnLIqe-", "~peter/mail/台北/日本語"),
            ("[Gmail]/Th&APk-ng r&AOE-c", "[Gmail]/Thùng rác"),
            ("Entw&APw-rfe", "Entwürfe"),
            ("&2D3eAA-", "\u{1F600}"),
            ("&-", "&"),
            ("Tom &- Jerry", "Tom & Jerry"),
            ("INBOX", "INBOX"),
            ("", ""),
        ] {
            assert_eq!(decode(wire), display, "decoding {wire}");
            assert_eq!(encode(display), wire, "encoding {display}");
        }
    }

    #[test]
    fn round_trips_arbitrary_names() {
        for name in [
            "Архив/2024 & старое",
            "日本語&English",
            "a&b&&c",
            "😀😀 emoji",
            "Ünïcødé-folder",
        ] {
            assert_eq!(decode(&encode(name)), name);
        }
    }

    #[test]
    fn invalid_input_is_returned_unchanged() {
        for raw in [
            "Tom & Jerry",      // unterminated shift
            "&BBAE",            // unterminated
            "&B-",              // too few bits for a UTF-16 unit
            "&BBAEQARFBDgEMh-", // non-zero padding bits
            "&2D0-",            // lone high surrogate
            "&BB/A-",           // `/` is not modified base64
            "Архив",            // raw UTF-8 from a non-compliant server
        ] {
            assert_eq!(decode(raw), raw, "{raw}");
        }
    }
}
