//! The files the engine keeps next to its database: raw messages, downloaded
//! attachments, files staged for sending, sender pictures. With a database key
//! they are encrypted too; without one they are ordinary files, which other
//! apps can open.

use crate::db::DbKey;
use comail_protocol::blob::BlobId;
use ring::aead::{AES_256_GCM, Aad, LessSafeKey, NONCE_LEN, Nonce, UnboundKey};
use ring::rand::{SecureRandom, SystemRandom};
use std::io::{Error, ErrorKind, Result};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Starts every encrypted file: format, then a nonce, the bytes and a tag.
const MAGIC: &[u8; 5] = b"SLMF\x01";
const TAG_LEN: usize = 16;

/// Brings back files a host keeps elsewhere, for a machine whose disk doesn't
/// last. The files are as stored here (encrypted, with a key) and never change
/// once written.
#[async_trait::async_trait]
pub trait MissingFile: Send + Sync {
    /// `path` is needed and isn't on disk. True: it is now.
    async fn fetch(&self, path: &Path) -> Result<bool>;

    /// The engine has no more use for this file, or for this folder and all in
    /// it. Called whether or not it is on disk, around the time the database
    /// changes, so remove the copy only with or after the next backup.
    fn removed(&self, _path: &Path) {}
}

/// Reads and writes those files. The default doesn't encrypt.
#[derive(Clone, Default)]
pub struct Files {
    key: Option<Arc<LessSafeKey>>,
    names: Option<Arc<NameKeys>>,
    missing: Option<Arc<dyn MissingFile>>,
}

/// For [`Files::blob_name`].
struct NameKeys {
    seal: LessSafeKey,
    nonce: ring::hmac::Key,
}

impl NameKeys {
    fn nonce(&self, id: &BlobId) -> [u8; NONCE_LEN] {
        let tag = ring::hmac::sign(&self.nonce, id.as_str().as_bytes());
        let mut nonce = [0u8; NONCE_LEN];
        nonce.copy_from_slice(&tag.as_ref()[..NONCE_LEN]);
        nonce
    }
}

impl Files {
    pub(crate) fn encrypted(key: &DbKey) -> Self {
        // A key of its own, so the database's key never meets AES-GCM.
        let salt = ring::hkdf::Salt::new(ring::hkdf::HKDF_SHA256, b"slim-email");
        let secret = salt.extract(key.bytes());
        let key: UnboundKey = secret
            .expand(&[b"files v1"], &AES_256_GCM)
            .expect("one key fits HKDF's output")
            .into();
        let names = NameKeys {
            seal: LessSafeKey::new(
                secret
                    .expand(&[b"file names v1"], &AES_256_GCM)
                    .expect("one key fits HKDF's output")
                    .into(),
            ),
            nonce: secret
                .expand(&[b"file name nonces v1"], ring::hmac::HMAC_SHA256)
                .expect("one key fits HKDF's output")
                .into(),
        };
        Files {
            key: Some(Arc::new(LessSafeKey::new(key))),
            names: Some(Arc::new(names)),
            missing: None,
        }
    }

    pub(crate) fn set_missing(&mut self, missing: Option<Arc<dyn MissingFile>>) {
        self.missing = missing;
    }

    /// Whether a file can be read, fetching it if a host keeps it elsewhere.
    /// Ask this before any direct look at the path.
    pub async fn is_here(&self, path: impl AsRef<Path>) -> bool {
        let path = path.as_ref();
        if tokio::fs::try_exists(path).await.unwrap_or(false) {
            return true;
        }
        match &self.missing {
            Some(missing) => missing.fetch(path).await.unwrap_or_else(|e| {
                tracing::warn!("fetching a stored file failed: {e}");
                false
            }),
            None => false,
        }
    }

    /// Delete a file, or a folder with everything in it.
    pub async fn remove(&self, path: impl AsRef<Path>) {
        let path = path.as_ref();
        let _ = match tokio::fs::metadata(path).await {
            Ok(meta) if meta.is_dir() => tokio::fs::remove_dir_all(path).await,
            _ => tokio::fs::remove_file(path).await,
        };
        self.forget(path);
    }

