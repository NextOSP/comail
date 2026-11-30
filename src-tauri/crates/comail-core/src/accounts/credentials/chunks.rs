//! Windows Credential Manager encodes secrets as UTF-16 and limits an
//! entry to 2560 bytes. Stage long values in the inactive bank, then publish
//! them by replacing the primary entry in a single keyring write.
use crate::error::{CoreError, Result};

const MAX_SECRET_UTF16: usize = 1024;
const MARKER: &str = "\0comail-chunks:";

pub(super) trait Entries {
    /// Empty suffix indicates the primary entry.
    fn get(&self, suffix: &str) -> Result<Option<String>>;
    fn set(&self, suffix: &str, value: &str) -> Result<()>;
    fn remove(&self, suffix: &str) -> Result<()>;
}

#[derive(Clone, Copy)]
enum Bank {
    Legacy,
    Alternate,
}
impl Bank {
    fn other(self) -> Self {
        match self {
            Self::Legacy => Self::Alternate,
            Self::Alternate => Self::Legacy,
        }
    }
    fn suffix(self, index: usize) -> String {
        match self {
            Self::Legacy => format!(":c{index}"),
            Self::Alternate => format!(":b:c{index}"),
        }
    }
    fn header(self, count: usize) -> String {
        match self {
            Self::Legacy => format!("{MARKER}{count}"),
            Self::Alternate => format!("{MARKER}b:{count}"),
        }
    }
    // Remove backwards so a retry can always discover the remaining prefix.
    fn clear(self, entries: &impl Entries) -> Result<()> {
        let mut count = 0;
        while entries.get(&self.suffix(count))?.is_some() {
            count += 1;
        }
        for index in (0..count).rev() {
            entries.remove(&self.suffix(index))?;
        }
        Ok(())
    }
}

fn header(value: &str) -> Result<Option<(Bank, usize)>> {
    let Some(encoded) = value.strip_prefix(MARKER) else {
        return Ok(None);
    };
    let (bank, count) = match encoded.strip_prefix("b:") {
        Some(count) => (Bank::Alternate, count),
        None => (Bank::Legacy, encoded),
    };
    let count = count
        .parse::<usize>()
        .ok()
        .filter(|n| *n > 0)
        .ok_or_else(|| CoreError::Other("corrupt keyring chunk header".into()))?;
    Ok(Some((bank, count)))
}

/// Split on char boundaries so no chunk exceeds `max_units` UTF-16 code units
/// (what the Windows blob limit counts). Returns a single chunk when it fits.
fn split_utf16_chunks(secret: &str, max_units: usize) -> Vec<String> {
    let mut chunks = Vec::new();
    let mut cur = String::new();
    let mut units = 0usize;
    for ch in secret.chars() {
        let w = ch.len_utf16();
        if units.saturating_add(w) > max_units && !cur.is_empty() {
            chunks.push(std::mem::take(&mut cur));
            units = 0;
        }
        cur.push(ch);
        units += w;
    }
    chunks.push(cur);
    chunks
}

pub(super) fn store(entries: &impl Entries, secret: &str) -> Result<()> {
    let chunks = split_utf16_chunks(secret, MAX_SECRET_UTF16);
    if chunks.len() == 1 && !secret.starts_with(MARKER) {
        entries.set("", secret)?;
        // The new value is already committed. A later store or deletion can
        // reclaim retired chunks if the keyring is temporarily unavailable.
        reclaim(entries, Bank::Legacy);
        reclaim(entries, Bank::Alternate);
        return Ok(());
    }
    // Even a malformed old header can be replaced. Only its bank is needed
    // to decide where to stage the new chunks.
    let head = entries.get("")?.unwrap_or_default();
    let bank = match head.strip_prefix(MARKER) {
        Some(count) if !count.starts_with("b:") => Bank::Alternate,
        _ => Bank::Legacy,
    };
    bank.clear(entries)?;
    for (index, part) in chunks.iter().enumerate() {
        entries.set(&bank.suffix(index), part)?;
    }
    entries.set("", &bank.header(chunks.len()))?;
    reclaim(entries, bank.other());
    Ok(())
}

fn reclaim(entries: &impl Entries, bank: Bank) {
    if bank.clear(entries).is_err() {
        tracing::warn!("could not remove retired credential chunks");
    }
}

