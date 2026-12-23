//! Persistent storage for sync-only configuration secrets (relay auth token
//! and end-to-end encryption password).
//!
//! This is deliberately independent of both the local vault key and the OS
//! keyring:
//! - toggling/re-keying vault encryption never re-encrypts or invalidates sync
//!   credentials;
//! - no macOS Keychain / Secret Service access is needed to load or save them;
//! - the end-to-end encryption password still controls the actual payload encryption;
//!   this file only protects the configuration at rest with a per-install key
//!   stored next to it (0600 on Unix).
//!
//! Syncing on a locked encrypted vault still requires unlocking the local vault
//! to read/write credential plaintext, but that is a local-data requirement,
//! not a sync-encryption dependency.

use crate::vault::VaultManager;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

const KEY_FILE: &str = "sync-secrets.key";
const DATA_FILE: &str = "sync-secrets.enc";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncSecrets {
    #[serde(default)]
    pub auth_token: String,
    #[serde(default)]
    pub sync_password: String,
}

#[derive(Serialize, Deserialize)]
struct StoredSyncSecrets {
    nonce: Vec<u8>,
    ciphertext: Vec<u8>,
}

fn store_dir() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("termimus")
}

fn read_key_file(dir: &Path) -> Result<Option<[u8; 32]>, String> {
    let path = dir.join(KEY_FILE);
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("Could not read sync key file: {e}")),
    };
    if bytes.len() != 32 {
        return Err("Stored sync key file is corrupted".to_string());
    }
    let mut key = [0u8; 32];
    key.copy_from_slice(&bytes);
    Ok(Some(key))
}

fn load_or_create_key(dir: &Path) -> Result<[u8; 32], String> {
    match read_key_file(dir) {
        Ok(Some(key)) => return Ok(key),
        Ok(None) => {}
        Err(_) => {
            // A corrupted key file must not make sync settings permanently
            // unsaveable: replace it and drop the now-unreadable data file.
            let _ = std::fs::remove_file(dir.join(DATA_FILE));
            let _ = std::fs::remove_file(dir.join(KEY_FILE));
        }
    }
    std::fs::create_dir_all(dir)
        .map_err(|e| format!("Could not create sync config directory: {e}"))?;
    let mut key = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut key);
    let path = dir.join(KEY_FILE);
    std::fs::write(&path, key).map_err(|e| format!("Could not write sync key file: {e}"))?;
    restrict_permissions(&path)?;
    Ok(key)
}

fn restrict_permissions(path: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
            .map_err(|e| format!("Could not restrict permissions on {}: {e}", path.display()))?;
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
    Ok(())
}

/// Save the sync config secrets. Empty strings delete the stored entry.
pub fn save(auth_token: &str, sync_password: &str) -> Result<(), String> {
    save_in(&store_dir(), auth_token, sync_password)
}

/// Load the sync config secrets (`None` if nothing is stored or the file can
/// no longer be decrypted).
pub fn load() -> Result<Option<SyncSecrets>, String> {
    load_in(&store_dir())
}

fn save_in(dir: &Path, auth_token: &str, sync_password: &str) -> Result<(), String> {
    let data_path = dir.join(DATA_FILE);
    if auth_token.is_empty() && sync_password.is_empty() {
        return match std::fs::remove_file(&data_path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!("Could not delete stored sync secrets: {e}")),
        };
    }

    let key = load_or_create_key(dir)?;
    let plain = serde_json::to_vec(&SyncSecrets {
        auth_token: auth_token.to_string(),
        sync_password: sync_password.to_string(),
    })
    .map_err(|e| format!("Could not serialize sync secrets: {e}"))?;
    let (ciphertext, nonce) =
        VaultManager::encrypt_with_key(&key, &plain).map_err(|e| e.to_string())?;
    let stored = StoredSyncSecrets { nonce, ciphertext };
    let bytes = serde_json::to_vec(&stored)
        .map_err(|e| format!("Could not serialize sync secrets file: {e}"))?;

    std::fs::create_dir_all(dir)
        .map_err(|e| format!("Could not create sync config directory: {e}"))?;
    std::fs::write(&data_path, bytes)
        .map_err(|e| format!("Could not write stored sync secrets: {e}"))?;
    restrict_permissions(&data_path)?;
    Ok(())
}