    /// A stored file isn't needed any more, wherever it is kept.
    pub fn forget(&self, path: impl AsRef<Path>) {
        if let Some(missing) = &self.missing {
            missing.removed(path.as_ref());
        }
    }

    /// Whether paths can be handed to other apps.
    pub fn are_plain(&self) -> bool {
        self.key.is_none()
    }

    /// What a file kept by its content is called on disk. With a key the name
    /// is encrypted, or someone with the disk could tell whether a file they
    /// have is among these. The same id always gets the same name: the nonce is
    /// made from the id.
    pub fn blob_name(&self, id: &BlobId) -> String {
        let Some(keys) = &self.names else {
            return id.as_str().to_owned();
        };
        let nonce = keys.nonce(id);
        let mut sealed = id.as_str().as_bytes().to_vec();
        let tag = keys
            .seal
            .seal_in_place_separate_tag(
                Nonce::assume_unique_for_key(nonce),
                Aad::empty(),
                &mut sealed,
            )
            .expect("a digest is short enough");
        [&nonce[..], &sealed, tag.as_ref()]
            .concat()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    /// The opposite of [`Files::blob_name`].
    pub fn blob_named(&self, name: &str) -> Option<BlobId> {
        let Some(keys) = &self.names else {
            return BlobId::parse(name);
        };
        if !name.is_ascii() || !name.len().is_multiple_of(2) || name.len() / 2 < NONCE_LEN + TAG_LEN
        {
            return None;
        }
        let mut bytes = (0..name.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&name[i..i + 2], 16).ok())
            .collect::<Option<Vec<u8>>>()?;
        let mut sealed = bytes.split_off(NONCE_LEN);
        let nonce = Nonce::try_assume_unique_for_key(&bytes).ok()?;
        let id = keys
            .seal
            .open_in_place(nonce, Aad::empty(), &mut sealed)
            .ok()?;
        BlobId::parse(std::str::from_utf8(id).ok()?)
    }

    /// The bytes to store for `plain`.
    pub fn seal(&self, plain: &[u8]) -> Result<Vec<u8>> {
        let Some(key) = &self.key else {
            return Ok(plain.to_vec());
        };
        let mut nonce = [0u8; NONCE_LEN];
        SystemRandom::new()
            .fill(&mut nonce)
            .map_err(|_| Error::other("no random numbers"))?;
        let head = MAGIC.len() + NONCE_LEN;
        let mut out = Vec::with_capacity(head + plain.len() + TAG_LEN);
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&nonce);
        out.extend_from_slice(plain);
        let tag = key
            .seal_in_place_separate_tag(
                Nonce::assume_unique_for_key(nonce),
                Aad::from(MAGIC),
                &mut out[head..],
            )
            .map_err(|_| Error::other("file too large to encrypt"))?;
        out.extend_from_slice(tag.as_ref());
        Ok(out)
    }

    /// The opposite of [`Files::seal`]. With a key, anything that wasn't
    /// written with it is refused, plain files included.
    pub fn open(&self, mut stored: Vec<u8>) -> Result<Vec<u8>> {
        let Some(key) = &self.key else {
            return Ok(stored);
        };
        let refused = || Error::new(ErrorKind::InvalidData, "not a file encrypted with this key");
        let head = MAGIC.len() + NONCE_LEN;
        if stored.len() < head + TAG_LEN || !stored.starts_with(MAGIC) {
            return Err(refused());
        }
        let nonce =
            Nonce::try_assume_unique_for_key(&stored[MAGIC.len()..head]).map_err(|_| refused())?;
        let len = key
            .open_within(nonce, Aad::from(MAGIC), &mut stored, head..)
            .map_err(|_| refused())?
            .len();
        stored.truncate(len);
        Ok(stored)
    }

    pub async fn read(&self, path: impl AsRef<Path>) -> Result<Vec<u8>> {
        let path = path.as_ref();
        let stored = match tokio::fs::read(path).await {
            Err(e) if e.kind() == ErrorKind::NotFound => {
                let Some(missing) = &self.missing else {
                    return Err(e);
                };
                if !missing.fetch(path).await? {
                    return Err(e);
                }
                tokio::fs::read(path).await?
            }
            stored => stored?,
        };
        self.open(stored)
    }

    pub async fn write(&self, path: impl AsRef<Path>, plain: &[u8]) -> Result<()> {
        if self.are_plain() {
            return tokio::fs::write(path, plain).await;
        }
        tokio::fs::write(path, self.seal(plain)?).await
    }

    /// How many bytes a stored file of `stored` bytes holds.
    pub fn plain_len(&self, stored: u64) -> u64 {
        match self.key {
            None => stored,
            Some(_) => stored.saturating_sub((MAGIC.len() + NONCE_LEN + TAG_LEN) as u64),
        }
    }

    /// Take in a file from outside, or one of our own from another folder, such
    /// as a received attachment that is forwarded. That one is encrypted
    /// already: doing it twice would send the encrypted bytes.
    pub async fn import(&self, from: impl AsRef<Path>, to: impl AsRef<Path>) -> Result<()> {
        if self.are_plain() {
            return tokio::fs::copy(from, to).await.map(drop);
        }
        let bytes = tokio::fs::read(from).await?;
        let own = match bytes.starts_with(MAGIC) {
            // Only the key's owner can have written what it opens.
            true => self.open(bytes.clone()).ok(),
            false => None,
        };
        self.write(to, own.as_deref().unwrap_or(&bytes)).await
    }

    /// Copy a stored file out, readable by anyone.
    pub async fn export(&self, from: impl AsRef<Path>, to: impl AsRef<Path>) -> Result<()> {
        if self.are_plain() {
            return tokio::fs::copy(from, to).await.map(drop);
        }
        tokio::fs::write(to, self.read(from).await?).await
    }
}

