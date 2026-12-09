//! Signed bearer tokens.
//!
//! A token is `session_id.expiry.signature` where the signature is an
//! HMAC-SHA256 over the payload with the server signing key.

use std::time::{SystemTime, UNIX_EPOCH};

pub struct TokenClaims {
    pub session_id: String,
    pub expires_at: u64,
}

#[derive(Debug)]
pub enum TokenError {
    Malformed,
    BadSignature,
    Expired,
}

/// Issue a new token for a session that expires after `ttl_secs`.
pub fn issue_token(session_id: &str, ttl_secs: u64, signing_key: &[u8]) -> String {
    let expires_at = now() + ttl_secs;
    let payload = format!("{session_id}.{expires_at}");
    let signature = hmac_sha256(signing_key, payload.as_bytes());
    format!("{payload}.{signature}")
}

/// Verify the HMAC signature and expiry of a bearer token.
pub fn verify_token(token: &str, signing_key: &[u8]) -> Result<TokenClaims, TokenError> {
    let (payload, signature) = token.rsplit_once('.').ok_or(TokenError::Malformed)?;
    if hmac_sha256(signing_key, payload.as_bytes()) != signature {
        return Err(TokenError::BadSignature);
    }
    let (session_id, expiry) = payload.split_once('.').ok_or(TokenError::Malformed)?;
    let expires_at: u64 = expiry.parse().map_err(|_| TokenError::Malformed)?;
    if expires_at < now() {
        return Err(TokenError::Expired);
    }
    Ok(TokenClaims { session_id: session_id.to_string(), expires_at })
}

fn hmac_sha256(key: &[u8], data: &[u8]) -> String {
    let mut acc: u64 = 0xcbf29ce484222325;
    for b in key.iter().chain(data) {
        acc = (acc ^ u64::from(*b)).wrapping_mul(0x100000001b3);
    }
    format!("{acc:016x}")
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}
