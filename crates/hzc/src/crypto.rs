//! Password-based key derivation and XChaCha20-Poly1305 AEAD.

use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use std::io;

pub const SALT_LEN: usize = 16;
pub const NONCE_LEN: usize = 24;
pub const KEY_LEN: usize = 32;

/// Derive a 32-byte key from `password` and `salt` using Argon2id.
pub fn derive_key(password: &str, salt: &[u8; SALT_LEN]) -> io::Result<[u8; KEY_LEN]> {
    let params = Params::new(65_536, 3, 1, Some(KEY_LEN))
        .map_err(|e| io::Error::new(io::ErrorKind::Other, format!("argon2 params: {e}")))?;
    let argon2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let mut key = [0u8; KEY_LEN];
    argon2
        .hash_password_into(password.as_bytes(), salt, &mut key)
        .map_err(|e| io::Error::new(io::ErrorKind::Other, format!("key derivation failed: {e}")))?;
    Ok(key)
}

/// Encrypt `plaintext` with XChaCha20-Poly1305; returns ciphertext || tag.
pub fn encrypt(
    key: &[u8; KEY_LEN],
    nonce: &[u8; NONCE_LEN],
    plaintext: &[u8],
) -> io::Result<Vec<u8>> {
    let cipher = XChaCha20Poly1305::new(key.into());
    cipher
        .encrypt(XNonce::from_slice(nonce), plaintext)
        .map_err(|_| io::Error::new(io::ErrorKind::Other, "encryption failed"))
}

/// Decrypt AEAD blob; fails on wrong password or tampered data.
pub fn decrypt(
    key: &[u8; KEY_LEN],
    nonce: &[u8; NONCE_LEN],
    ciphertext: &[u8],
) -> io::Result<Vec<u8>> {
    let cipher = XChaCha20Poly1305::new(key.into());
    cipher
        .decrypt(XNonce::from_slice(nonce), ciphertext)
        .map_err(|_| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "decryption failed (wrong password or corrupt file)",
            )
        })
}