/// Where files wait to be sent.
#[derive(Clone)]
pub struct Staging {
    pub(crate) dir: PathBuf,
    pub(crate) files: Files,
}

#[cfg(test)]
impl Staging {
    pub(crate) fn plain(dir: &Path) -> Self {
        Staging {
            dir: dir.to_path_buf(),
            files: Files::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encrypted_files_open_only_with_their_key() {
        let files = Files::encrypted(&DbKey::new([1; 32]));
        for plain in [&b""[..], b"mail", &[7; 100_000]] {
            let stored = files.seal(plain).unwrap();
            assert_ne!(stored, files.seal(plain).unwrap(), "a new nonce each time");
            assert!(plain.is_empty() || !stored.windows(plain.len()).any(|w| w == plain));
            assert_eq!(files.plain_len(stored.len() as u64), plain.len() as u64);
            assert_eq!(files.open(stored.clone()).unwrap(), plain);

            let other = Files::encrypted(&DbKey::new([2; 32]));
            assert!(other.open(stored.clone()).is_err());
            let mut changed = stored;
            *changed.last_mut().unwrap() ^= 1;
            assert!(files.open(changed).is_err());
        }
        assert!(files.open(b"a plain file from before".to_vec()).is_err());
        assert_eq!(Files::default().seal(b"as is").unwrap(), b"as is");
    }

    #[test]
    fn stored_names_tell_nothing_without_the_key() {
        let id = |b: &str| BlobId::parse(&b.repeat(64)).unwrap();
        let files = Files::encrypted(&DbKey::new([1; 32]));
        let name = files.blob_name(&id("a"));
        assert_eq!(name, files.blob_name(&id("a")), "found again");
        assert_ne!(name, files.blob_name(&id("b")));
        assert!(!name.contains(id("a").as_str()));
        assert_eq!(files.blob_named(&name), Some(id("a")));
        assert_eq!(files.blob_named("photo.png"), None);
        assert_eq!(files.blob_named(id("a").as_str()), None);
        let other = Files::encrypted(&DbKey::new([2; 32]));
        assert_ne!(name, other.blob_name(&id("a")));
        assert_eq!(other.blob_named(&name), None);
        assert_eq!(Files::default().blob_name(&id("a")), id("a").as_str());
    }
}
