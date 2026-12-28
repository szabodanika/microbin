//! Server-side encryption of paste text and attached files with AES-256-GCM
//! under a PBKDF2 key. Data written by older versions (magic_crypt, AES-CBC)
//! can still be decrypted.

use std::collections::VecDeque;
use std::fmt;
use std::fs;
use std::io;
use std::sync::{Mutex, PoisonError};

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use magic_crypt::{new_magic_crypt, MagicCryptTrait};
use rand::RngCore;
use sha2::{Digest, Sha256};

/// Marks text in the current format: `v2:base64(salt || nonce || ciphertext)`.
const TEXT_PREFIX: &str = "v2:";
/// Marks files in the current format: `MBV2 || salt || nonce || ciphertext`.
const FILE_MAGIC: &[u8] = b"MBV2";
const PBKDF2_ROUNDS: u32 = 600_000;
const SALT_LEN: usize = 16;
const NONCE_LEN: usize = 12;
const KEY_LEN: usize = 32;
/// How many derived keys are remembered, so that a request derives its key
/// before it takes the paste lock.
const CACHED_KEYS: usize = 64;

type Salt = [u8; SALT_LEN];
type KeyBytes = [u8; KEY_LEN];

#[derive(Debug, PartialEq)]
pub enum CryptoError {
    /// Too short or not decodable: this is no ciphertext of ours.
    Corrupt,
    /// The password does not fit, or the data was modified.
    Rejected,
}

impl fmt::Display for CryptoError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            CryptoError::Corrupt => "the encrypted data is corrupt",
            CryptoError::Rejected => "wrong password, or the encrypted data was modified",
        })
    }
}

impl std::error::Error for CryptoError {}

/// A password turned into an encryption key under a fresh salt. One key serves
/// everything belonging to a paste; each encryption gets its own nonce.
pub struct Key {
    salt: Salt,
    bytes: KeyBytes,
}

impl Key {
    pub fn new(password: &str) -> Key {
        let mut salt = [0u8; SALT_LEN];
        rand::thread_rng().fill_bytes(&mut salt);
        Key {
            salt,
            bytes: derive(password, &salt),
        }
    }

    /// Empty text stays empty.
    pub fn encrypt_text(&self, text: &str) -> String {
        if text.is_empty() {
            return String::new();
        }
        format!("{TEXT_PREFIX}{}", BASE64.encode(self.seal(text.as_bytes())))
    }

    /// Replaces the file at `path` with its encrypted copy at `path.enc`.
    pub fn encrypt_file(&self, path: &str) -> io::Result<()> {
        let mut encrypted = FILE_MAGIC.to_vec();
        encrypted.extend(self.seal(&fs::read(path)?));
        fs::write(format!("{path}.enc"), encrypted)?;
        fs::remove_file(path)
    }

    /// `salt || nonce || ciphertext and tag`
    fn seal(&self, plaintext: &[u8]) -> Vec<u8> {
        let mut nonce = [0u8; NONCE_LEN];
        rand::thread_rng().fill_bytes(&mut nonce);
        let ciphertext = Aes256Gcm::new(&self.bytes.into())
            .encrypt(Nonce::from_slice(&nonce), plaintext)
            .expect("AES-GCM encrypts anything that fits in memory");
        [self.salt.as_slice(), &nonce, &ciphertext].concat()
    }
}

pub fn decrypt_text(stored: &str, password: &str) -> Result<String, CryptoError> {
    if stored.is_empty() {
        return Ok(String::new());
    }
    let Some(encoded) = stored.strip_prefix(TEXT_PREFIX) else {
        return new_magic_crypt!(password, 256)
            .decrypt_base64_to_string(stored)
            .map_err(|_| CryptoError::Rejected);
    };
    let sealed = BASE64.decode(encoded).map_err(|_| CryptoError::Corrupt)?;
    String::from_utf8(open(&sealed, password)?).map_err(|_| CryptoError::Corrupt)
}

/// Decrypts the contents of an encrypted file.
pub fn decrypt_bytes(stored: &[u8], password: &str) -> Result<Vec<u8>, CryptoError> {
    match stored.strip_prefix(FILE_MAGIC) {
        Some(sealed) => open(sealed, password),
        None => new_magic_crypt!(password, 256)
            .decrypt_bytes_to_bytes(stored)
            .map_err(|_| CryptoError::Rejected),
    }
}

fn open(sealed: &[u8], password: &str) -> Result<Vec<u8>, CryptoError> {
    if sealed.len() < SALT_LEN + NONCE_LEN {
        return Err(CryptoError::Corrupt);
    }
    let (salt, rest) = sealed.split_at(SALT_LEN);
    let (nonce, ciphertext) = rest.split_at(NONCE_LEN);
    let salt: Salt = salt.try_into().map_err(|_| CryptoError::Corrupt)?;
    Aes256Gcm::new(&derive(password, &salt).into())
        .decrypt(Nonce::from_slice(nonce), ciphertext)
        .map_err(|_| CryptoError::Rejected)
}

