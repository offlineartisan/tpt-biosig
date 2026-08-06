//! Passphrase-derived authentication for the dashboard.
//!
//! A single operator passphrase is stretched with **Argon2id** into a 32-byte
//! master key. That key is then used as an HMAC-SHA256 secret to mint and
//! verify compact bearer tokens:
//!
//! ```text
//! token := BASE64URL(claims_json) "." BASE64URL(HMAC-SHA256(key, claims_json))
//! ```
//!
//! This mirrors the key-derivation scheme the gateway uses for payload
//! encryption/integrity (Argon2 key + HMAC-SHA256, see Phase 11) so the same
//! passphrase can unlock both tiers.

use std::fmt;
use std::time::{SystemTime, UNIX_EPOCH};

use argon2::{Algorithm, Argon2, Params, Version};
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use base64::Engine as _;
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha2::Sha256;

type HmacSha256 = Hmac<Sha256>;

/// Length of the Argon2-derived master key, in bytes.
pub const KEY_LEN: usize = 32;
/// Length of the Argon2 salt, in bytes.
pub const SALT_LEN: usize = 16;
/// Default token lifetime (seconds).
pub const DEFAULT_TTL_SECS: u64 = 12 * 60 * 60;

/// Errors produced while deriving keys or handling tokens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthError {
    /// Argon2 key derivation failed (bad parameters or salt).
    KeyDerivation,
    /// The passphrase did not match the one bound to this service.
    BadPassphrase,
    /// The token was not `payload.signature` or was not valid base64/JSON.
    MalformedToken,
    /// The token signature did not verify against the derived key.
    BadSignature,
    /// The token's `exp` claim is in the past.
    Expired,
}

impl fmt::Display for AuthError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = match self {
            AuthError::KeyDerivation => "argon2 key derivation failed",
            AuthError::BadPassphrase => "invalid passphrase",
            AuthError::MalformedToken => "malformed token",
            AuthError::BadSignature => "invalid token signature",
            AuthError::Expired => "token expired",
        };
        f.write_str(s)
    }
}

impl std::error::Error for AuthError {}

/// Claims carried inside an issued token.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenClaims {
    /// Subject (operator or device label).
    pub sub: String,
    /// Issued-at, seconds since the Unix epoch.
    pub iat: u64,
    /// Expiry, seconds since the Unix epoch.
    pub exp: u64,
}

impl TokenClaims {
    /// `true` when `now_secs` is at or past [`TokenClaims::exp`].
    #[must_use]
    pub fn is_expired_at(&self, now_secs: u64) -> bool {
        now_secs >= self.exp
    }
}

/// Seconds since the Unix epoch (saturating to 0 before 1970).
#[must_use]
pub fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Issues and verifies passphrase-derived session tokens.
///
/// The service keeps only the derived key and the salt; the passphrase itself
/// is never retained.
pub struct AuthService {
    key: [u8; KEY_LEN],
    salt: [u8; SALT_LEN],
    ttl_secs: u64,
}

impl fmt::Debug for AuthService {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AuthService")
            .field("key", &"<redacted>")
            .field("ttl_secs", &self.ttl_secs)
            .finish()
    }
}

/// Argon2id parameters used for key stretching (19 MiB, t=2, p=1).
fn argon2() -> Result<Argon2<'static>, AuthError> {
    let params =
        Params::new(19 * 1024, 2, 1, Some(KEY_LEN)).map_err(|_| AuthError::KeyDerivation)?;
    Ok(Argon2::new(Algorithm::Argon2id, Version::V0x13, params))
}

fn derive_key(passphrase: &str, salt: &[u8; SALT_LEN]) -> Result<[u8; KEY_LEN], AuthError> {
    let mut key = [0u8; KEY_LEN];
    argon2()?
        .hash_password_into(passphrase.as_bytes(), salt, &mut key)
        .map_err(|_| AuthError::KeyDerivation)?;
    Ok(key)
}

impl AuthService {
    /// Derive a master key from `passphrase` using a fresh random salt.
    ///
    /// # Errors
    /// Returns [`AuthError::KeyDerivation`] if Argon2 rejects the parameters.
    pub fn new(passphrase: &str) -> Result<Self, AuthError> {
        let mut salt = [0u8; SALT_LEN];
        rand::RngCore::fill_bytes(&mut rand::rngs::OsRng, &mut salt);
        Self::with_salt(passphrase, salt)
    }

    /// Derive a master key from `passphrase` using an explicit `salt`.
    ///
    /// Use this when the derived key must be stable across restarts (so that
    /// previously issued tokens keep verifying).
    ///
    /// # Errors
    /// Returns [`AuthError::KeyDerivation`] if Argon2 rejects the parameters.
    pub fn with_salt(passphrase: &str, salt: [u8; SALT_LEN]) -> Result<Self, AuthError> {
        let key = derive_key(passphrase, &salt)?;
        Ok(Self {
            key,
            salt,
            ttl_secs: DEFAULT_TTL_SECS,
        })
    }

    /// Override the lifetime applied to newly issued tokens.
    #[must_use]
    pub fn with_ttl_secs(mut self, ttl_secs: u64) -> Self {
        self.ttl_secs = ttl_secs;
        self
    }

    /// The salt used for key derivation (persist this alongside config).
    #[must_use]
    pub fn salt(&self) -> [u8; SALT_LEN] {
        self.salt
    }

    /// Token lifetime in seconds.
    #[must_use]
    pub fn ttl_secs(&self) -> u64 {
        self.ttl_secs
    }

    /// Constant-time check that `candidate` derives the same key as the
    /// passphrase bound to this service.
    #[must_use]
    pub fn verify_passphrase(&self, candidate: &str) -> bool {
        match derive_key(candidate, &self.salt) {
            Ok(k) => constant_time_eq(&k, &self.key),
            Err(_) => false,
        }
    }