fn load_in(dir: &Path) -> Result<Option<SyncSecrets>, String> {
    let data_path = dir.join(DATA_FILE);
    let bytes = match std::fs::read(&data_path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("Could not read stored sync secrets: {e}")),
    };
    let key = match read_key_file(dir) {
        Ok(Some(key)) => key,
        Ok(None) | Err(_) => {
            let _ = std::fs::remove_file(&data_path);
            return Ok(None);
        }
    };
    let stored: StoredSyncSecrets = match serde_json::from_slice(&bytes) {
        Ok(stored) => stored,
        Err(_) => {
            let _ = std::fs::remove_file(&data_path);
            return Ok(None);
        }
    };
    let plain = match VaultManager::decrypt_with_key(&key, &stored.ciphertext, &stored.nonce) {
        Ok(plain) => plain,
        Err(_) => {
            // Stale file (e.g. key file was regenerated): ask the user to enter
            // sync settings again instead of blocking sync forever.
            let _ = std::fs::remove_file(&data_path);
            return Ok(None);
        }
    };
    match serde_json::from_slice::<SyncSecrets>(&plain) {
        Ok(secrets) => Ok(Some(secrets)),
        Err(_) => {
            let _ = std::fs::remove_file(&data_path);
            Ok(None)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "termimus-sync-secrets-{}-{}",
            tag,
            uuid::Uuid::new_v4()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn secrets_round_trip_without_vault_or_keyring() {
        let dir = temp_dir("roundtrip");
        save_in(&dir, "relay-token-123", "sync-pass-456").unwrap();

        // The stored file must not contain either plaintext secret.
        let raw = std::fs::read(dir.join(DATA_FILE)).unwrap();
        let raw_text = String::from_utf8_lossy(&raw);
        assert!(!raw_text.contains("relay-token-123"));
        assert!(!raw_text.contains("sync-pass-456"));

        let loaded = load_in(&dir).unwrap().unwrap();
        assert_eq!(loaded.auth_token, "relay-token-123");
        assert_eq!(loaded.sync_password, "sync-pass-456");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn empty_save_deletes_the_entry_and_missing_files_return_none() {
        let dir = temp_dir("delete");
        assert!(load_in(&dir).unwrap().is_none());
        save_in(&dir, "tok", "pw").unwrap();
        save_in(&dir, "", "").unwrap();
        assert!(!dir.join(DATA_FILE).exists());
        assert!(load_in(&dir).unwrap().is_none());

        // A missing key file makes an orphaned data file unusable, not fatal.
        save_in(&dir, "tok2", "pw2").unwrap();
        std::fs::remove_file(dir.join(KEY_FILE)).unwrap();
        assert!(load_in(&dir).unwrap().is_none());
        assert!(!dir.join(DATA_FILE).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupted_key_file_is_replaced_when_saving_again() {
        let dir = temp_dir("corruptkey");
        std::fs::write(dir.join(KEY_FILE), b"short").unwrap();
        assert!(load_in(&dir).unwrap().is_none());
        save_in(&dir, "new-token", "new-pass").unwrap();
        let loaded = load_in(&dir).unwrap().unwrap();
        assert_eq!(loaded.auth_token, "new-token");
        assert_eq!(loaded.sync_password, "new-pass");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn key_and_data_files_are_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let dir = temp_dir("mode");
        save_in(&dir, "tok", "pw").unwrap();
        let key_mode = std::fs::metadata(dir.join(KEY_FILE))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        let data_mode = std::fs::metadata(dir.join(DATA_FILE))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(key_mode, 0o600);
        assert_eq!(data_mode, 0o600);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