/// PBKDF2-HMAC-SHA256, remembering the most recent results. The lock is not
/// held while deriving.
fn derive(password: &str, salt: &Salt) -> KeyBytes {
    static CACHE: Mutex<VecDeque<([u8; 32], KeyBytes)>> = Mutex::new(VecDeque::new());
    let cache = || CACHE.lock().unwrap_or_else(PoisonError::into_inner);
    // the salt has a fixed length, so this cannot confuse two inputs
    let input: [u8; 32] = Sha256::new()
        .chain_update(salt)
        .chain_update(password)
        .finalize()
        .into();

    if let Some((_, key)) = cache().iter().find(|(cached, _)| *cached == input) {
        return *key;
    }
    let mut key = [0u8; KEY_LEN];
    pbkdf2::pbkdf2_hmac::<Sha256>(password.as_bytes(), salt, PBKDF2_ROUNDS, &mut key);
    let mut cache = cache();
    cache.truncate(CACHED_KEYS - 1);
    cache.push_front((input, key));
    key
}

#[cfg(test)]
mod tests {
    use super::*;

    const PASSWORD: &str = "correct horse";
    const TEXT: &str = "the quick brown fox";

    fn sealed(stored: &str) -> Vec<u8> {
        BASE64.decode(&stored[TEXT_PREFIX.len()..]).expect("base64")
    }

    fn text_of(sealed: &[u8]) -> String {
        format!("{TEXT_PREFIX}{}", BASE64.encode(sealed))
    }

    #[test]
    fn text_round_trips_and_every_encryption_differs() {
        let key = Key::new(PASSWORD);
        let (first, second) = (key.encrypt_text(TEXT), key.encrypt_text(TEXT));

        assert_ne!(first, second, "nonce reused");
        assert_eq!(decrypt_text(&first, PASSWORD).as_deref(), Ok(TEXT));
        assert_eq!(decrypt_text(&second, PASSWORD).as_deref(), Ok(TEXT));
        assert_ne!(Key::new(PASSWORD).salt, key.salt, "salt reused");
    }

    #[test]
    fn wrong_password_modification_and_truncation_are_rejected() {
        let stored = Key::new(PASSWORD).encrypt_text(TEXT);
        assert_eq!(decrypt_text(&stored, "wrong"), Err(CryptoError::Rejected));

        let mut modified = sealed(&stored);
        *modified.last_mut().expect("tag") ^= 1;
        assert_eq!(
            decrypt_text(&text_of(&modified), PASSWORD),
            Err(CryptoError::Rejected)
        );

        let whole = sealed(&stored);
        assert_eq!(
            decrypt_text(&text_of(&whole[..whole.len() - 1]), PASSWORD),
            Err(CryptoError::Rejected)
        );
        assert_eq!(
            decrypt_text(&text_of(&whole[..SALT_LEN]), PASSWORD),
            Err(CryptoError::Corrupt)
        );
    }

    #[test]
    fn files_are_replaced_by_an_encrypted_copy() {
        let directory = tempfile::tempdir().expect("temp dir");
        let path = directory.path().join("note.txt");
        let path = path.to_str().expect("utf-8 path");
        fs::write(path, TEXT).expect("write");

        Key::new(PASSWORD).encrypt_file(path).expect("encrypt");

        assert!(!std::path::Path::new(path).exists(), "plain file left behind");
        let stored = fs::read(format!("{path}.enc")).expect("read");
        assert_eq!(decrypt_bytes(&stored, PASSWORD).as_deref(), Ok(TEXT.as_bytes()));
        assert_eq!(decrypt_bytes(&stored, "wrong"), Err(CryptoError::Rejected));
    }

    #[test]
    fn data_written_by_older_versions_still_decrypts() {
        let old = new_magic_crypt!(PASSWORD, 256);
        assert_eq!(
            decrypt_text(&old.encrypt_str_to_base64(TEXT), PASSWORD).as_deref(),
            Ok(TEXT)
        );
        assert_eq!(
            decrypt_bytes(&old.encrypt_str_to_bytes(TEXT), PASSWORD).as_deref(),
            Ok(TEXT.as_bytes())
        );
    }

    #[test]
    fn empty_text_stays_empty() {
        assert_eq!(Key::new(PASSWORD).encrypt_text(""), "");
        assert_eq!(decrypt_text("", PASSWORD).as_deref(), Ok(""));
    }
}
