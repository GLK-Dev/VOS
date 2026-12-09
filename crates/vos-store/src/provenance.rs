//! Signed provenance for `.vos/memory.jsonl` records using SSH signatures (`ssh-keygen -Y`).
//!
//! Every record line may carry a `prov` object: who wrote it, the SHA-256 of its canonical
//! content, and an optional armored SSH signature over a fixed message. Signatures use the
//! `vos` namespace and are checked against a Git-style `allowed_signers` file.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::StoreError;

/// SSH signature namespace used for every VOS sync signature.
pub const SIGNATURE_NAMESPACE: &str = "vos";

/// Who wrote a sync record and what exactly they wrote.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Provenance {
    pub signer: String,
    /// SHA-256 (hex) of the canonical record JSON.
    pub content_hash: String,
    /// Armored `ssh-keygen -Y sign` signature over [`signed_message`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sig: Option<String>,
}

/// Identity and optional SSH key used to stamp exported records.
#[derive(Debug, Clone, Default)]
pub struct SyncSigner {
    pub signer: String,
    /// Private key, or public key whose private half lives in `ssh-agent`.
    pub key: Option<SigningKey>,
}

/// Source of an SSH signing key.
#[derive(Debug, Clone)]
pub enum SigningKey {
    /// Path to a key file (`~/` is expanded).
    Path(PathBuf),
    /// Literal public key (Git's `key::ssh-ed25519 AAAA...` form); the agent signs.
    Literal(String),
}

impl SyncSigner {
    /// Resolves the signer identity and key.
    ///
    /// Identity: `signer`, else Git `user.email`, else `user.name`, else `unknown`.
    /// Key: `key` when given; when `use_git_key` is set, Git's `user.signingkey` provided
    /// `gpg.format` is `ssh`. Without a key, records get unsigned provenance (hash only).
    pub fn resolve(
        root: Option<&Path>,
        signer: Option<&str>,
        key: Option<&str>,
        use_git_key: bool,
    ) -> Result<Self, StoreError> {
        let signer = signer
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| git_config(root, "user.email"))
            .or_else(|| git_config(root, "user.name"))
            .unwrap_or_else(|| "unknown".to_string());
        let key = match key.map(str::trim).filter(|k| !k.is_empty()) {
            Some(k) => Some(parse_key(k)),
            None if use_git_key => {
                if git_config(root, "gpg.format").as_deref() != Some("ssh") {
                    return Err(StoreError::InvalidInput(
                        "git gpg.format is not `ssh`; pass --sign-key <path> instead".to_string(),
                    ));
                }
                let raw = git_config(root, "user.signingkey").ok_or_else(|| {
                    StoreError::InvalidInput("git user.signingkey is not set".to_string())
                })?;
                Some(parse_key(&raw))
            }
            None => None,
        };
        Ok(Self { signer, key })
    }
}

fn parse_key(raw: &str) -> SigningKey {
    if let Some(literal) = raw.strip_prefix("key::") {
        return SigningKey::Literal(literal.trim().to_string());
    }
    if raw.starts_with("ssh-") || raw.starts_with("ecdsa-") || raw.starts_with("sk-") {
        return SigningKey::Literal(raw.to_string());
    }
    SigningKey::Path(expand_home(raw))
}

fn expand_home(raw: &str) -> PathBuf {
    if let Some(rest) = raw.strip_prefix("~/").or_else(|| raw.strip_prefix("~\\")) {
        let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"));
        if let Some(home) = home {
            return PathBuf::from(home).join(rest);
        }
    }
    PathBuf::from(raw)
}

fn git_config(root: Option<&Path>, key: &str) -> Option<String> {
    let mut cmd = Command::new("git");
    if let Some(r) = root {
        cmd.arg("-C").arg(r);
    }
    let out = cmd.args(["config", "--get", key]).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let value = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!value.is_empty()).then_some(value)
}

