//! Host-side security primitives for tpt-biosig gateway payloads.
//!
//! Covers Phase 11 items that live on the gateway (not the `no_std` firmware):
//!
//! * **Payload integrity** — `HMAC-SHA256` over the postcard-serialized
//!   [`BiometricPacket`].
//! * **Gateway E2EE** — `ChaCha20-Poly1305` encryption of a packet with an
//!   `HMAC-SHA256` *over the ciphertext* (encrypt-then-MAC), the key derived
//!   from a user passphrase via `Argon2id`.
//! * **Off-site backup** — `ChaCha20-Poly1305` envelope for blob encryption.
//!
//! All routines are constant-time-safe via the underlying crates and never
//! allocate on the firmware side (this crate is `std`-only and consumed by the
//! gateway / dashboard).

#![forbid(unsafe_code)]

use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::aead::Aead;
use chacha20poly1305::{ChaCha20Poly1305, KeyInit, Nonce};
use hmac::{Hmac, Mac};
use sha2::Sha256;
use tpt_biosig_core::raw::BiometricPacket;

/// Symmetric key length (256 bits).
pub const KEY_LEN: usize = 32;
/// ChaCha20-Poly1305 nonce length (96 bits).
pub const NONCE_LEN: usize = 12;

/// A 256-bit symmetric key.
pub type Key = [u8; KEY_LEN];

type HmacSha256 = Hmac<Sha256>;

/// Compute `HMAC-SHA256(key, data)`.
pub fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; KEY_LEN] {
    let mut mac = <HmacSha256 as Mac>::new_from_slice(key).expect("key length ok");
    mac.update(data);
    mac.finalize().into_bytes().into()
}

/// A postcard-encoded packet plus its integrity tag.
#[derive(Clone, Debug, PartialEq)]
pub struct SignedPacket {
    /// Postcard-encoded [`BiometricPacket`].
    pub payload: Vec<u8>,
    /// `HMAC-SHA256(key, payload)`.
    pub tag: [u8; KEY_LEN],
}

/// Sign a packet: encode it, then tag the encoding.
pub fn sign_packet(packet: &BiometricPacket, key: &Key) -> SignedPacket {
    let payload = postcard::to_allocvec(packet).expect("encode packet");
    let tag = hmac_sha256(key, &payload);
    SignedPacket { payload, tag }
}

/// Verify a [`SignedPacket`]'s tag and decode it. Returns `None` on any
/// tampering or decode failure.
pub fn open_signed(signed: &SignedPacket, key: &Key) -> Option<BiometricPacket> {
    let expected = hmac_sha256(key, &signed.payload);
    if !constant_time_eq(&expected, &signed.tag) {
        return None;
    }
    postcard::from_bytes(&signed.payload).ok()
}

/// An encrypted, authenticated packet (encrypt-then-MAC).
#[derive(Clone, Debug, PartialEq)]
pub struct SealedPacket {
    /// Random 96-bit nonce used for the AEAD.
    pub nonce: [u8; NONCE_LEN],
    /// AEAD ciphertext (includes the Poly1305 tag).
    pub ciphertext: Vec<u8>,
    /// `HMAC-SHA256(key, nonce || ciphertext)` for integrity of the ciphertext.
    pub mac: [u8; KEY_LEN],
}

/// Encrypt-then-MAC a packet with `key`. Nonce is generated from the OS RNG.
pub fn seal(packet: &BiometricPacket, key: &Key) -> SealedPacket {
    let mut nonce = [0u8; NONCE_LEN];
    getrandom::getrandom(&mut nonce).expect("rng");
    seal_with_nonce(packet, key, &nonce)
}

/// Deterministic variant of [`seal`] taking an explicit nonce (used by tests
/// and by callers that manage nonce uniqueness themselves).
pub fn seal_with_nonce(
    packet: &BiometricPacket,
    key: &Key,
    nonce: &[u8; NONCE_LEN],
) -> SealedPacket {
    let plaintext = postcard::to_allocvec(packet).expect("encode packet");
    let cipher = ChaCha20Poly1305::new(key.into());
    let nonce_obj = Nonce::from_slice(nonce);
    let ciphertext = cipher
        .encrypt(nonce_obj, plaintext.as_slice())
        .expect("aead encrypt");
    let mut mac_input = Vec::with_capacity(NONCE_LEN + ciphertext.len());
    mac_input.extend_from_slice(nonce);
    mac_input.extend_from_slice(&ciphertext);
    let mac = hmac_sha256(key, &mac_input);
    SealedPacket {
        nonce: *nonce,
        ciphertext,
        mac,
    }
}

/// Open a [`SealedPacket`]: verify the MAC, then AEAD-decrypt.
pub fn open(sealed: &SealedPacket, key: &Key) -> Option<BiometricPacket> {
    let mut mac_input = Vec::with_capacity(NONCE_LEN + sealed.ciphertext.len());
    mac_input.extend_from_slice(&sealed.nonce);
    mac_input.extend_from_slice(&sealed.ciphertext);
    let expected = hmac_sha256(key, &mac_input);
    if !constant_time_eq(&expected, &sealed.mac) {
        return None;
    }
    let cipher = ChaCha20Poly1305::new(key.into());
    let plaintext = cipher
        .decrypt(
            Nonce::from_slice(&sealed.nonce),
            sealed.ciphertext.as_slice(),
        )
        .ok()?;
    postcard::from_bytes(&plaintext).ok()
}