    /// Mint a token for `subject`, valid for [`AuthService::ttl_secs`].
    ///
    /// # Errors
    /// Returns [`AuthError::MalformedToken`] if the claims cannot be encoded.
    pub fn issue_token(&self, subject: &str) -> Result<String, AuthError> {
        self.issue_token_at(subject, unix_now_secs())
    }

    /// Mint a token as if the current time were `now_secs` (testable variant).
    ///
    /// # Errors
    /// Returns [`AuthError::MalformedToken`] if the claims cannot be encoded.
    pub fn issue_token_at(&self, subject: &str, now_secs: u64) -> Result<String, AuthError> {
        let claims = TokenClaims {
            sub: subject.to_string(),
            iat: now_secs,
            exp: now_secs.saturating_add(self.ttl_secs),
        };
        let payload = serde_json::to_vec(&claims).map_err(|_| AuthError::MalformedToken)?;
        let sig = self.sign(&payload);
        Ok(format!("{}.{}", B64.encode(payload), B64.encode(sig)))
    }

    /// Verify a token's signature and expiry, returning its claims.
    ///
    /// # Errors
    /// [`AuthError::MalformedToken`], [`AuthError::BadSignature`] or
    /// [`AuthError::Expired`].
    pub fn verify_token(&self, token: &str) -> Result<TokenClaims, AuthError> {
        self.verify_token_at(token, unix_now_secs())
    }

    /// Verify a token as if the current time were `now_secs`.
    ///
    /// # Errors
    /// [`AuthError::MalformedToken`], [`AuthError::BadSignature`] or
    /// [`AuthError::Expired`].
    pub fn verify_token_at(&self, token: &str, now_secs: u64) -> Result<TokenClaims, AuthError> {
        let (payload_b64, sig_b64) = token.split_once('.').ok_or(AuthError::MalformedToken)?;
        let payload = B64
            .decode(payload_b64.as_bytes())
            .map_err(|_| AuthError::MalformedToken)?;
        let sig = B64
            .decode(sig_b64.as_bytes())
            .map_err(|_| AuthError::MalformedToken)?;

        let mut mac = HmacSha256::new_from_slice(&self.key).map_err(|_| AuthError::BadSignature)?;
        mac.update(&payload);
        mac.verify_slice(&sig)
            .map_err(|_| AuthError::BadSignature)?;

        let claims: TokenClaims =
            serde_json::from_slice(&payload).map_err(|_| AuthError::MalformedToken)?;
        if claims.is_expired_at(now_secs) {
            return Err(AuthError::Expired);
        }
        Ok(claims)
    }

    /// Authenticate a passphrase and, on success, mint a token for it.
    ///
    /// # Errors
    /// [`AuthError::BadPassphrase`] when the passphrase does not match.
    pub fn login(&self, passphrase: &str, subject: &str) -> Result<String, AuthError> {
        if !self.verify_passphrase(passphrase) {
            return Err(AuthError::BadPassphrase);
        }
        self.issue_token(subject)
    }

    /// HMAC-SHA256 over arbitrary bytes with the derived key. Also usable for
    /// packet integrity tags (Phase 11).
    #[must_use]
    pub fn sign(&self, data: &[u8]) -> [u8; 32] {
        let mut mac = HmacSha256::new_from_slice(&self.key).expect("hmac accepts any key length");
        mac.update(data);
        mac.finalize().into_bytes().into()
    }
}

/// Length-checked, branch-free byte comparison.
fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn svc() -> AuthService {
        AuthService::with_salt("correct horse battery staple", [7u8; SALT_LEN]).expect("derive")
    }

    #[test]
    fn token_roundtrip() {
        let a = svc();
        let token = a.issue_token("operator").expect("issue");
        let claims = a.verify_token(&token).expect("verify");
        assert_eq!(claims.sub, "operator");
        assert!(claims.exp > claims.iat);
    }

    #[test]
    fn rejects_tampered_token() {
        let a = svc();
        let token = a.issue_token("operator").expect("issue");
        let mut bad = token.clone();
        bad.pop();
        bad.push(if token.ends_with('A') { 'B' } else { 'A' });
        assert!(a.verify_token(&bad).is_err());
    }

    #[test]
    fn rejects_foreign_key() {
        let a = svc();
        let b = AuthService::with_salt("another passphrase", [7u8; SALT_LEN]).expect("derive");
        let token = a.issue_token("operator").expect("issue");
        assert_eq!(b.verify_token(&token), Err(AuthError::BadSignature));
    }

    #[test]
    fn rejects_expired_token() {
        let a = svc().with_ttl_secs(10);
        let token = a.issue_token_at("operator", 1_000).expect("issue");
        assert_eq!(
            a.verify_token_at(&token, 1_005).map(|c| c.sub),
            Ok("operator".to_string())
        );
        assert_eq!(a.verify_token_at(&token, 1_010), Err(AuthError::Expired));
    }

    #[test]
    fn passphrase_check() {
        let a = svc();
        assert!(a.verify_passphrase("correct horse battery staple"));
        assert!(!a.verify_passphrase("wrong"));
        assert_eq!(a.login("wrong", "x"), Err(AuthError::BadPassphrase));
        assert!(a.login("correct horse battery staple", "x").is_ok());
    }

    #[test]
    fn salt_changes_key() {
        let a = AuthService::with_salt("pass", [1u8; SALT_LEN]).expect("derive");
        let b = AuthService::with_salt("pass", [2u8; SALT_LEN]).expect("derive");
        assert_ne!(a.sign(b"data"), b.sign(b"data"));
    }
}