/// SHA-256 hex digest of `text`.
pub fn sha256_hex(text: &str) -> String {
    let digest = Sha256::digest(text.as_bytes());
    let mut out = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// The exact bytes covered by a record signature.
pub fn signed_message(kind: &str, id: &str, content_hash: &str) -> String {
    format!("vos-sync-v1\n{kind}\n{id}\n{content_hash}\n")
}

/// Temporary file removed on drop.
struct TempFile(PathBuf);

impl TempFile {
    fn create(suffix: &str, contents: &str) -> Result<Self, StoreError> {
        let path = std::env::temp_dir().join(format!("vos-sync-{}{suffix}", uuid::Uuid::new_v4()));
        std::fs::write(&path, contents)?;
        Ok(Self(path))
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn run_ssh_keygen(args: &[&std::ffi::OsStr], stdin: &str) -> Result<std::process::Output, StoreError> {
    let mut child = Command::new("ssh-keygen")
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| StoreError::InvalidInput(format!("cannot run ssh-keygen: {e}")))?;
    if let Some(mut input) = child.stdin.take() {
        input.write_all(stdin.as_bytes())?;
    }
    Ok(child.wait_with_output()?)
}

/// Signs `message` with `key` in the `vos` namespace and returns the armored signature.
pub fn sign_message(key: &SigningKey, message: &str) -> Result<String, StoreError> {
    let _literal_guard;
    let key_path: PathBuf = match key {
        SigningKey::Path(p) => p.clone(),
        SigningKey::Literal(pubkey) => {
            let tmp = TempFile::create(".pub", &format!("{pubkey}\n"))?;
            let p = tmp.0.clone();
            _literal_guard = tmp;
            p
        }
    };
    let out = run_ssh_keygen(
        &[
            "-Y".as_ref(),
            "sign".as_ref(),
            "-n".as_ref(),
            SIGNATURE_NAMESPACE.as_ref(),
            "-f".as_ref(),
            key_path.as_os_str(),
        ],
        message,
    )?;
    let sig = String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n");
    if !out.status.success() || !sig.contains("BEGIN SSH SIGNATURE") {
        let detail = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(StoreError::InvalidInput(format!(
            "ssh-keygen could not sign with {}: {detail}",
            key_path.display()
        )));
    }
    Ok(sig.trim_end().to_string())
}

/// Checks an armored signature for `signer` against an `allowed_signers` file.
pub fn verify_signature(
    allowed_signers: &Path,
    signer: &str,
    message: &str,
    signature: &str,
) -> Result<bool, StoreError> {
    let sig_file = TempFile::create(".sig", &format!("{}\n", signature.trim_end()))?;
    let out = run_ssh_keygen(
        &[
            "-Y".as_ref(),
            "verify".as_ref(),
            "-f".as_ref(),
            allowed_signers.as_os_str(),
            "-I".as_ref(),
            signer.as_ref(),
            "-n".as_ref(),
            SIGNATURE_NAMESPACE.as_ref(),
            "-s".as_ref(),
            sig_file.0.as_os_str(),
        ],
        message,
    )?;
    Ok(out.status.success())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_hex_matches_known_vector() {
        assert_eq!(
            sha256_hex("abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn parse_key_handles_git_literals_and_paths() {
        assert!(matches!(parse_key("key::ssh-ed25519 AAAA x"), SigningKey::Literal(k) if k == "ssh-ed25519 AAAA x"));
        assert!(matches!(parse_key("ssh-ed25519 AAAA"), SigningKey::Literal(_)));
        assert!(matches!(parse_key("/keys/id_ed25519"), SigningKey::Path(p) if p == Path::new("/keys/id_ed25519")));
    }

    #[test]
    fn explicit_signer_wins_over_git_config() {
        let s = SyncSigner::resolve(None, Some(" alice@example.com "), None, false).unwrap();
        assert_eq!(s.signer, "alice@example.com");
        assert!(s.key.is_none());
    }
}