/// A `ChaCha20-Poly1305` backup envelope for arbitrary blobs.
#[derive(Clone, Debug, PartialEq)]
pub struct BackupEnvelope {
    pub nonce: [u8; NONCE_LEN],
    pub ciphertext: Vec<u8>,
}

/// Encrypt a backup blob (random nonce).
pub fn encrypt_backup(plaintext: &[u8], key: &Key) -> BackupEnvelope {
    let mut nonce = [0u8; NONCE_LEN];
    getrandom::getrandom(&mut nonce).expect("rng");
    encrypt_backup_with_nonce(plaintext, key, &nonce)
}

/// Deterministic variant of [`encrypt_backup`].
pub fn encrypt_backup_with_nonce(
    plaintext: &[u8],
    key: &Key,
    nonce: &[u8; NONCE_LEN],
) -> BackupEnvelope {
    let cipher = ChaCha20Poly1305::new(key.into());
    let ciphertext = cipher
        .encrypt(Nonce::from_slice(nonce), plaintext)
        .expect("aead encrypt");
    BackupEnvelope {
        nonce: *nonce,
        ciphertext,
    }
}

/// Decrypt a [`BackupEnvelope`].
pub fn decrypt_backup(env: &BackupEnvelope, key: &Key) -> Option<Vec<u8>> {
    let cipher = ChaCha20Poly1305::new(key.into());
    cipher
        .decrypt(Nonce::from_slice(&env.nonce), env.ciphertext.as_slice())
        .ok()
}

/// Derive a 256-bit key from a passphrase and salt using Argon2id.
///
/// `salt` must be at least 8 bytes; only the first 16 are used. Use
/// [`random_salt`] for a fresh salt and persist it alongside the ciphertext.
pub fn derive_key(passphrase: &str, salt: &[u8]) -> Key {
    let salt = &salt[..salt.len().min(16).max(8)];
    let argon2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, Params::default());
    let mut out = [0u8; KEY_LEN];
    argon2
        .hash_password_into(passphrase.as_bytes(), salt, &mut out)
        .expect("argon2");
    out
}

/// Generate a fresh 16-byte salt for [`derive_key`].
pub fn random_salt() -> [u8; 16] {
    let mut s = [0u8; 16];
    getrandom::getrandom(&mut s).expect("rng");
    s
}

/// Constant-time comparison (lengths are fixed at 32 here, but kept explicit).
fn constant_time_eq(a: &[u8; KEY_LEN], b: &[u8; KEY_LEN]) -> bool {
    let mut diff = 0u8;
    for i in 0..KEY_LEN {
        diff |= a[i] ^ b[i];
    }
    diff == 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use tpt_biosig_core::raw::PpgRawSample;

    #[test]
    fn signed_packet_roundtrip_and_tamper() {
        let key = [7u8; KEY_LEN];
        let p = BiometricPacket::Ppg(PpgRawSample::new(1, 2, 3));
        let signed = sign_packet(&p, &key);
        let back = open_signed(&signed, &key).expect("verify");
        assert_eq!(p, back);

        // Tamper with the payload → must reject.
        let mut evil = signed.clone();
        evil.payload[0] ^= 0xFF;
        assert!(open_signed(&evil, &key).is_none());

        // Wrong key → must reject.
        let wrong = [9u8; KEY_LEN];
        assert!(open_signed(&signed, &wrong).is_none());
    }

    #[test]
    fn sealed_packet_roundtrip_and_tamper() {
        let key = [3u8; KEY_LEN];
        let p = BiometricPacket::Ppg(PpgRawSample::new(11, 22, 33));
        let sealed = seal_with_nonce(&p, &key, &[1u8; NONCE_LEN]);
        let back = open(&sealed, &key).expect("open");
        assert_eq!(p, back);

        let mut evil = sealed.clone();
        evil.ciphertext[0] ^= 0x01;
        assert!(open(&evil, &key).is_none());

        let wrong = [5u8; KEY_LEN];
        assert!(open(&sealed, &wrong).is_none());
    }

    #[test]
    fn backup_envelope_roundtrip() {
        let key = [1u8; KEY_LEN];
        let blob = b"confidential biometric export".to_vec();
        let env = encrypt_backup_with_nonce(&blob, &key, &[2u8; NONCE_LEN]);
        let plain = decrypt_backup(&env, &key).expect("decrypt");
        assert_eq!(plain, blob);
    }

    #[test]
    fn argon2id_deterministic() {
        let salt = [0xABu8; 16];
        let k1 = derive_key("correct horse battery staple", &salt);
        let k2 = derive_key("correct horse battery staple", &salt);
        assert_eq!(k1, k2);
        let k3 = derive_key("wrong passphrase", &salt);
        assert_ne!(k1, k3);
    }

    #[test]
    fn e2ee_pipeline_with_argon2() {
        let salt = random_salt();
        let key = derive_key("user-passphrase", &salt);
        let p = BiometricPacket::Ppg(PpgRawSample::new(100, 200, 999));
        let sealed = seal(&p, &key);
        let back = open(&sealed, &key).expect("e2ee open");
        assert_eq!(p, back);
    }
}