pub(super) fn load(entries: &impl Entries) -> Result<String> {
    let missing = || CoreError::Auth("no stored credential".into());
    let head = entries.get("")?.ok_or_else(missing)?;
    let Some((bank, count)) = header(&head)? else {
        return Ok(head);
    };
    let mut value = String::new();
    for index in 0..count {
        value.push_str(&entries.get(&bank.suffix(index))?.ok_or_else(missing)?);
    }
    Ok(value)
}

pub(super) fn delete(entries: &impl Entries) -> Result<()> {
    entries.remove("")?;
    Bank::Legacy.clear(entries)?;
    Bank::Alternate.clear(entries)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};
    use std::collections::HashMap;

    #[derive(Default)]
    struct Fake {
        values: RefCell<HashMap<String, String>>,
        fail_after: Cell<Option<usize>>,
    }

    impl Entries for Fake {
        fn get(&self, suffix: &str) -> Result<Option<String>> {
            Ok(self.values.borrow().get(suffix).cloned())
        }
        fn set(&self, suffix: &str, value: &str) -> Result<()> {
            if let Some(left) = self.fail_after.get() {
                if left == 0 {
                    return Err(CoreError::Other("test write failure".into()));
                }
                self.fail_after.set(Some(left - 1));
            }
            self.values.borrow_mut().insert(suffix.into(), value.into());
            Ok(())
        }
        fn remove(&self, suffix: &str) -> Result<()> {
            self.values.borrow_mut().remove(suffix);
            Ok(())
        }
    }

    #[test]
    fn interrupted_replacement_preserves_old_direct_or_chunked_secret() {
        let old = "legacy".repeat(600);
        let newer = "replacement".repeat(250);
        for before in ["short".to_owned(), old.clone(), "third value".repeat(250)] {
            for after in ["shorter", newer.as_str()] {
                let writes = if after == "shorter" {
                    1
                } else {
                    split_utf16_chunks(after, MAX_SECRET_UTF16).len() + 1
                };
                for failed_write in 0..writes {
                    let entries = Fake::default();
                    // Exercise both banks, including the existing :c0..cN format.
                    if before != old {
                        store(&entries, &old).unwrap();
                    }
                    store(&entries, &before).unwrap();
                    entries.fail_after.set(Some(failed_write));
                    assert!(store(&entries, after).is_err());
                    assert_eq!(load(&entries).unwrap(), before);
                    entries.fail_after.set(None);
                    store(&entries, after).unwrap();
                    assert_eq!(load(&entries).unwrap(), after);
                    delete(&entries).unwrap();
                    assert!(entries.values.borrow().is_empty());
                }
            }
        }
    }

    #[test]
    fn repairing_broken_header_and_storing_literal_marker() {
        let entries = Fake::default();
        entries.set("", &format!("{MARKER}broken")).unwrap();
        assert!(load(&entries).is_err());
        let literal = format!("{MARKER}3");
        store(&entries, &literal).unwrap();
        assert_eq!(load(&entries).unwrap(), literal);
    }

    #[test]
    fn reads_old_chunk_names_and_deletes_abandoned_new_parts() {
        let entries = Fake::default();
        entries.set("", &format!("{MARKER}2")).unwrap();
        entries.set(":c0", "one").unwrap();
        entries.set(":c1", "two").unwrap();
        assert_eq!(load(&entries).unwrap(), "onetwo");
        entries.fail_after.set(Some(1));
        assert!(store(&entries, &"x".repeat(3000)).is_err());
        delete(&entries).unwrap();
        assert!(entries.values.borrow().is_empty());
    }

    #[test]
    fn short_secret_is_one_chunk() {
        assert_eq!(split_utf16_chunks("abc", 1024), vec!["abc"]);
        assert_eq!(split_utf16_chunks("", 1024), vec![""]);
    }

    #[test]
    fn oversized_secret_splits_and_rejoins() {
        let secret: String = "a".repeat(2500);
        let chunks = split_utf16_chunks(&secret, 1024);
        assert!(chunks.len() > 1);
        assert!(chunks.iter().all(|c| c.encode_utf16().count() <= 1024));
        assert_eq!(chunks.concat(), secret);
    }

    #[test]
    fn split_never_breaks_a_surrogate_pair() {
        // '😀' is two UTF-16 code units; a boundary must not land mid-char.
        let secret: String = "😀".repeat(600); // 1200 UTF-16 units
        let chunks = split_utf16_chunks(&secret, 1023); // odd cap, forces a squeeze
        assert!(chunks.iter().all(|c| c.encode_utf16().count() <= 1023));
        assert_eq!(chunks.concat(), secret);
    }
}
