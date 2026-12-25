//! Password-based encryption: Argon2id for the key, XChaCha20-Poly1305 for data.

use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};

use crate::{Error, Result};

const NONCE_LEN: usize = 24;

#[derive(Debug, Clone, Copy)]
pub(crate) struct KdfParams {
    pub salt: [u8; 16],
    pub memory_kib: u32,
    pub iterations: u32,
    pub lanes: u32,
}

impl KdfParams {
    pub fn fresh() -> Result<Self> {
        Ok(Self {
            salt: random()?,
            memory_kib: 64 * 1024,
            iterations: 3,
            lanes: 1,
        })
    }
}

pub(crate) fn random<const N: usize>() -> Result<[u8; N]> {
    let mut buf = [0u8; N];
    getrandom::fill(&mut buf).map_err(Error::other)?;
    Ok(buf)
}

pub(crate) struct Cipher(XChaCha20Poly1305);

impl Cipher {
    pub fn derive(password: &str, kdf: &KdfParams) -> Result<Self> {
        // Refuse settings that a hostile archive could use to exhaust memory.
        if kdf.memory_kib > 1024 * 1024 || kdf.iterations > 16 || kdf.lanes > 16 {
            return Err(Error::corrupt("unreasonable key settings"));
        }
        let params = Params::new(kdf.memory_kib, kdf.iterations, kdf.lanes, Some(32))
            .map_err(Error::other)?;
        let mut key = [0u8; 32];
        Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
            .hash_password_into(password.as_bytes(), &kdf.salt, &mut key)
            .map_err(Error::other)?;
        let cipher = XChaCha20Poly1305::new_from_slice(&key).map_err(Error::other)?;
        Ok(Self(cipher))
    }

    /// Encrypt `data`; the result is the nonce followed by the ciphertext.
    pub fn seal(&self, data: &[u8], aad: &[u8]) -> Result<Vec<u8>> {
        let nonce: [u8; NONCE_LEN] = random()?;
        let sealed = self
            .0
            .encrypt(&XNonce::from(nonce), Payload { msg: data, aad })
            .map_err(|_| Error::other("encryption failed"))?;
        let mut out = Vec::with_capacity(NONCE_LEN + sealed.len());
        out.extend_from_slice(&nonce);
        out.extend_from_slice(&sealed);
        Ok(out)
    }

    pub fn open(&self, data: &[u8], aad: &[u8]) -> Result<Vec<u8>> {
        if data.len() < NONCE_LEN {
            return Err(Error::corrupt("encrypted data is too short"));
        }
        let (nonce, sealed) = data.split_at(NONCE_LEN);
        let nonce: [u8; NONCE_LEN] = nonce.try_into().map_err(Error::other)?;
        self.0
            .decrypt(&XNonce::from(nonce), Payload { msg: sealed, aad })
            .map_err(|_| Error::WrongPassword)
    }
}
