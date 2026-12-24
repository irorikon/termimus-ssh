use crate::db::models::{Folder, Host, HostInput, Credential, KeychainItem, KeychainKeyInput, KeychainIdentityInput, PortForwardRule, PortForwardInput, ForwardType, Snippet, SnippetInput, KnownHost, BackupBundle, EncryptedBackupEnvelope, ImportSummary, SyncCredential, SyncSnapshot, SYNC_SNAPSHOT_FORMAT_VERSION, WorkspacePreset, WorkspacePresetInput, AiProvider, AiProviderInput};
use crate::sync_secrets::{self, SyncSecrets};
use crate::db::Database;
use crate::pty::PtyManager;
use crate::serial::SerialManager;
use crate::sftp::{self, FileEntry, SftpManager};
use crate::ssh::{SessionManager, SshAuth};
use crate::tunnel::TunnelManager;
use crate::vault::VaultManager;
use crate::ai::AiClient;
use chrono::Utc;
use keyring::Entry as KeyringEntry;
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::Arc;
use tauri::{AppHandle, Emitter, State};
use uuid::Uuid;

pub struct AppState {
    pub db: Arc<Database>,
    pub vault: Arc<VaultManager>,
    pub ssh: Arc<SessionManager>,
    pub sftp: Arc<SftpManager>,
    pub tunnel: Arc<TunnelManager>,
    pub pty: Arc<PtyManager>,
    pub serial: Arc<SerialManager>,
    pub ai: Arc<AiClient>,
}

#[derive(Serialize)]
pub struct VaultStatus {
    pub is_initialized: bool,
    pub is_unlocked: bool,
    pub encryption_enabled: bool,
}

#[tauri::command]
pub fn vault_status(state: State<AppState>) -> Result<VaultStatus, String> {
    let encryption_enabled = state.vault.encryption_enabled();
    let is_initialized = if encryption_enabled {
        state
            .db
            .get_vault_meta("salt")
            .map_err(|e| e.to_string())?
            .is_some()
    } else {
        // No-encryption mode needs no setup; the vault is always usable.
        true
    };
    let is_unlocked = state.vault.is_unlocked();
    Ok(VaultStatus {
        is_initialized,
        is_unlocked,
        encryption_enabled,
    })
}

const MIN_MASTER_PASSWORD_LEN: usize = 6;

#[tauri::command]
pub fn vault_setup(state: State<AppState>, password: String) -> Result<(), String> {
    if !state.vault.encryption_enabled() {
        return Err("Vault encryption is disabled. Enable it in Settings > Security & Vault first.".to_string());
    }
    if password.len() < MIN_MASTER_PASSWORD_LEN {
        return Err(format!("Password must be at least {MIN_MASTER_PASSWORD_LEN} characters long"));
    }
    let salt = VaultManager::generate_salt();
    let key = VaultManager::derive_key(&password, &salt)?;

    state
        .db
        .set_vault_meta("salt", &salt)
        .map_err(|e| e.to_string())?;

    state.vault.set_key(key);
    let (ciphertext, nonce) = state.vault.encrypt(VaultManager::verification_payload())?;
    state
        .db
        .set_vault_meta("verifier_ciphertext", &ciphertext)
        .map_err(|e| e.to_string())?;
    state
        .db
        .set_vault_meta("verifier_nonce", &nonce)
        .map_err(|e| e.to_string())?;

    Ok(())
}

#[tauri::command]
pub fn vault_unlock(state: State<AppState>, password: String) -> Result<bool, String> {
    if !state.vault.encryption_enabled() {
        return Ok(true);
    }
    let salt = state
        .db
        .get_vault_meta("salt")
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "Vault has not been initialized yet".to_string())?;

    let verifier_ct = state
        .db
        .get_vault_meta("verifier_ciphertext")
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "Corrupted vault state: verifier missing".to_string())?;

    let verifier_nonce = state
        .db
        .get_vault_meta("verifier_nonce")
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "Corrupted vault state: nonce missing".to_string())?;

    let key = VaultManager::derive_key(&password, &salt)?;
    state.vault.set_key(key);

    match state.vault.decrypt(&verifier_ct, &verifier_nonce) {
        Ok(decrypted) if decrypted == VaultManager::verification_payload() => Ok(true),
        _ => {
            state.vault.lock();
            Err("Incorrect master password".to_string())
        }
    }
}

#[tauri::command]
pub fn vault_lock(state: State<AppState>) -> Result<(), String> {
    if !state.vault.encryption_enabled() {
        return Ok(());
    }
    state.vault.lock();
    Ok(())
}

/// Turn vault encryption off: requires an unlocked vault, decrypts every
/// stored credential (and the stored sync secrets) into plaintext, and removes
/// the salt/verifier. The UI warns before calling this.
#[tauri::command]
pub fn vault_encryption_disable(state: State<AppState>) -> Result<(), String> {
    vault_encryption_disable_impl(&state)
}

fn vault_encryption_disable_impl(state: &AppState) -> Result<(), String> {
    if !state.vault.encryption_enabled() {
        return Ok(());
    }
    // A fresh vault has no salt/verifier to unlock, so choosing "skip
    // encryption" before setup must not require an unlock first. An
    // initialized vault still needs to be unlocked to decrypt its credentials.
    let initialized = state.db.vault_initialized().map_err(|e| e.to_string())?;
    if initialized && !state.vault.is_unlocked() {
        return Err("Unlock the vault before disabling encryption.".to_string());
    }

    let updated_credentials = if initialized {
        let now = Utc::now().to_rfc3339();
        let credentials = state.db.list_credentials().map_err(|e| e.to_string())?;
        let mut updated_credentials = Vec::with_capacity(credentials.len());
        for mut cred in credentials {
            let plain = state.vault.decrypt(&cred.ciphertext, &cred.nonce)?;
            cred.ciphertext = plain;
            cred.nonce = Vec::new();
            if let (Some(ct), Some(nonce)) = (cred.passphrase_ciphertext.take(), cred.passphrase_nonce.take()) {
                let plain_pp = state.vault.decrypt(&ct, &nonce)?;
                cred.passphrase_ciphertext = Some(plain_pp);
                cred.passphrase_nonce = Some(Vec::new());
            }
            cred.updated_at = now.clone();
            updated_credentials.push(cred);
        }
        updated_credentials
    } else {
        Vec::new()
    };

    state
        .db
        .set_vault_encryption_disabled(&updated_credentials)
        .map_err(|e| e.to_string())?;

    state.vault.lock();
    state.vault.set_encryption_enabled(false);
    // Only an initialized vault can have a stored key to remove.
    if initialized {
        let _ = vault_keyring_clear();
    }
    Ok(())
}

/// Turn vault encryption back on with a new master password: encrypts every
/// stored plaintext credential (and sync secrets) with a fresh Argon2id key.
#[tauri::command]
pub fn vault_encryption_enable(state: State<AppState>, password: String) -> Result<(), String> {
    vault_encryption_enable_impl(&state, password)
}

fn vault_encryption_enable_impl(state: &AppState, password: String) -> Result<(), String> {
    if state.vault.encryption_enabled() {
        return Ok(());
    }
    if password.len() < MIN_MASTER_PASSWORD_LEN {
        return Err(format!("Password must be at least {MIN_MASTER_PASSWORD_LEN} characters long"));
    }

    let salt = VaultManager::generate_salt();
    let key = VaultManager::derive_key(&password, &salt)?;

    let now = Utc::now().to_rfc3339();
    let credentials = state.db.list_credentials().map_err(|e| e.to_string())?;
    let mut updated_credentials = Vec::with_capacity(credentials.len());
    for mut cred in credentials {
        let (ct, nonce) = VaultManager::encrypt_with_key(&key, &cred.ciphertext)?;
        cred.ciphertext = ct;
        cred.nonce = nonce;
        if let Some(plain_pp) = cred.passphrase_ciphertext.take() {
            let (pct, pnonce) = VaultManager::encrypt_with_key(&key, &plain_pp)?;
            cred.passphrase_ciphertext = Some(pct);
            cred.passphrase_nonce = Some(pnonce);
        }
        cred.updated_at = now.clone();
        updated_credentials.push(cred);
    }

    let (verifier_ct, verifier_nonce) =
        VaultManager::encrypt_with_key(&key, VaultManager::verification_payload())?;
    // Switch in-memory mode before committing: if a concurrent command runs
    // between the commit and the mode flag it would treat the new ciphertext
    // as plaintext. Failing AES decryption is safer than returning garbage.
    state.vault.set_key(key);
    state.vault.set_encryption_enabled(true);
    if let Err(e) = state.db.set_vault_encryption_enabled(
        &salt,
        &verifier_ct,
        &verifier_nonce,
        &updated_credentials,
    ) {
        state.vault.lock();
        state.vault.set_encryption_enabled(false);
        return Err(e.to_string());
    }
    let _ = vault_keyring_clear();
    Ok(())
}

// ── OS Keyring helpers ──────────────────────────────────────────────────────
// Service + username identifiers used for every keyring entry.
const KEYRING_SERVICE: &str = "termimus";
const KEYRING_USER: &str = "vault-derived-key";

/// Persist the current in-memory derived key into the OS keyring (KWallet /
/// macOS Keychain / Windows Credential Manager). The key is hex-encoded so it
/// survives any keyring backend that only stores UTF-8 strings.
/// The vault MUST be unlocked before calling this.
#[tauri::command]
pub fn vault_keyring_save(state: State<AppState>) -> Result<(), String> {
    if !state.vault.encryption_enabled() {
        return Err("Vault encryption is disabled; OS keyring storage is unavailable.".to_string());
    }
    if !state.vault.is_unlocked() {
        return Err("Vault is locked — unlock it first before enabling OS Keyring.".to_string());
    }
    let hex_key = state.vault.export_key_hex()?;
    let entry = KeyringEntry::new(KEYRING_SERVICE, KEYRING_USER)
        .map_err(|e| format!("Keyring init failed: {e}"))?;
    entry
        .set_password(&hex_key)
        .map_err(|e| format!("Failed to save key to OS keyring: {e}"))?;
    Ok(())
}

/// Result of trying to unlock the vault from the OS keyring entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KeyringUnlock {
    Unlocked,
    /// No key is stored in the keyring (first run, or the user cleared it).
    NoEntry,
    /// The stored key no longer matches the vault verifier (master password
    /// changed elsewhere) — it was deleted and the vault left locked.
    StaleKey,
}

/// Internal helper to unlock the vault from a stored OS Keyring entry.
pub(crate) fn unlock_from_keyring_internal(state: &AppState) -> Result<KeyringUnlock, String> {
    if !state.vault.encryption_enabled() {
        return Ok(KeyringUnlock::NoEntry);
    }
    let entry = KeyringEntry::new(KEYRING_SERVICE, KEYRING_USER)
        .map_err(|e| format!("Keyring init failed: {e}"))?;

    let hex_key = match entry.get_password() {
        Ok(k) => k,
        Err(keyring::Error::NoEntry) => return Ok(KeyringUnlock::NoEntry),
        Err(e) => return Err(format!("Keyring read failed: {e}")),
    };

    // Decode hex → 32-byte key
    if hex_key.len() != 64 {
        return Err("Keyring entry is corrupted (unexpected length).".to_string());
    }
    let mut key_bytes = [0u8; 32];
    for (i, chunk) in hex_key.as_bytes().chunks(2).enumerate() {
        let byte_str = std::str::from_utf8(chunk).map_err(|_| "Invalid hex in keyring".to_string())?;
        key_bytes[i] = u8::from_str_radix(byte_str, 16)
            .map_err(|_| "Invalid hex in keyring".to_string())?;
    }

    // Verify the key is correct against the stored verifier before trusting it.
    state.vault.set_key(key_bytes);
    let verifier_ct = state
        .db
        .get_vault_meta("verifier_ciphertext")
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "Corrupted vault state: verifier missing".to_string())?;
    let verifier_nonce = state
        .db
        .get_vault_meta("verifier_nonce")
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "Corrupted vault state: nonce missing".to_string())?;

    match state.vault.decrypt(&verifier_ct, &verifier_nonce) {
        Ok(decrypted) if decrypted == VaultManager::verification_payload() => {
            Ok(KeyringUnlock::Unlocked)
        }
        _ => {
            // Key is stale (e.g. master password was changed elsewhere) — clear it.
            state.vault.lock();
            let _ = entry.delete_credential();
            Ok(KeyringUnlock::StaleKey)
        }
    }
}

/// Try to load the derived key from the OS keyring and unlock the vault
/// silently. Returns `true` if successful, `false` if the keyring has no
/// stored key (e.g. first run or keyring cleared). Hard errors (keyring
/// daemon unavailable) are surfaced as `Err`.
#[tauri::command]
pub fn vault_keyring_unlock(state: State<AppState>) -> Result<bool, String> {
    Ok(unlock_from_keyring_internal(&state)? == KeyringUnlock::Unlocked)
}

/// Check if a vault key is currently stored in the OS keyring.
#[tauri::command]
pub fn vault_keyring_has_key(state: State<AppState>) -> Result<bool, String> {
    if !state.vault.encryption_enabled() {
        return Ok(false);
    }
    let entry = KeyringEntry::new(KEYRING_SERVICE, KEYRING_USER)
        .map_err(|e| format!("Keyring init failed: {e}"))?;
    match entry.get_password() {
        Ok(_) => Ok(true),
        Err(keyring::Error::NoEntry) => Ok(false),
        Err(e) => Err(format!("Keyring read failed: {e}")),
    }
}

/// Check whether biometric hardware (e.g. Touch ID on macOS, Windows Hello
/// on Windows) is supported and enrolled.
///
/// Async so the check runs off the main thread: on Windows, `is_supported()`
/// blocks on `CheckAvailabilityAsync().join()`, which would freeze the UI if
/// called from a sync Tauri command.
#[tauri::command]
pub async fn vault_biometric_supported() -> bool {
    tokio::task::spawn_blocking(crate::biometric::is_supported)
        .await
        .unwrap_or(false)
}

/// Authenticate with biometric hardware (Touch ID) and unlock the vault
/// using the key persisted in the OS keyring.
#[tauri::command]
pub async fn vault_biometric_unlock(state: State<'_, AppState>) -> Result<bool, String> {
    if !state.vault.encryption_enabled() {
        return Err("Vault encryption is disabled; there is no vault to unlock.".to_string());
    }
    // Off the async runtime: on Windows `is_supported()` blocks on
    // `CheckAvailabilityAsync().join()`.
    let supported = tokio::task::spawn_blocking(crate::biometric::is_supported)
        .await
        .unwrap_or(false);
    if !supported {
        return Err("Biometric authentication is not supported or enrolled on this device.".to_string());
    }

    // Authenticate first, then read the keyring exactly once. Checking for the
    // key beforehand would read the keyring entry twice and, on macOS, can
    // raise a second keychain access prompt.
    let authenticated = tokio::task::spawn_blocking(|| {
        crate::biometric::authenticate("Unlock Termimus Vault")
    })
    .await
    .map_err(|e| format!("Biometric auth task error: {e}"))??;

    if !authenticated {
        return Ok(false);
    }

    match unlock_from_keyring_internal(&state)? {
        KeyringUnlock::Unlocked => Ok(true),
        KeyringUnlock::NoEntry => Err(
            "No saved vault key found in OS Keyring. Please unlock with master password first to enable biometric unlock."
                .to_string(),
        ),
        KeyringUnlock::StaleKey => Err(
            "The saved vault key is no longer valid. Please unlock with your master password."
                .to_string(),
        ),
    }
}

/// Remove the stored key from the OS keyring (when user disables the feature
/// or changes master password).
#[tauri::command]
pub fn vault_keyring_clear() -> Result<(), String> {
    let entry = KeyringEntry::new(KEYRING_SERVICE, KEYRING_USER)
        .map_err(|e| format!("Keyring init failed: {e}"))?;
    match entry.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(format!("Failed to clear keyring entry: {e}")),
    }
}

/// Change the master password: verifies the old password, re-derives a new
/// key, re-encrypts every credential, updates the verifier, and clears any
/// stale keyring entry so the user must re-enable OS Keyring with the new key.
#[tauri::command]
pub fn vault_change_password(
    state: State<AppState>,
    old_password: String,
    new_password: String,
) -> Result<(), String> {
    if !state.vault.encryption_enabled() {
        return Err("Vault encryption is disabled. Enable it first to set a master password.".to_string());
    }
    if new_password.len() < MIN_MASTER_PASSWORD_LEN {
        return Err(format!("New password must be at least {MIN_MASTER_PASSWORD_LEN} characters."));
    }

    // 1. Verify old password against stored verifier.
    let salt = state
        .db
        .get_vault_meta("salt")
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "Vault not initialized".to_string())?;
    let old_key = VaultManager::derive_key(&old_password, &salt)?;

    let verifier_ct = state
        .db
        .get_vault_meta("verifier_ciphertext")
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "Corrupted vault state".to_string())?;
    let verifier_nonce = state
        .db
        .get_vault_meta("verifier_nonce")
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "Corrupted vault state".to_string())?;

    match VaultManager::decrypt_with_key(&old_key, &verifier_ct, &verifier_nonce) {
        Ok(decrypted) if decrypted == VaultManager::verification_payload() => {}
        _ => {
            return Err("Current password is incorrect.".to_string());
        }
    }

    // 2. Derive new key with a fresh salt.
    let new_salt = VaultManager::generate_salt();
    let new_key = VaultManager::derive_key(&new_password, &new_salt)?;

    // 3. Re-encrypt every decryptable credential with the new key.
    let credentials = state.db.list_credentials().map_err(|e| e.to_string())?;
    let mut updated_credentials = Vec::new();

    for mut cred in credentials {
        // Try decrypting credential with old_key. If an orphaned/incompatible entry exists
        // (e.g. from an earlier interrupted re-encryption), safely skip it rather than bricking
        // the user from ever changing their master password.
        match VaultManager::decrypt_with_key(&old_key, &cred.ciphertext, &cred.nonce) {
            Ok(plaintext) => {
                let (new_ct, new_nonce) = VaultManager::encrypt_with_key(&new_key, &plaintext)?;
                cred.ciphertext = new_ct;
                cred.nonce = new_nonce;

                // Re-encrypt passphrase if present.
                if let (Some(pp_ct), Some(pp_nonce)) = (&cred.passphrase_ciphertext, &cred.passphrase_nonce) {
                    if let Ok(pp_plain) = VaultManager::decrypt_with_key(&old_key, pp_ct, pp_nonce) {
                        let (new_pp_ct, new_pp_nonce) = VaultManager::encrypt_with_key(&new_key, &pp_plain)?;
                        cred.passphrase_ciphertext = Some(new_pp_ct);
                        cred.passphrase_nonce = Some(new_pp_nonce);
                    }
                }

                cred.updated_at = chrono::Utc::now().to_rfc3339();
                updated_credentials.push(cred);
            }
            Err(e) => {
                eprintln!("[Vault] Warning: skipping undecryptable credential during re-keying (id: {}): {}", cred.id, e);
            }
        }
    }

    // 4. Generate new verifier payload with new key.
    let (new_verifier_ct, new_verifier_nonce) =
        VaultManager::encrypt_with_key(&new_key, VaultManager::verification_payload())?;

    // 5. Atomically commit salt, verifiers and re-encrypted credentials in one
    // SQLite transaction. Sync config lives in its own store, so it does not
    // need to be re-encrypted here.
    state
        .db
        .rekey_vault(
            &new_salt,
            &new_verifier_ct,
            &new_verifier_nonce,
            &updated_credentials,
        )
        .map_err(|e| e.to_string())?;

    // 6. Update in-memory vault key so ongoing operations remain unlocked.
    state.vault.set_key(new_key);

    // 7. Clear stale keyring entry so user must re-enable with new key.
    let _ = vault_keyring_clear();

    Ok(())
}

/// Hard-reset the vault: wipes all credentials and vault metadata so the user
/// can set a new master password. This is a destructive operation — all SSH
/// keys and passwords stored in the vault are permanently lost.
#[tauri::command]
pub fn vault_reset(state: State<AppState>) -> Result<(), String> {
    let was_enabled = state.vault.encryption_enabled();
    state.vault.lock();
    // Clear keyring entry.
    let _ = vault_keyring_clear();
    // Wipe all credential data and vault meta.
    state.db.reset_vault().map_err(|e| e.to_string())?;
    // Preserve the no-encryption choice across Reset: deleting all metadata
    // must not silently switch the vault back into encrypted mode.
    if !was_enabled {
        state
            .db
            .set_vault_meta(crate::db::VAULT_ENCRYPTION_ENABLED_KEY, b"0")
            .map_err(|e| e.to_string())?;
    }
    state.vault.set_encryption_enabled(was_enabled);
    Ok(())
}

#[tauri::command]
pub fn host_list(state: State<AppState>) -> Result<Vec<Host>, String> {
    state.db.list_hosts().map_err(|e| e.to_string())
}

/// The credential an edited host keeps when the form gave no new one: the
/// saved credential, unless the password was `cleared` or it is of another
/// kind than the login method (a private key must never be sent as a password).
fn kept_credential(db: &Database, existing: &Host, auth_method: &str, cleared: bool) -> Result<Option<String>, String> {
    let Some(id) = &existing.credential_id else { return Ok(None) };
    if auth_method == "agent" {
        return Ok(Some(id.clone()));
    }
    let kind = db.get_credential(id).map_err(|e| e.to_string())?.map(|c| c.kind);
    Ok((!cleared && kind.as_deref() == Some(auth_method)).then(|| id.clone()))
}

#[tauri::command]
pub fn host_save(state: State<AppState>, input: HostInput, host_id: Option<String>) -> Result<Host, String> {
    let now = Utc::now().to_rfc3339();
    let id = host_id.unwrap_or_else(|| Uuid::new_v4().to_string());
    let existing = state.db.get_host(&id).map_err(|e| e.to_string())?;

    // A Keychain item was picked from the dropdown — link directly to it,
    // no new anonymous credential needed.
    let mut credential_id = input.credential_id;
    // An empty password (rather than none) means the field was cleared: the
    // user wants to be asked when connecting.
    let password_cleared =
        input.auth_method == "password" && input.secret.as_deref().is_some_and(|s| s.trim().is_empty());

    if credential_id.is_none() {
        if let Some(secret) = input.secret {
            if !secret.trim().is_empty() {
                if !state.vault.is_unlocked() {
                    return Err("Vault must be unlocked to save credentials".to_string());
                }
                let (ciphertext, nonce) = state.vault.encrypt(secret.as_bytes())?;
                let (passphrase_ciphertext, passphrase_nonce) = match input.passphrase {
                    Some(p) if !p.trim().is_empty() => {
                        let (ct, n) = state.vault.encrypt(p.as_bytes())?;
                        (Some(ct), Some(n))
                    }
                    _ => (None, None),
                };

                let cred_id = if let Some(existing_cred_id) = existing.as_ref().and_then(|h| h.credential_id.as_ref()) {
                    if let Ok(Some(existing_cred)) = state.db.get_credential(existing_cred_id) {
                        if existing_cred.name.is_empty() {
                            existing_cred_id.clone()
                        } else {
                            Uuid::new_v4().to_string()
                        }
                    } else {
                        Uuid::new_v4().to_string()
                    }
                } else {
                    Uuid::new_v4().to_string()
                };

                let cred = Credential {
                    id: cred_id,
                    kind: input.auth_method.clone(),
                    ciphertext,
                    nonce,
                    passphrase_ciphertext,
                    passphrase_nonce,
                    // Anonymous one-off credential, not shown in the Keychain list.
                    name: String::new(),
                    key_type: String::new(),
                    public_key: String::new(),
                    fingerprint: String::new(),
                    username: None,
                    created_at: now.clone(),
                    updated_at: now.clone(),
                };
                state.db.save_credential(&cred).map_err(|e| e.to_string())?;
                credential_id = Some(cred.id);
            }
        }
    }

    let created_at = existing.as_ref().map(|h| h.created_at.clone()).unwrap_or_else(|| now.clone());

    if credential_id.is_none() {
        if let Some(h) = &existing {
            credential_id = kept_credential(&state.db, h, &input.auth_method, password_cleared)?;
        }
    }

    let last_connected_at = existing.as_ref().and_then(|h| h.last_connected_at.clone());
    let os_icon = if input.os_icon.is_some() {
        input.os_icon
    } else {
        existing.as_ref().and_then(|h| h.os_icon.clone())
    };
    let jump_host_id = input.jump_host_id;

    let host = Host {
        id,
        folder_id: input.folder_id,
        label: input.label,
        address: input.address,
        port: input.port,
        username: input.username,
        auth_method: input.auth_method,
        credential_id,
        tags: input.tags,
        last_connected_at,
        os_icon,
        jump_host_id,
        created_at,
        updated_at: now,
    };

    state.db.save_host(&host).map_err(|e| e.to_string())?;

    // A cleared one-off password belongs to this host only: remove it.
    if password_cleared && host.credential_id.is_none() {
        if let Some(old_id) = existing.and_then(|h| h.credential_id) {
            let old = state.db.get_credential(&old_id).map_err(|e| e.to_string())?;
            if old.is_some_and(|c| c.name.is_empty() && c.kind == "password") {
                state.db.delete_credential(&old_id).map_err(|e| e.to_string())?;
            }
        }
    }
    Ok(host)
}

#[tauri::command]
pub fn host_delete(state: State<AppState>, id: String) -> Result<(), String> {
    state.db.delete_host(&id).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn folder_list(state: State<AppState>) -> Result<Vec<Folder>, String> {
    state.db.list_folders().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn folder_save(
    state: State<AppState>,
    name: String,
    parent_id: Option<String>,
    id: Option<String>,
) -> Result<Folder, String> {
    let parent_id = parent_id.filter(|p| !p.is_empty());
    if let Some(pid) = &parent_id {
        state.db.validate_folder_parent(id.as_deref(), pid)?;
    }
    let now = Utc::now().to_rfc3339();
    let (id, created_at) = if let Some(fid) = id {
        let existing = state.db.get_folder(&fid).map_err(|e| e.to_string())?;
        let cat = existing.map(|f| f.created_at).unwrap_or_else(|| now.clone());
        (fid, cat)
    } else {
        (Uuid::new_v4().to_string(), now.clone())
    };
    let folder = Folder {
        id,
        name,
        parent_id,
        created_at,
        updated_at: now,
    };
    state.db.save_folder(&folder).map_err(|e| e.to_string())?;
    Ok(folder)
}

#[tauri::command]
pub fn folder_delete(state: State<AppState>, id: String) -> Result<(), String> {
    state.db.delete_folder(&id).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn snippet_folder_list(state: State<AppState>) -> Result<Vec<Folder>, String> {
    state.db.list_snippet_folders().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn snippet_folder_save(
    state: State<AppState>,
    name: String,
    parent_id: Option<String>,
    id: Option<String>,
) -> Result<Folder, String> {
    let parent_id = parent_id.filter(|p| !p.is_empty());
    if let Some(pid) = &parent_id {
        state.db.validate_snippet_folder_parent(id.as_deref(), pid)?;
    }
    let now = Utc::now().to_rfc3339();
    let (id, created_at) = if let Some(fid) = id {
        let existing = state.db.get_snippet_folder(&fid).map_err(|e| e.to_string())?;
        let cat = existing.map(|f| f.created_at).unwrap_or_else(|| now.clone());
        (fid, cat)
    } else {
        (Uuid::new_v4().to_string(), now.clone())
    };
    let folder = Folder {
        id,
        name,
        parent_id,
        created_at,
        updated_at: now,
    };
    state.db.save_snippet_folder(&folder).map_err(|e| e.to_string())?;
    Ok(folder)
}

#[tauri::command]
pub fn snippet_folder_delete(state: State<AppState>, id: String) -> Result<(), String> {
    state.db.delete_snippet_folder(&id).map_err(|e| e.to_string())
}

fn resolve_host_auth(state: &AppState, host: &Host) -> Result<SshAuth, String> {
    match host.auth_method.as_str() {
        "password" => {
            // No stored password (e.g. an imported host, or the field was
            // left empty): log in like `ssh user@host`, with the SSH agent
            // if one is running, otherwise by asking the user.
            let Some(cred_id) = &host.credential_id else {
                return Ok(SshAuth::Interactive);
            };
            let cred = state
                .db
                .get_credential(cred_id)
                .map_err(|e| e.to_string())?
                .ok_or_else(|| "Credential record not found".to_string())?;
            let bytes = state.vault.decrypt(&cred.ciphertext, &cred.nonce)?;
            let secret =
                String::from_utf8(bytes).map_err(|e| format!("Invalid utf-8 password: {e}"))?;
            Ok(SshAuth::Password(secret))
        }
        "private_key" => {
            let (pem, passphrase) = if let Some(cred_id) = &host.credential_id {
                let cred = state
                    .db
                    .get_credential(cred_id)
                    .map_err(|e| e.to_string())?
                    .ok_or_else(|| "Credential record not found".to_string())?;

                if cred.kind == "public_key" {
                    return Err(format!(
                        "Keychain item '{}' is a Public Key only (starts with ssh-rsa/ssh-ed25519). SSH login requires your matching Private Key (which starts with '-----BEGIN ... PRIVATE KEY-----', e.g. from ~/.ssh/id_rsa or ~/.ssh/id_ed25519 without .pub).",
                        cred.name
                    ));
                }

                let pem_bytes = state.vault.decrypt(&cred.ciphertext, &cred.nonce)?;
                let pem_str = String::from_utf8(pem_bytes).map_err(|e| format!("Invalid utf-8 PEM: {e}"))?;

                if crate::sshkey::is_public_key_text(&pem_str) {
                    return Err("The configured key is an OpenSSH Public Key (starts with ssh-rsa/ssh-ed25519). SSH client login requires the Private Key (starts with '-----BEGIN ... PRIVATE KEY-----'), not the public key.".to_string());
                }

                let pp = match (&cred.passphrase_ciphertext, &cred.passphrase_nonce) {
                    (Some(ct), Some(n)) => {
                        let bytes = state.vault.decrypt(ct, n)?;
                        Some(String::from_utf8(bytes).map_err(|e| format!("Invalid passphrase: {e}"))?)
                    }
                    _ => None,
                };
                (pem_str, pp)
            } else {
                return Err("No private key configured for this host".to_string());
            };
            Ok(SshAuth::PrivateKey { pem, passphrase })
        }
        // No credential is needed: the local SSH agent (e.g. Bitwarden,
        // 1Password, or the system OpenSSH agent) holds the key and signs
        // the login challenge. No private key material is read or stored.
        "agent" => Ok(SshAuth::Agent),
        _ => Err(format!("Unsupported auth method: {}", host.auth_method)),
    }
}

#[tauri::command]
pub async fn ssh_connect(
    app: AppHandle,
    state: State<'_, AppState>,
    host_id: String,
    session_id: String,
    cols: u16,
    rows: u16,
) -> Result<(), String> {
    let host = state
        .db
        .get_host(&host_id)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "Host not found".to_string())?;

    let auth = resolve_host_auth(&state, &host)?;

    let jump_host = if let Some(ref jid) = host.jump_host_id {
        let jump = state
            .db
            .get_host(jid)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "Jump Host / Bastion server not found".to_string())?;
        let jump_auth = resolve_host_auth(&state, &jump)?;
        Some(crate::ssh::JumpHostConfig {
            address: jump.address,
            port: jump.port,
            username: jump.username,
            auth: jump_auth,
        })
    } else {
        None
    };

    let result = state
        .ssh
        .connect(
            app,
            state.db.clone(),
            session_id,
            Some(host_id.clone()),
            host.address,
            host.port,
            host.username,
            auth,
            cols,
            rows,
            jump_host,
        )
        .await;

    if result.is_ok() {
        let _ = state.db.touch_host_last_connected(&host_id);
    }

    result
}

/// Where a Quick Connect session to an unsaved host connects.
#[derive(Debug, Deserialize)]
pub struct AdhocTarget {
    pub address: String,
    pub port: u16,
    pub username: String,
}

/// Quick Connect to a host that is not saved: there is no host row and no
/// stored credential, so the login uses the SSH agent if one is running and
/// otherwise asks the user for a password (or keyboard-interactive answers).
/// Host key verification goes through `SshClientHandler` like every
/// connection.
#[tauri::command]
pub async fn ssh_connect_adhoc(
    app: AppHandle,
    state: State<'_, AppState>,
    session_id: String,
    target: AdhocTarget,
    cols: u16,
    rows: u16,
) -> Result<(), String> {
    let address = target.address.trim().to_string();
    let username = target.username.trim().to_string();
    let port = target.port;
    if address.is_empty() {
        return Err("No host address given".to_string());
    }
    if username.is_empty() {
        return Err("No username given".to_string());
    }
    if port == 0 {
        return Err("Invalid port".to_string());
    }

    state
        .ssh
        .connect(
            app,
            state.db.clone(),
            session_id,
            None,
            address,
            port,
            username,
            crate::ssh::SshAuth::Interactive,
            cols,
            rows,
            None,
        )
        .await
}

#[tauri::command]
pub async fn ssh_write(
    state: State<'_, AppState>,
    session_id: String,
    data: Vec<u8>,
) -> Result<(), String> {
    state.ssh.write(&session_id, data).await
}

#[tauri::command]
pub async fn ssh_resize(
    state: State<'_, AppState>,
    session_id: String,
    cols: u16,
    rows: u16,
) -> Result<(), String> {
    state.ssh.resize(&session_id, cols, rows).await
}

#[tauri::command]
pub async fn ssh_disconnect(
    state: State<'_, AppState>,
    session_id: String,
) -> Result<(), String> {
    state.ssh.disconnect(&session_id).await
}

// ================= LOCAL PTY COMMANDS =================

#[tauri::command]
pub fn local_pty_default_shell() -> String {
    PtyManager::detect_default_shell()
}

#[tauri::command]
pub async fn local_pty_spawn(
    state: State<'_, AppState>,
    app: AppHandle,
    session_id: String,
    cols: u16,
    rows: u16,
    shell: Option<String>,
) -> Result<String, String> {
    state.pty.spawn(app, session_id, cols, rows, shell).await
}

#[tauri::command]
pub async fn local_pty_write(
    state: State<'_, AppState>,
    session_id: String,
    data: Vec<u8>,
) -> Result<(), String> {
    state.pty.write(&session_id, &data).await
}

#[tauri::command]
pub async fn local_pty_resize(
    state: State<'_, AppState>,
    session_id: String,
    cols: u16,
    rows: u16,
) -> Result<(), String> {
    state.pty.resize(&session_id, cols, rows).await
}

#[tauri::command]
pub async fn local_pty_kill(
    state: State<'_, AppState>,
    session_id: String,
) -> Result<(), String> {
    state.pty.kill(&session_id).await
}

// ================= SERIAL PORT COMMANDS =================

#[tauri::command]
pub fn serial_list_ports() -> Vec<String> {
    crate::serial::list_available_ports()
}

#[tauri::command]
pub async fn serial_open(
    state: State<'_, AppState>,
    app: AppHandle,
    session_id: String,
    port_name: String,
    baud_rate: u32,
    data_bits: Option<u8>,
    parity: Option<String>,
    stop_bits: Option<u8>,
    flow_control: Option<String>,
) -> Result<(), String> {
    state
        .serial
        .open(
            app,
            session_id,
            port_name,
            baud_rate,
            data_bits,
            parity,
            stop_bits,
            flow_control,
        )
        .await
}

#[tauri::command]
pub async fn serial_write(
    state: State<'_, AppState>,
    session_id: String,
    data: Vec<u8>,
) -> Result<(), String> {
    state.serial.write(&session_id, &data)
}

#[tauri::command]
pub async fn serial_close(
    state: State<'_, AppState>,
    session_id: String,
) -> Result<(), String> {
    state.serial.close(&session_id)
}

// ================= SSH KEY COMMANDS =================

#[derive(Debug, Clone, Serialize)]
pub struct GeneratedKeyPairDto {
    pub private_key_pem: String,
    pub public_key_openssh: String,
}

/// Generates a brand new SSH key pair (Ed25519, RSA or ECDSA) for use as a
/// host's private key. Returns both halves so the UI can show the public
/// key immediately for copying onto the remote server; the private key is
/// only persisted (encrypted) once the user saves the host.
#[tauri::command]
pub fn key_generate(algorithm: String, comment: String) -> Result<GeneratedKeyPairDto, String> {
    let pair = crate::sshkey::generate_keypair(&algorithm, &comment)?;
    Ok(GeneratedKeyPairDto {
        private_key_pem: pair.private_key_pem,
        public_key_openssh: pair.public_key_openssh,
    })
}

/// Derives the OpenSSH public key line from a private key PEM the user
/// pasted or imported, so it can be copied onto the remote server's
/// `~/.ssh/authorized_keys` without ever needing the public key stored
/// separately.
#[tauri::command]
pub fn key_derive_public(pem: String, passphrase: Option<String>) -> Result<String, String> {
    crate::sshkey::derive_public_key(&pem, passphrase.as_deref())
}

// ================= KEYCHAIN COMMANDS =================
//
// The Keychain is a Termius-style library of reusable, named credentials
// (SSH keys and password identities). A host's `credential_id` links to
// one of these instead of every host owning its own copy — pick once,
// reuse across every server.

#[tauri::command]
pub fn keychain_list(state: State<AppState>) -> Result<Vec<KeychainItem>, String> {
    state
        .db
        .list_keychain_items()
        .map_err(|e| e.to_string())
}

/// Saves (or updates, if `item_id` is given) a named SSH key in the Keychain.
/// The algorithm badge, OpenSSH public key and fingerprint are re-derived
/// server-side from the PEM so the UI never has to trust client-supplied values.
#[tauri::command]
pub fn keychain_save_key(
    state: State<AppState>,
    input: KeychainKeyInput,
    item_id: Option<String>,
) -> Result<KeychainItem, String> {
    if !state.vault.is_unlocked() {
        return Err("Vault must be unlocked to save Keychain items".to_string());
    }
    if input.name.trim().is_empty() {
        return Err("Key name is required".to_string());
    }

    let existing = if let Some(ref id) = item_id {
        state.db.get_credential(id).map_err(|e| e.to_string())?
    } else {
        None
    };

    let (kind, ciphertext, nonce, passphrase_ciphertext, passphrase_nonce, key_type, public_key, fingerprint) =
        if input.private_key_pem.trim().is_empty() {
            if let Some(ref c) = existing {
                (
                    c.kind.clone(),
                    c.ciphertext.clone(),
                    c.nonce.clone(),
                    c.passphrase_ciphertext.clone(),
                    c.passphrase_nonce.clone(),
                    c.key_type.clone(),
                    c.public_key.clone(),
                    c.fingerprint.clone(),
                )
            } else {
                return Err("Private key is required".to_string());
            }
        } else {
            let details = crate::sshkey::inspect_key(&input.private_key_pem, input.passphrase.as_deref())?;
            let kind = if details.is_public_key_only {
                "public_key".to_string()
            } else {
                "private_key".to_string()
            };

            let (ciphertext, nonce) = state.vault.encrypt(input.private_key_pem.as_bytes())?;
            let (passphrase_ciphertext, passphrase_nonce) = match &input.passphrase {
                Some(p) if !p.trim().is_empty() => {
                    let (ct, n) = state.vault.encrypt(p.as_bytes())?;
                    (Some(ct), Some(n))
                }
                _ => (None, None),
            };
            (
                kind,
                ciphertext,
                nonce,
                passphrase_ciphertext,
                passphrase_nonce,
                details.algorithm,
                details.public_key,
                details.fingerprint,
            )
        };

    let now = Utc::now().to_rfc3339();
    let id = item_id.unwrap_or_else(|| Uuid::new_v4().to_string());
    let created_at = existing.map(|c| c.created_at).unwrap_or_else(|| now.clone());

    let cred = Credential {
        id,
        kind,
        ciphertext,
        nonce,
        passphrase_ciphertext,
        passphrase_nonce,
        name: input.name.trim().to_string(),
        key_type,
        public_key,
        fingerprint,
        username: input.username.filter(|u| !u.trim().is_empty()),
        created_at,
        updated_at: now,
    };
    state.db.save_credential(&cred).map_err(|e| e.to_string())?;
    Ok(KeychainItem::from(&cred))
}

/// Saves (or updates, if `item_id` is given) a named password identity in the Keychain.
#[tauri::command]
pub fn keychain_save_identity(
    state: State<AppState>,
    input: KeychainIdentityInput,
    item_id: Option<String>,
) -> Result<KeychainItem, String> {
    if !state.vault.is_unlocked() {
        return Err("Vault must be unlocked to save Keychain items".to_string());
    }
    if input.name.trim().is_empty() {
        return Err("Identity name is required".to_string());
    }
    if input.password.is_empty() {
        return Err("Password is required".to_string());
    }

    let (ciphertext, nonce) = state.vault.encrypt(input.password.as_bytes())?;

    let now = Utc::now().to_rfc3339();
    let id = item_id.unwrap_or_else(|| Uuid::new_v4().to_string());
    let existing = state.db.get_credential(&id).map_err(|e| e.to_string())?;
    let created_at = existing.map(|c| c.created_at).unwrap_or_else(|| now.clone());

    let cred = Credential {
        id,
        kind: "password".to_string(),
        ciphertext,
        nonce,
        passphrase_ciphertext: None,
        passphrase_nonce: None,
        name: input.name.trim().to_string(),
        key_type: String::new(),
        public_key: String::new(),
        fingerprint: String::new(),
        username: input.username.filter(|u| !u.trim().is_empty()),
        created_at,
        updated_at: now,
    };
    state.db.save_credential(&cred).map_err(|e| e.to_string())?;
    Ok(KeychainItem::from(&cred))
}

#[tauri::command]
pub fn keychain_delete(state: State<AppState>, id: String) -> Result<(), String> {
    state.db.delete_credential(&id).map_err(|e| e.to_string())
}

/// Returns the OpenSSH public key for a stored Keychain SSH key, so it can
/// be copied without re-deriving it from ciphertext on every render.
#[tauri::command]
pub fn keychain_get_public_key(state: State<AppState>, id: String) -> Result<String, String> {
    let cred = state
        .db
        .get_credential(&id)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "Keychain item not found".to_string())?;
    if cred.public_key.is_empty() {
        return Err("This Keychain item has no public key".to_string());
    }
    Ok(cred.public_key)
}

#[derive(serde::Serialize)]
pub struct DecryptedKeyDetails {
    pub private_key_pem: String,
    pub passphrase: Option<String>,
}

/// Returns the decrypted private key and passphrase for a stored Keychain SSH key.
#[tauri::command]
pub fn keychain_get_private_key(state: State<AppState>, id: String) -> Result<DecryptedKeyDetails, String> {
    if !state.vault.is_unlocked() {
        return Err("Vault must be unlocked to view key".to_string());
    }
    let cred = state
        .db
        .get_credential(&id)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "Keychain item not found".to_string())?;

    let bytes = state.vault.decrypt(&cred.ciphertext, &cred.nonce)?;
    let private_key_pem = String::from_utf8(bytes).map_err(|e| format!("Invalid utf-8 PEM: {e}"))?;

    let passphrase = match (&cred.passphrase_ciphertext, &cred.passphrase_nonce) {
        (Some(ct), Some(n)) => {
            let pb = state.vault.decrypt(ct, n)?;
            Some(String::from_utf8(pb).map_err(|e| format!("Invalid utf-8 passphrase: {e}"))?)
        }
        _ => None,
    };

    Ok(DecryptedKeyDetails {
        private_key_pem,
        passphrase,
    })
}

/// Returns the decrypted password for a host (used to populate the host edit form).
#[tauri::command]
pub fn host_get_password(state: State<AppState>, host_id: String) -> Result<String, String> {
    if !state.vault.is_unlocked() {
        return Err("Vault must be unlocked to view password".to_string());
    }
    let host = state
        .db
        .get_host(&host_id)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "Host not found".to_string())?;

    if let Some(cred_id) = &host.credential_id {
        let cred = state
            .db
            .get_credential(cred_id)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "Credential record not found".to_string())?;

        let bytes = state.vault.decrypt(&cred.ciphertext, &cred.nonce)?;
        String::from_utf8(bytes).map_err(|e| format!("Invalid utf-8 password: {e}"))
    } else {
        Ok(String::new())
    }
}

/// Returns the decrypted secret for a Keychain item (used to view saved password identity).
#[tauri::command]
pub fn credential_get_secret(state: State<AppState>, id: String) -> Result<String, String> {
    if !state.vault.is_unlocked() {
        return Err("Vault must be unlocked to view credentials".to_string());
    }
    let cred = state
        .db
        .get_credential(&id)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "Credential record not found".to_string())?;

    let bytes = state.vault.decrypt(&cred.ciphertext, &cred.nonce)?;
    String::from_utf8(bytes).map_err(|e| format!("Invalid utf-8 secret: {e}"))
}

/// Answers (or cancels, with `responses = None`) a keyboard-interactive
/// password/OTP prompt raised by an in-flight SSH, SFTP or tunnel connection.
#[tauri::command]
pub fn ssh_auth_prompt_respond(request_id: String, responses: Option<Vec<String>>) -> Result<(), String> {
    crate::ssh::answer_auth_prompt(&request_id, responses)
}

// ================= SFTP COMMANDS =================

#[tauri::command]
pub async fn sftp_connect(
    app: AppHandle,
    state: State<'_, AppState>,
    host_id: String,
    session_id: String,
) -> Result<String, String> {
    let host = state
        .db
        .get_host(&host_id)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "Host not found".to_string())?;

    let auth = resolve_host_auth(&state, &host)?;

    state
        .sftp
        .connect(
            app,
            state.db.clone(),
            session_id,
            host_id,
            host.address,
            host.port,
            host.username,
            auth,
        )
        .await
}

#[tauri::command]
pub async fn sftp_list(
    state: State<'_, AppState>,
    session_id: String,
    path: String,
) -> Result<Vec<FileEntry>, String> {
    state.sftp.list(&session_id, &path).await
}

#[tauri::command]
pub async fn sftp_mkdir(
    state: State<'_, AppState>,
    session_id: String,
    path: String,
) -> Result<(), String> {
    state.sftp.mkdir(&session_id, &path).await
}

#[tauri::command]
pub async fn sftp_delete(
    state: State<'_, AppState>,
    session_id: String,
    path: String,
    is_dir: bool,
) -> Result<(), String> {
    state.sftp.delete(&session_id, &path, is_dir).await
}

#[tauri::command]
pub async fn sftp_rename(
    state: State<'_, AppState>,
    session_id: String,
    old_path: String,
    new_path: String,
) -> Result<(), String> {
    state.sftp.rename(&session_id, &old_path, &new_path).await
}

/// Byte-level progress for a single file transfer, emitted as
/// `sftp-transfer-progress` so the frontend can render a percentage bar.
#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct TransferProgressEvent {
    session_id: String,
    path: String,
    bytes_done: u64,
    bytes_total: u64,
}

#[tauri::command]
pub async fn sftp_upload(
    state: State<'_, AppState>,
    app: AppHandle,
    session_id: String,
    local_path: String,
    remote_path: String,
) -> Result<(), String> {
    state
        .sftp
        .upload_file(&session_id, &local_path, &remote_path, &|done, total| {
            let _ = app.emit(
                "sftp-transfer-progress",
                TransferProgressEvent {
                    session_id: session_id.clone(),
                    path: local_path.clone(),
                    bytes_done: done,
                    bytes_total: total,
                },
            );
        })
        .await
}

#[tauri::command]
pub async fn sftp_download(
    state: State<'_, AppState>,
    app: AppHandle,
    session_id: String,
    remote_path: String,
    local_path: String,
) -> Result<(), String> {
    state
        .sftp
        .download_file(&session_id, &remote_path, &local_path, &|done, total| {
            let _ = app.emit(
                "sftp-transfer-progress",
                TransferProgressEvent {
                    session_id: session_id.clone(),
                    path: remote_path.clone(),
                    bytes_done: done,
                    bytes_total: total,
                },
            );
        })
        .await
}

#[tauri::command]
pub async fn sftp_transfer_remote(
    state: State<'_, AppState>,
    app: AppHandle,
    src_session_id: String,
    src_path: String,
    dst_session_id: String,
    dst_path: String,
) -> Result<(), String> {
    state
        .sftp
        .transfer_remote_to_remote(
            &src_session_id,
            &src_path,
            &dst_session_id,
            &dst_path,
            &|done, total| {
                let _ = app.emit(
                    "sftp-transfer-progress",
                    TransferProgressEvent {
                        session_id: src_session_id.clone(),
                        path: src_path.clone(),
                        bytes_done: done,
                        bytes_total: total,
                    },
                );
            },
        )
        .await
}

#[tauri::command]
pub async fn sftp_disconnect(
    state: State<'_, AppState>,
    session_id: String,
) -> Result<(), String> {
    state.sftp.disconnect(&session_id).await
}

#[tauri::command]
pub async fn sftp_read_file(
    state: State<'_, AppState>,
    session_id: String,
    path: String,
) -> Result<String, String> {
    state.sftp.read_text_file(&session_id, &path).await
}

#[tauri::command]
pub async fn sftp_write_file(
    state: State<'_, AppState>,
    session_id: String,
    path: String,
    content: String,
) -> Result<(), String> {
    state.sftp.write_text_file(&session_id, &path, &content).await
}

/// Stats a batch of remote paths (missing entries -> null) so the frontend can
/// detect name collisions before starting a transfer.
#[tauri::command]
pub async fn sftp_stat_many(
    state: State<'_, AppState>,
    session_id: String,
    paths: Vec<String>,
) -> Result<Vec<Option<FileEntry>>, String> {
    state.sftp.stat_many(&session_id, &paths).await
}

/// Stats a batch of local paths (missing entries -> null), the download-side
/// counterpart of `sftp_stat_many`.
#[tauri::command]
pub async fn local_stat_many(paths: Vec<String>) -> Result<Vec<Option<FileEntry>>, String> {
    run_blocking(move || sftp::stat_local_paths(&paths)).await
}

// Local filesystem helpers.
// These can block on slow disks (network mounts, huge directories), so they
// run on the blocking pool instead of the main thread to keep the UI alive.
async fn run_blocking<T, F>(f: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, String> + Send + 'static,
{
    match tauri::async_runtime::spawn_blocking(f).await {
        Ok(result) => result,
        Err(e) => Err(format!("Background task failed: {e}")),
    }
}

#[tauri::command]
pub fn local_home_dir() -> String {
    sftp::get_user_home()
}

#[tauri::command]
pub fn local_drives() -> Vec<String> {
    sftp::list_local_drives()
}

/// Installed monospaced font families. Reads every font file's header, so it
/// runs on the blocking pool.
#[tauri::command]
pub async fn list_monospace_fonts() -> Result<Vec<String>, String> {
    run_blocking(|| Ok(crate::fonts::monospace_families())).await
}

#[tauri::command]
pub async fn local_list(path: Option<String>) -> Result<Vec<FileEntry>, String> {
    let p = match path {
        Some(s) if !s.trim().is_empty() => Path::new(&s).to_path_buf(),
        _ => Path::new(&sftp::get_user_home()).to_path_buf(),
    };
    run_blocking(move || sftp::list_local_directory(&p)).await
}

#[tauri::command]
pub async fn local_read_file(path: String) -> Result<String, String> {
    run_blocking(move || sftp::read_local_text_file(Path::new(&path))).await
}

#[tauri::command]
pub async fn local_write_file(path: String, content: String) -> Result<(), String> {
    run_blocking(move || sftp::write_local_text_file(Path::new(&path), &content)).await
}

#[tauri::command]
pub async fn local_mkdir(path: String) -> Result<(), String> {
    run_blocking(move || {
        std::fs::create_dir_all(&path).map_err(|e| format!("Failed to create local directory: {e}"))
    })
    .await
}

#[tauri::command]
pub async fn local_delete(path: String, is_dir: bool) -> Result<(), String> {
    run_blocking(move || {
        if is_dir {
            std::fs::remove_dir_all(&path).map_err(|e| format!("Failed to delete local folder: {e}"))
        } else {
            std::fs::remove_file(&path).map_err(|e| format!("Failed to delete local file: {e}"))
        }
    })
    .await
}

// ================= TUNNEL COMMANDS =================

#[tauri::command]
pub fn tunnel_rule_list(state: State<AppState>) -> Result<Vec<PortForwardRule>, String> {
    state.db.list_port_forwards().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn tunnel_rule_save(
    state: State<AppState>,
    input: PortForwardInput,
    rule_id: Option<String>,
) -> Result<PortForwardRule, String> {
    let now = Utc::now().to_rfc3339();
    let id = rule_id.unwrap_or_else(|| Uuid::new_v4().to_string());

    let existing = state.db.get_port_forward(&id).map_err(|e| e.to_string())?;
    let created_at = existing.map(|r| r.created_at).unwrap_or(now);

    let rule = PortForwardRule {
        id,
        host_id: input.host_id,
        label: input.label,
        forward_type: input.forward_type,
        local_address: input.local_address,
        local_port: input.local_port,
        remote_address: input.remote_address,
        remote_port: input.remote_port,
        created_at,
    };

    state.db.save_port_forward(&rule).map_err(|e| e.to_string())?;
    Ok(rule)
}

#[tauri::command]
pub fn tunnel_rule_delete(state: State<AppState>, id: String) -> Result<(), String> {
    state.db.delete_port_forward(&id).map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn tunnel_start(
    app: AppHandle,
    state: State<'_, AppState>,
    rule_id: String,
) -> Result<(), String> {
    let rule = state
        .db
        .get_port_forward(&rule_id)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "Port forwarding rule not found".to_string())?;

    let host = state
        .db
        .get_host(&rule.host_id)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "Target host not found".to_string())?;

    let auth = resolve_host_auth(&state, &host)?;

    match ForwardType::from_str(&rule.forward_type) {
        ForwardType::Dynamic => {
            state
                .tunnel
                .start_dynamic_forward(
                    app,
                    state.db.clone(),
                    rule_id,
                    host.address,
                    host.port,
                    host.username,
                    auth,
                    rule.local_address,
                    rule.local_port,
                )
                .await
        }
        ForwardType::Local => {
            state
                .tunnel
                .start_local_forward(
                    app,
                    state.db.clone(),
                    rule_id,
                    host.address,
                    host.port,
                    host.username,
                    auth,
                    rule.local_address,
                    rule.local_port,
                    rule.remote_address,
                    rule.remote_port,
                )
                .await
        }
        // For -R rules, remote_* is the listener bound on the SSH server and
        // local_* is the destination dialed from this machine.
        ForwardType::Remote => {
            state
                .tunnel
                .start_remote_forward(
                    app,
                    state.db.clone(),
                    rule_id,
                    host.address,
                    host.port,
                    host.username,
                    auth,
                    rule.remote_address,
                    rule.remote_port,
                    rule.local_address,
                    rule.local_port,
                )
                .await
        }
    }
}

#[tauri::command]
pub async fn tunnel_stop(
    state: State<'_, AppState>,
    rule_id: String,
) -> Result<(), String> {
    state.tunnel.stop(&rule_id).await
}

#[tauri::command]
pub async fn tunnel_active_list(
    state: State<'_, AppState>,
) -> Result<Vec<String>, String> {
    Ok(state.tunnel.list_active().await)
}

// ================= SNIPPET COMMANDS =================

#[tauri::command]
pub fn snippet_list(state: State<AppState>) -> Result<Vec<Snippet>, String> {
    state.db.list_snippets().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn snippet_save(
    state: State<AppState>,
    input: SnippetInput,
    snippet_id: Option<String>,
) -> Result<Snippet, String> {
    let now = Utc::now().to_rfc3339();
    let id = snippet_id.unwrap_or_else(|| Uuid::new_v4().to_string());

    let existing = state.db.list_snippets()
        .map_err(|e| e.to_string())?
        .into_iter()
        .find(|s| s.id == id);
    let created_at = existing.map(|s| s.created_at).unwrap_or(now.clone());
    let folder_id = input.folder_id.filter(|f| !f.is_empty());
    if let Some(fid) = &folder_id {
        if state.db.get_snippet_folder(fid).map_err(|e| e.to_string())?.is_none() {
            return Err("Snippet group not found".into());
        }
    }

    let snippet = Snippet {
        id,
        folder_id,
        title: input.title,
        command: input.command,
        tags: input.tags,
        created_at,
        updated_at: now,
    };

    state.db.save_snippet(&snippet).map_err(|e| e.to_string())?;
    Ok(snippet)
}

#[tauri::command]
pub fn snippet_delete(state: State<AppState>, id: String) -> Result<(), String> {
    state.db.delete_snippet(&id).map_err(|e| e.to_string())
}

// ================= WORKSPACE PRESET COMMANDS =================


#[tauri::command]
pub fn workspace_preset_list(state: State<AppState>) -> Result<Vec<WorkspacePreset>, String> {
    state.db.list_workspace_presets().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn workspace_preset_save(
    state: State<AppState>,
    input: WorkspacePresetInput,
    preset_id: Option<String>,
) -> Result<WorkspacePreset, String> {
    if !WorkspacePreset::is_known_layout(&input.layout) {
        return Err(format!("Unknown workspace layout: {}", input.layout));
    }

    let now = Utc::now().to_rfc3339();
    let id = preset_id.unwrap_or_else(|| format!("preset-{}", Uuid::new_v4()));

    let existing = state.db.get_workspace_preset(&id).map_err(|e| e.to_string())?;
    let created_at = existing.map(|p| p.created_at).unwrap_or(now.clone());

    let preset = WorkspacePreset {
        id,
        name: input.name,
        description: input.description,
        layout: input.layout,
        nodes: input.nodes,
        broadcast_on_launch: input.broadcast_on_launch.unwrap_or(false),
        created_at,
        updated_at: now,
    };

    state.db.save_workspace_preset(&preset).map_err(|e| e.to_string())?;
    Ok(preset)
}

#[tauri::command]
pub fn workspace_preset_delete(state: State<AppState>, id: String) -> Result<(), String> {
    state.db.delete_workspace_preset(&id).map_err(|e| e.to_string())
}

// ================= PING / LATENCY COMMANDS =================

#[derive(Serialize, Clone)]
pub struct PingResult {
    pub host_id: String,
    pub latency_ms: Option<u32>,
    pub online: bool,
}

async fn tcp_ping_one(address: String, port: u16) -> Option<u32> {
    let start = std::time::Instant::now();
    let addr = format!("{address}:{port}");
    let connect_fut = tokio::net::TcpStream::connect(&addr);

    match tokio::time::timeout(std::time::Duration::from_millis(2500), connect_fut).await {
        Ok(Ok(_stream)) => Some(start.elapsed().as_millis() as u32),
        _ => None,
    }
}

#[tauri::command]
pub async fn ping_host(address: String, port: u16) -> Result<Option<u32>, String> {
    Ok(tcp_ping_one(address, port).await)
}

#[tauri::command]
pub async fn ping_hosts(
    state: State<'_, AppState>,
) -> Result<Vec<PingResult>, String> {
    let hosts = state.db.list_hosts().map_err(|e| e.to_string())?;

    // Throttled concurrency pool: at most 8 simultaneous TCP connects
    // to prevent router congestion, socket exhaustion, or triggering firewall rate limits.
    let semaphore = Arc::new(tokio::sync::Semaphore::new(8));
    let mut handles = Vec::new();

    for host in hosts {
        let host_id = host.id.clone();
        let address = host.address.clone();
        let port = host.port;
        let sem = semaphore.clone();

        handles.push(tokio::spawn(async move {
            let _permit = sem.acquire().await;
            let latency_ms = tcp_ping_one(address, port).await;
            PingResult {
                host_id,
                online: latency_ms.is_some(),
                latency_ms,
            }
        }));
    }

    let mut results = Vec::new();
    for handle in handles {
        if let Ok(result) = handle.await {
            results.push(result);
        }
    }

    Ok(results)
}

// ================= KNOWN HOSTS / KEY FINGERPRINT COMMANDS =================

#[tauri::command]
pub fn known_host_list(state: State<AppState>) -> Result<Vec<KnownHost>, String> {
    state.db.list_known_hosts().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn known_host_delete(
    state: State<AppState>,
    address: String,
    port: u16,
) -> Result<(), String> {
    state.db.delete_known_host(&address, port).map_err(|e| e.to_string())
}

/// Trusts a server's new host key after the user confirmed the "host key
/// changed" dialog. Only replaces the entry while it still holds
/// `old_fingerprint`, the key the dialog showed, so a stale dialog can never
/// overwrite a newer decision. The next connection is verified against
/// `new_fingerprint` as usual.
#[tauri::command]
pub fn known_host_trust_new_key(
    state: State<AppState>,
    address: String,
    port: u16,
    old_fingerprint: String,
    new_key_type: String,
    new_fingerprint: String,
) -> Result<(), String> {
    let now = chrono::Utc::now().to_rfc3339();
    let replaced = state
        .db
        .replace_known_host_key(&address, port, &old_fingerprint, &new_key_type, &new_fingerprint, &now)
        .map_err(|e| e.to_string())?;
    if replaced {
        Ok(())
    } else {
        Err("The trusted key for this host changed in the meantime. Connect again to review it.".to_string())
    }
}

// ================= HOST IMPORT =================

fn plan_host_import(
    state: &AppState,
    text: &str,
    options: &crate::hostimport::ImportOptions,
) -> Result<(crate::hostimport::ImportPreview, crate::hostimport::ImportPlan), String> {
    let hosts = state.db.list_hosts().map_err(|e| e.to_string())?;
    let folders = state.db.list_folders().map_err(|e| e.to_string())?;
    let keychain = state.db.list_keychain_items().map_err(|e| e.to_string())?;
    let existing = crate::hostimport::Existing { hosts: &hosts, folders: &folders, keychain: &keychain };
    crate::hostimport::plan_import(text, options, &existing, &Utc::now().to_rfc3339())
}

/// Parses a CSV or plain host list and shows what importing it would do,
/// row by row. Writes nothing.
#[tauri::command]
pub fn host_import_preview(
    state: State<AppState>,
    text: String,
    options: crate::hostimport::ImportOptions,
) -> Result<crate::hostimport::ImportPreview, String> {
    plan_host_import(&state, &text, &options).map(|(preview, _)| preview)
}

/// Reads the user's OpenSSH client config (`~/.ssh/config`) for the import
/// dialog. Returns `None` when there is no such file.
#[tauri::command]
pub async fn host_import_read_ssh_config() -> Result<Option<String>, String> {
    let Some(home) = dirs::home_dir() else {
        return Err("Could not find the home directory".to_string());
    };
    let path = home.join(".ssh").join("config");
    if !path.is_file() {
        return Ok(None);
    }
    run_blocking(move || sftp::read_local_text_file(&path)).await.map(Some)
}

/// Imports the hosts of a CSV or plain host list. The text is planned again
/// here rather than taken from the preview, and all groups and hosts are
/// written in one transaction. No secrets are imported, so the vault does
/// not need to be unlocked.
#[tauri::command]
pub fn host_import_commit(
    state: State<AppState>,
    text: String,
    options: crate::hostimport::ImportOptions,
) -> Result<crate::hostimport::ImportResult, String> {
    let (preview, plan) = plan_host_import(&state, &text, &options)?;
    state
        .db
        .import_hosts(&plan.folders, &plan.hosts)
        .map_err(|e| format!("Import failed, nothing was saved: {e}"))?;
    Ok(preview.result())
}

// ================= BACKUP & RESTORE COMMANDS =================

/// Export a backup bundle. When `passphrase` is provided the entire bundle
/// (hosts, snippets, tunnels, folders, encrypted credentials) is wrapped in
/// an outer AES-256-GCM envelope so even the server addresses are at rest —
/// the returned string is then an `EncryptedBackupEnvelope` JSON rather than
/// a plain `BackupBundle`.
#[tauri::command]
pub fn backup_export(state: State<AppState>, passphrase: Option<String>) -> Result<String, String> {
    let encrypted_outer = matches!(
        passphrase.as_deref().map(str::trim),
        Some(pw) if !pw.is_empty()
    );
    // With vault encryption off, stored credentials are plaintext; require an
    // outer passphrase so a backup file never silently contains plaintext keys.
    if !encrypted_outer && !state.db.vault_encryption_enabled().map_err(|e| e.to_string())? {
        return Err(
            "Vault encryption is disabled. Enter a backup passphrase to encrypt this backup file."
                .to_string(),
        );
    }
    let bundle = state.db.export_backup_bundle("0.1.0").map_err(|e| e.to_string())?;

    match passphrase {
        Some(ref pw) if !pw.trim().is_empty() => encrypt_backup_bundle(&bundle, pw.trim()),
        _ => serde_json::to_string_pretty(&bundle)
            .map_err(|e| format!("Failed to serialize backup bundle: {e}")),
    }
}

/// Wrap serialized plaintext in the passphrase-encrypted v2 outer envelope.
/// Both backup files and sync snapshots use this same envelope; the payload
/// inside is opaque to the relay.
fn encrypt_payload_envelope(
    plaintext: &[u8],
    passphrase: &str,
    app_version: &str,
    exported_at: &str,
) -> Result<String, String> {
    let (ciphertext, salt, nonce) =
        VaultManager::encrypt_with_passphrase(plaintext, passphrase.trim())
            .map_err(|e| format!("Encryption failed: {e}"))?;

    let envelope = EncryptedBackupEnvelope {
        format_version: 2,
        encrypted: true,
        app_version: app_version.to_string(),
        exported_at: exported_at.to_string(),
        kdf: "argon2id".to_string(),
        salt,
        nonce,
        ciphertext,
    };

    serde_json::to_string_pretty(&envelope)
        .map_err(|e| format!("Failed to serialize encrypted envelope: {e}"))
}

/// Wrap a backup bundle in the passphrase-encrypted v2 outer envelope.
fn encrypt_backup_bundle(bundle: &BackupBundle, passphrase: &str) -> Result<String, String> {
    let bundle_json = serde_json::to_string_pretty(bundle)
        .map_err(|e| format!("Failed to serialize backup bundle: {e}"))?;
    encrypt_payload_envelope(
        bundle_json.as_bytes(),
        passphrase,
        &bundle.app_version,
        &bundle.exported_at,
    )
    .map_err(|e| e.replace("Encryption failed", "Backup encryption failed"))
}

/// Encrypt a plaintext sync snapshot with the end-to-end encryption password only. The local
/// vault mode/key plays no part in this step.
fn encrypt_sync_snapshot(snapshot: &SyncSnapshot, passphrase: &str) -> Result<String, String> {
    let json = serde_json::to_vec(snapshot)
        .map_err(|e| format!("Failed to serialize sync snapshot: {e}"))?;
    encrypt_payload_envelope(
        &json,
        passphrase,
        &snapshot.app_version,
        &snapshot.exported_at,
    )
    .map_err(|e| e.replace("Encryption failed", "Sync encryption failed"))
}

/// Build the plaintext sync snapshot that `sync_push` will encrypt. Credentials
/// are decrypted into memory here; the local vault is only used to read them
/// and is never serialized or modified. The result must only exist in memory
/// and inside the sync-passphrase-encrypted envelope.
fn export_sync_snapshot(state: &AppState) -> Result<SyncSnapshot, String> {
    let bundle = state
        .db
        .export_backup_bundle(env!("CARGO_PKG_VERSION"))
        .map_err(|e| e.to_string())?;
    if state.vault.encryption_enabled()
        && !state.vault.is_unlocked()
        && !bundle.credentials.is_empty()
    {
        return Err("Vault is locked. Unlock the vault to sync credentials.".to_string());
    }
    let mut credentials = Vec::with_capacity(bundle.credentials.len());
    for cred in &bundle.credentials {
        let secret = match state.vault.decrypt(&cred.ciphertext, &cred.nonce) {
            Ok(secret) => secret,
            Err(e) => {
                // An orphaned/corrupted credential must not block syncing the
                // rest of the database.
                eprintln!(
                    "[Sync] Warning: skipping undecryptable credential during export (id: {}): {}",
                    cred.id, e
                );
                continue;
            }
        };
        let passphrase = match (&cred.passphrase_ciphertext, &cred.passphrase_nonce) {
            (Some(ct), Some(nonce)) => match state.vault.decrypt(ct, nonce) {
                Ok(passphrase) => Some(passphrase),
                Err(e) => {
                    eprintln!(
                        "[Sync] Warning: skipping credential with unreadable passphrase during export (id: {}): {}",
                        cred.id, e
                    );
                    continue;
                }
            },
            _ => None,
        };
        credentials.push(SyncCredential {
            id: cred.id.clone(),
            kind: cred.kind.clone(),
            secret,
            passphrase,
            name: cred.name.clone(),
            key_type: cred.key_type.clone(),
            public_key: cred.public_key.clone(),
            fingerprint: cred.fingerprint.clone(),
            username: cred.username.clone(),
            created_at: cred.created_at.clone(),
            updated_at: cred.updated_at.clone(),
        });
    }
    Ok(SyncSnapshot {
        sync_format_version: SYNC_SNAPSHOT_FORMAT_VERSION,
        app_version: bundle.app_version,
        exported_at: bundle.exported_at,
        folders: bundle.folders,
        snippet_folders: bundle.snippet_folders,
        credentials,
        hosts: bundle.hosts,
        port_forwards: bundle.port_forwards,
        snippets: bundle.snippets,
        known_hosts: bundle.known_hosts,
        tombstones: bundle.tombstones,
        workspace_presets: bundle.workspace_presets,
        ai_providers: bundle.ai_providers,
    })
}

#[tauri::command]
pub fn backup_import(
    state: State<AppState>,
    backup_json: String,
    replace_all: bool,
    passphrase: Option<String>,
) -> Result<ImportSummary, String> {
    let bundle = decode_backup_bundle(&backup_json, passphrase.as_deref())?;
    apply_backup_bundle(&state, &bundle, replace_all)
}

/// Parse a backup file (plain v1 bundle or passphrase-encrypted v2 envelope).
fn decode_backup_bundle(backup_json: &str, passphrase: Option<&str>) -> Result<BackupBundle, String> {
    // First, probe whether this is an encrypted envelope or a plain bundle.
    let probe: serde_json::Value = serde_json::from_str(backup_json)
        .map_err(|e| format!("Invalid backup file: {e}"))?;

    let bundle: BackupBundle = if probe.get("encrypted").and_then(|v| v.as_bool()).unwrap_or(false) {
        // Format version 2: decrypt the outer envelope first.
        let envelope: EncryptedBackupEnvelope = serde_json::from_value(probe)
            .map_err(|e| format!("Invalid encrypted backup format: {e}"))?;

        if envelope.format_version != 2 {
            return Err(format!("Unsupported encrypted backup version: {}", envelope.format_version));
        }

        let pw = passphrase.unwrap_or("").trim().to_string();
        if pw.is_empty() {
            return Err("This backup is encrypted. Please enter the backup passphrase to restore it.".to_string());
        }

        let plaintext = VaultManager::decrypt_with_passphrase(
            &envelope.ciphertext,
            &pw,
            &envelope.salt,
            &envelope.nonce,
        ).map_err(|e| e.to_string())?;

        serde_json::from_slice::<BackupBundle>(&plaintext)
            .map_err(|e| format!("Decrypted backup is malformed: {e}"))?
    } else {
        // Format version 1: plain JSON bundle.
        let b: BackupBundle = serde_json::from_value(probe)
            .map_err(|e| format!("Invalid backup file format: {e}"))?;
        if b.format_version != 1 {
            return Err(format!("Unsupported backup format version: {}", b.format_version));
        }
        b
    };
    Ok(bundle)
}

/// Import an already-decoded bundle: safety snapshot (Replace All), atomic
/// import, then lock the vault if its metadata was replaced.
fn apply_backup_bundle(state: &AppState, bundle: &BackupBundle, replace_all: bool) -> Result<ImportSummary, String> {
    apply_backup_bundle_inner(state, bundle, replace_all, false)
}

fn apply_backup_bundle_inner(
    state: &AppState,
    bundle: &BackupBundle,
    replace_all: bool,
    credentials_are_local: bool,
) -> Result<ImportSummary, String> {
    // Replace All wipes the current data, so persist a safety snapshot to disk
    // *before* touching anything. If it can't be written, refuse to import
    // rather than proceed without a way back.
    let safety_snapshot_path = if replace_all {
        Some(write_pre_restore_snapshot(&state.db)?)
    } else {
        None
    };

    // Atomic: on error the database is rolled back to its pre-import state.
    let mut summary = if credentials_are_local {
        state
            .db
            .import_backup_bundle_with_local_credentials(bundle, replace_all)
    } else {
        state.db.import_backup_bundle(bundle, replace_all)
    }
    .map_err(|e| format!("Import failed, no changes were made: {e}"))?;
    summary.safety_snapshot_path = safety_snapshot_path;

    // If vault metadata was replaced/adopted, sync the in-memory vault mode and
    // invalidate any stale key so the user re-authenticates with the restored
    // master password (or stays unlocked in no-encryption mode).
    if summary.vault_meta_restored {
        let enabled = state.db.vault_encryption_enabled().map_err(|e| e.to_string())?;
        if enabled {
            state.vault.set_encryption_enabled(true);
            if replace_all {
                state.vault.lock();
            }
        } else {
            state.vault.lock();
            state.vault.set_encryption_enabled(false);
        }
    }

    Ok(summary)
}

/// How many `pre-restore-*.json` snapshots to keep; older ones are pruned.
const PRE_RESTORE_SNAPSHOTS_KEPT: usize = 5;

/// Export the current database to a timestamped, verified file under the app
/// config dir and return its path. Timestamped names mean a retried or second
/// Replace All never overwrites the snapshot of the original data.
fn write_pre_restore_snapshot(db: &Database) -> Result<String, String> {
    let snapshot = db
        .export_backup_bundle(env!("CARGO_PKG_VERSION"))
        .map_err(|e| format!("Could not snapshot current data before import: {e}"))?;
    let json = serde_json::to_string_pretty(&snapshot)
        .map_err(|e| format!("Could not serialize safety snapshot: {e}"))?;

    let dir = dirs::config_dir()
        .unwrap_or_else(|| std::path::PathBuf::from("."))
        .join("termimus")
        .join("restore-snapshots");
    std::fs::create_dir_all(&dir)
        .map_err(|e| format!("Could not create snapshot directory {}: {e}", dir.display()))?;

    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S%.3f");
    let path = dir.join(format!("pre-restore-{stamp}.json"));
    std::fs::write(&path, &json)
        .map_err(|e| format!("Could not write safety snapshot to {}: {e}", path.display()))?;

    // Verify the snapshot reads back as a valid bundle before we rely on it.
    std::fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str::<BackupBundle>(&s).ok())
        .ok_or_else(|| format!("Safety snapshot at {} failed verification", path.display()))?;

    // Prune old snapshots (names sort chronologically).
    if let Ok(entries) = std::fs::read_dir(&dir) {
        let mut snaps: Vec<_> = entries
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with("pre-restore-") && n.ends_with(".json"))
            })
            .collect();
        snaps.sort();
        let excess = snaps.len().saturating_sub(PRE_RESTORE_SNAPSHOTS_KEPT);
        for old in &snaps[..excess] {
            let _ = std::fs::remove_file(old);
        }
    }

    Ok(path.to_string_lossy().to_string())
}

// ── Self-Hosted Sync Relay (native HTTP client, bypasses WebView CORS/mixed-content) ─────
//
// All sync network I/O runs through `reqwest` in the Rust backend instead of the
// webview's `fetch()`. WebKitGTK (Linux) blocks POST requests with a body from a
// secure `tauri://` origin to a plaintext `http://` server as "active mixed
// content" (surfacing as `TypeError: Load failed` in the frontend), even though
// GET requests are tolerated. Routing through Rust sidesteps browser-engine CORS
// and mixed-content rules entirely — the request is a plain OS-level socket.

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncTestResult {
    pub ok: bool,
    pub server_version: Option<String>,
    pub revision: Option<i64>,
    pub error: Option<String>,
}

#[derive(Debug, Deserialize)]
struct HealthResponse {
    version: Option<String>,
}

#[derive(Debug, Deserialize)]
struct SyncStatusResponse {
    latest_version: Option<i64>,
}

#[derive(Debug, Deserialize)]
struct ErrorResponse {
    error: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ConnectedDevice {
    pub id: String,
    pub name: String,
    pub last_sync_at: String,
    pub created_at: String,
}

#[derive(Debug, Deserialize)]
struct DevicesResponse {
    #[serde(default)]
    devices: Vec<ConnectedDevice>,
}

#[derive(Debug, Serialize)]
struct PushBundleRequest<'a> {
    device_id: &'a str,
    device_name: &'a str,
    encrypted_blob: String,
}

#[derive(Debug, Deserialize)]
struct PushBundleResponse {
    version: u64,
}

#[derive(Debug, Deserialize)]
struct GetBundleResponse {
    encrypted_blob: Option<String>,
}

fn sync_http_client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(30))
        .build()
        .map_err(|e| format!("Failed to initialize HTTP client: {e}"))
}

fn apply_auth_header(
    builder: reqwest::RequestBuilder,
    auth_token: &Option<String>,
) -> reqwest::RequestBuilder {
    match auth_token {
        Some(t) if !t.trim().is_empty() => builder.bearer_auth(t.trim()),
        _ => builder,
    }
}

/// Mirrors the frontend's `testConnection()`: GET /health then GET /api/v1/sync/status.
#[tauri::command]
pub async fn sync_test_connection(
    server_url: String,
    auth_token: Option<String>,
) -> Result<SyncTestResult, String> {
    let base = server_url.trim_end_matches('/');
    let client = sync_http_client()?;

    let health_res = match client.get(format!("{base}/health")).send().await {
        Ok(r) => r,
        Err(e) => {
            return Ok(SyncTestResult {
                ok: false,
                server_version: None,
                revision: None,
                error: Some(format!("Failed to reach server: {e}")),
            })
        }
    };

    if !health_res.status().is_success() {
        return Ok(SyncTestResult {
            ok: false,
            server_version: None,
            revision: None,
            error: Some(format!("Server returned HTTP {}", health_res.status())),
        });
    }

    let health: HealthResponse = health_res.json().await.unwrap_or(HealthResponse { version: None });

    let status_req = apply_auth_header(client.get(format!("{base}/api/v1/sync/status")), &auth_token);
    let status_res = match status_req.send().await {
        Ok(r) => r,
        Err(e) => {
            return Ok(SyncTestResult {
                ok: false,
                server_version: health.version,
                revision: None,
                error: Some(format!("Failed to reach sync endpoint: {e}")),
            })
        }
    };

    let status_code = status_res.status();
    if !status_code.is_success() {
        let error = if status_code.as_u16() == 401 {
            "Authentication failed: invalid or missing Auth Token (configured via TERMIMUS_AUTH_TOKEN on server)".to_string()
        } else {
            format!("Sync endpoint returned HTTP {status_code}")
        };
        return Ok(SyncTestResult {
            ok: false,
            server_version: health.version,
            revision: None,
            error: Some(error),
        });
    }

    let status: SyncStatusResponse = status_res
        .json()
        .await
        .unwrap_or(SyncStatusResponse { latest_version: None });

    Ok(SyncTestResult {
        ok: true,
        server_version: health.version,
        revision: status.latest_version,
        error: None,
    })
}

/// Exports the local database as a plaintext snapshot encrypted with the sync
/// passphrase only, then POSTs the ciphertext to the relay. Local vault mode and
/// key are not carried in the payload and are never changed by sync.
#[tauri::command]
pub async fn sync_push(
    state: State<'_, AppState>,
    server_url: String,
    auth_token: Option<String>,
    sync_password: String,
    device_id: String,
    device_name: String,
) -> Result<u64, String> {
    let password = sync_password.trim();
    if password.is_empty() {
        return Err("End-to-End Encryption Password is required to encrypt the snapshot before uploading to the relay.".to_string());
    }

    let encrypted_blob = {
        let snapshot = export_sync_snapshot(&state)?;
        encrypt_sync_snapshot(&snapshot, password)?
    };

    let base = server_url.trim_end_matches('/');
    let client = sync_http_client()?;

    let req = apply_auth_header(
        client.post(format!("{base}/api/v1/sync/bundle")).json(&PushBundleRequest {
            device_id: &device_id,
            device_name: &device_name,
            encrypted_blob,
        }),
        &auth_token,
    );

    let res = req
        .send()
        .await
        .map_err(|e| format!("Failed to reach sync server: {e}"))?;

    let status = res.status();
    if !status.is_success() {
        if status.as_u16() == 401 {
            return Err("Authentication failed: invalid or missing Auth Token (configured via TERMIMUS_AUTH_TOKEN on server)".to_string());
        }
        let err_body: ErrorResponse = res.json().await.unwrap_or(ErrorResponse { error: None });
        return Err(err_body.error.unwrap_or_else(|| format!("Server returned HTTP {status}")));
    }

    let body: PushBundleResponse = res
        .json()
        .await
        .map_err(|e| format!("Invalid response from server: {e}"))?;

    Ok(body.version)
}

/// Fetches the latest encrypted bundle from the relay, decrypts it, and merges
/// it into the local database (preserving locally-recorded TOFU known hosts).
#[tauri::command]
pub async fn sync_pull(
    state: State<'_, AppState>,
    server_url: String,
    auth_token: Option<String>,
    sync_password: String,
    replace_all: Option<bool>,
) -> Result<ImportSummary, String> {
    let base = server_url.trim_end_matches('/');
    let client = sync_http_client()?;

    let req = apply_auth_header(client.get(format!("{base}/api/v1/sync/bundle")), &auth_token);
    let res = req
        .send()
        .await
        .map_err(|e| format!("Failed to reach sync server: {e}"))?;

    let status = res.status();
    if !status.is_success() {
        if status.as_u16() == 401 {
            return Err("Authentication failed: invalid or missing Auth Token (configured via TERMIMUS_AUTH_TOKEN on server)".to_string());
        }
        let err_body: ErrorResponse = res.json().await.unwrap_or(ErrorResponse { error: None });
        return Err(err_body.error.unwrap_or_else(|| format!("Server returned HTTP {status}")));
    }

    let body: GetBundleResponse = res
        .json()
        .await
        .map_err(|e| format!("Invalid response from server: {e}"))?;

    let encrypted_blob = body
        .encrypted_blob
        .ok_or_else(|| "No sync data found on server".to_string())?;

    let password = sync_password.trim();
    if password.is_empty() {
        return Err("End-to-End Encryption Password is required to decrypt the sync snapshot.".to_string());
    }

    let replace_all = replace_all.unwrap_or(false);
    let payload = decode_sync_payload(&encrypted_blob, password)?;
    match payload {
        DecodedSyncPayload::Snapshot(snapshot) => import_sync_snapshot(&state, &snapshot, replace_all),
        DecodedSyncPayload::LegacyBundle(bundle) => {
            import_legacy_sync_bundle(&state, &bundle, replace_all)
        }
    }
}

/// The plaintext payload inside a sync envelope. New clients write a
/// `SyncSnapshot`; legacy bundles (from older clients) are still readable when
/// their credentials match this device's vault, without ever changing the
/// local vault mode.
enum DecodedSyncPayload {
    Snapshot(SyncSnapshot),
    LegacyBundle(BackupBundle),
}

/// Prefix returned when a fresh encrypted vault must be set up locally before
/// synced credentials can be stored. The onboarding UI catches this to create
/// the local vault with the user's chosen master password and retry.
const LOCAL_VAULT_SETUP_REQUIRED: &str = "LOCAL_VAULT_SETUP_REQUIRED:";

fn decrypt_envelope_plaintext(
    encrypted_blob: &str,
    passphrase: Option<&str>,
    context: &str,
) -> Result<Vec<u8>, String> {
    let probe: serde_json::Value = serde_json::from_str(encrypted_blob)
        .map_err(|e| format!("Invalid {context}: {e}"))?;
    if !probe.get("encrypted").and_then(|v| v.as_bool()).unwrap_or(false) {
        return Err(format!("{context} is not an encrypted v2 envelope"));
    }
    let envelope: EncryptedBackupEnvelope = serde_json::from_value(probe)
        .map_err(|e| format!("Invalid encrypted {context} format: {e}"))?;
    if envelope.format_version != 2 {
        return Err(format!(
            "Unsupported encrypted {context} version: {}",
            envelope.format_version
        ));
    }
    let pw = passphrase.unwrap_or("").trim();
    if pw.is_empty() {
        return Err(format!(
            "This {context} is encrypted. Please enter its passphrase to decrypt it."
        ));
    }
    VaultManager::decrypt_with_passphrase(&envelope.ciphertext, pw, &envelope.salt, &envelope.nonce)
        .map_err(|e| e.to_string())
}

/// Decrypt a sync blob with the end-to-end encryption password and identify whether it is a
/// new plaintext `SyncSnapshot` or a legacy `BackupBundle`.
fn decode_sync_payload(encrypted_blob: &str, passphrase: &str) -> Result<DecodedSyncPayload, String> {
    let plaintext = decrypt_envelope_plaintext(encrypted_blob, Some(passphrase), "sync data")?;
    let value: serde_json::Value = serde_json::from_slice(&plaintext)
        .map_err(|e| format!("Decrypted sync data is malformed: {e}"))?;
    if value.get("sync_format_version").is_some() {
        let snapshot: SyncSnapshot = serde_json::from_value(value)
            .map_err(|e| format!("Invalid sync snapshot: {e}"))?;
        if snapshot.sync_format_version != SYNC_SNAPSHOT_FORMAT_VERSION {
            return Err(format!(
                "Unsupported sync snapshot version: {}",
                snapshot.sync_format_version
            ));
        }
        Ok(DecodedSyncPayload::Snapshot(snapshot))
    } else {
        let bundle: BackupBundle = serde_json::from_value(value)
            .map_err(|e| format!("Invalid legacy sync bundle: {e}"))?;
        Ok(DecodedSyncPayload::LegacyBundle(bundle))
    }
}

/// Re-encode a plaintext sync snapshot for this device's local vault mode and
/// import it. Never touches vault metadata or the vault encryption switch.
fn import_sync_snapshot(
    state: &AppState,
    snapshot: &SyncSnapshot,
    replace_all: bool,
) -> Result<ImportSummary, String> {
    let bundle = sync_snapshot_to_local_bundle(state, snapshot)?;
    apply_backup_bundle_inner(state, &bundle, replace_all, true)
}

/// Convert plaintext snapshot credentials into locally encoded `Credential`
/// rows (AES-GCM with the local vault key, or plaintext when vault encryption
/// is off), then wrap them in an internal bundle with no vault metadata so the
/// normal import path can merge all other tables.
fn sync_snapshot_to_local_bundle(
    state: &AppState,
    snapshot: &SyncSnapshot,
) -> Result<BackupBundle, String> {
    let has_credentials = !snapshot.credentials.is_empty();
    if has_credentials && state.vault.encryption_enabled() {
        if !state.db.vault_initialized().map_err(|e| e.to_string())? {
            return Err(format!(
                "{LOCAL_VAULT_SETUP_REQUIRED} Set up this device's vault master password (or skip local vault encryption) before restoring synced credentials."
            ));
        }
        if !state.vault.is_unlocked() {
            return Err("Vault is locked. Unlock the vault to import synced credentials.".to_string());
        }
    }

    let mut credentials = Vec::with_capacity(snapshot.credentials.len());
    for cred in &snapshot.credentials {
        let (ciphertext, nonce) = state.vault.encrypt(&cred.secret)?;
        let (passphrase_ciphertext, passphrase_nonce) = match &cred.passphrase {
            Some(passphrase) => {
                let (ct, nonce) = state.vault.encrypt(passphrase)?;
                (Some(ct), Some(nonce))
            }
            None => (None, None),
        };
        credentials.push(Credential {
            id: cred.id.clone(),
            kind: cred.kind.clone(),
            ciphertext,
            nonce,
            passphrase_ciphertext,
            passphrase_nonce,
            name: cred.name.clone(),
            key_type: cred.key_type.clone(),
            public_key: cred.public_key.clone(),
            fingerprint: cred.fingerprint.clone(),
            username: cred.username.clone(),
            created_at: cred.created_at.clone(),
            updated_at: cred.updated_at.clone(),
        });
    }

    Ok(BackupBundle {
        format_version: 1,
        app_version: snapshot.app_version.clone(),
        exported_at: snapshot.exported_at.clone(),
        vault_salt: None,
        vault_verifier_ciphertext: None,
        vault_verifier_nonce: None,
        vault_encryption_enabled: None,
        folders: snapshot.folders.clone(),
        snippet_folders: snapshot.snippet_folders.clone(),
        credentials,
        hosts: snapshot.hosts.clone(),
        port_forwards: snapshot.port_forwards.clone(),
        snippets: snapshot.snippets.clone(),
        known_hosts: snapshot.known_hosts.clone(),
        tombstones: snapshot.tombstones.clone(),
        workspace_presets: snapshot.workspace_presets.clone(),
        ai_providers: snapshot.ai_providers.clone(),
    })
}

/// Best-effort support for blobs pushed by an older client. They contain
/// vault-bound credential ciphertext, so they can only be imported when they
/// match this device's existing vault mode/key. Vault metadata is stripped so
/// a sync pull can never switch the local vault mode.
fn import_legacy_sync_bundle(
    state: &AppState,
    bundle: &BackupBundle,
    replace_all: bool,
) -> Result<ImportSummary, String> {
    if !bundle.credentials.is_empty()
        && !state
            .db
            .bundle_vault_matches(bundle)
            .map_err(|e| e.to_string())?
    {
        return Err("This sync data was uploaded by an older Termimus version using a different local vault key, so it cannot be decrypted on this device. Update and push from a device that can read it, then pull again.".to_string());
    }

    let mut local = bundle.clone();
    local.vault_salt = None;
    local.vault_verifier_ciphertext = None;
    local.vault_verifier_nonce = None;
    local.vault_encryption_enabled = None;
    apply_backup_bundle_inner(state, &local, replace_all, true)
}

// ── Sync secrets ────────────────────────────────────────────────────────────
// Sync config (relay auth token + end-to-end encryption password) lives in a dedicated
// sync-owned encrypted file, completely separate from the local vault key and
// the OS keyring. Vault encryption changes never invalidate it, and a locked
// vault never blocks loading it.

/// Store the sync config secrets. Empty secrets delete the entry.
#[tauri::command]
pub fn sync_secrets_save(auth_token: String, sync_password: String) -> Result<(), String> {
    sync_secrets::save(&auth_token, &sync_password)
}

/// Load the sync config secrets (`None` if nothing is stored).
#[tauri::command]
pub fn sync_secrets_load() -> Result<Option<SyncSecrets>, String> {
    sync_secrets::load()
}

/// Lists devices that have pushed revisions to the relay.
#[tauri::command]
pub async fn sync_get_devices(
    server_url: String,
    auth_token: Option<String>,
) -> Result<Vec<ConnectedDevice>, String> {
    let base = server_url.trim_end_matches('/');
    let client = sync_http_client()?;

    let req = apply_auth_header(client.get(format!("{base}/api/v1/sync/devices")), &auth_token);
    let res = match req.send().await {
        Ok(r) => r,
        Err(_) => return Ok(Vec::new()),
    };

    if !res.status().is_success() {
        return Ok(Vec::new());
    }

    let body: DevicesResponse = res.json().await.unwrap_or(DevicesResponse { devices: Vec::new() });
    Ok(body.devices)
}

// ================= AI COPILOT & BYOK COMMANDS =================

#[derive(Debug, Clone, Deserialize)]
pub struct TerminalAiRequest {
    /// Unique per request: names the stream event (`ai-stream-{request_id}`)
    /// and is the handle for `ai_cancel`.
    pub request_id: String,
    pub session_id: String,
    pub prompt: String,
    pub buffer_context: Option<String>,
    pub host_label: Option<String>,
    /// Detected via `ai_detect_environment`; preferred over the fallbacks below.
    pub environment: Option<crate::ai::TerminalEnvironment>,
    /// Fallback OS hint (host `os_icon`) when detection is unavailable.
    pub os_type: Option<String>,
    /// Fallback username (host config) when detection is unavailable.
    pub username: Option<String>,
    /// Earlier Copilot exchange this request follows up on (one turn only).
    #[serde(default)]
    pub previous: Option<AiPreviousTurn>,
}

/// One earlier question/answer pair, replayed as conversation context for a
/// follow-up. Only the prompt and answer travel — never the earlier terminal
/// buffer — so a follow-up doesn't silently resend old terminal output.
#[derive(Debug, Clone, Deserialize)]
pub struct AiPreviousTurn {
    pub prompt: String,
    pub answer: String,
}

/// Upper bound (in chars) for a replayed earlier answer, to keep follow-ups cheap.
const AI_PREVIOUS_ANSWER_MAX_CHARS: usize = 8_000;

/// Builds the chat messages: system prompt, the optional earlier exchange
/// (user + assistant), then the new user message.
fn ai_messages(
    system_prompt: String,
    previous: Option<&AiPreviousTurn>,
    user_content: String,
) -> Vec<crate::ai::ChatMessage> {
    use crate::ai::ChatMessage;
    let mut messages = vec![ChatMessage { role: "system".to_string(), content: system_prompt }];
    if let Some(prev) = previous.filter(|p| !p.answer.trim().is_empty()) {
        let question = if prev.prompt.trim().is_empty() {
            "Please diagnose the terminal issue.".to_string()
        } else {
            prev.prompt.trim().to_string()
        };
        let answer: String = prev.answer.trim().chars().take(AI_PREVIOUS_ANSWER_MAX_CHARS).collect();
        messages.push(ChatMessage { role: "user".to_string(), content: question });
        messages.push(ChatMessage { role: "assistant".to_string(), content: answer });
    }
    messages.push(ChatMessage { role: "user".to_string(), content: user_content });
    messages
}

impl TerminalAiRequest {
    fn prompt_target(&self) -> crate::ai::PromptTarget<'_> {
        crate::ai::PromptTarget {
            host_label: self.host_label.as_deref(),
            environment: self.environment.as_ref(),
            os_fallback: self.os_type.as_deref(),
            user_fallback: self.username.as_deref(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct AiProviderSummary {
    pub id: String,
    pub name: String,
    pub provider_type: String,
    pub base_url: String,
    pub model_name: String,
    pub has_api_key: bool,
    pub is_active: bool,
    pub created_at: String,
    pub updated_at: String,
}

#[tauri::command]
pub fn ai_provider_list(state: State<AppState>) -> Result<Vec<AiProviderSummary>, String> {
    let providers = state.db.list_ai_providers().map_err(|e| e.to_string())?;
    let summaries = providers
        .into_iter()
        .map(|p| AiProviderSummary {
            id: p.id,
            name: p.name,
            provider_type: p.provider_type,
            base_url: p.base_url,
            model_name: p.model_name,
            has_api_key: p.credential_id.is_some(),
            is_active: p.is_active,
            created_at: p.created_at,
            updated_at: p.updated_at,
        })
        .collect();
    Ok(summaries)
}

#[tauri::command]
pub fn ai_provider_get_active(state: State<AppState>) -> Result<Option<AiProviderSummary>, String> {
    let active = state.db.get_active_ai_provider().map_err(|e| e.to_string())?;
    Ok(active.map(|p| AiProviderSummary {
        id: p.id,
        name: p.name,
        provider_type: p.provider_type,
        base_url: p.base_url,
        model_name: p.model_name,
        has_api_key: p.credential_id.is_some(),
        is_active: p.is_active,
        created_at: p.created_at,
        updated_at: p.updated_at,
    }))
}

#[tauri::command]
pub fn ai_provider_save(
    state: State<AppState>,
    id: Option<String>,
    input: AiProviderInput,
) -> Result<AiProviderSummary, String> {
    let now = Utc::now().to_rfc3339();
    let provider_id = id.unwrap_or_else(|| format!("ai-{}", Uuid::new_v4()));

    let existing = state.db.get_ai_provider(&provider_id).map_err(|e| e.to_string())?;
    let created_at = existing.as_ref().map(|p| p.created_at.clone()).unwrap_or_else(|| now.clone());
    let mut credential_id = existing.as_ref().and_then(|p| p.credential_id.clone());

    // Handle API key storage in Vault
    if let Some(ref key) = input.api_key {
        let trimmed_key = key.trim();
        if !trimmed_key.is_empty() {
            if !state.vault.is_unlocked() {
                return Err("Vault is locked. Unlock the vault to save the API key.".to_string());
            }

            let (ciphertext, nonce) = state.vault.encrypt(trimmed_key.as_bytes())?;
            let cred_id = credential_id.unwrap_or_else(|| format!("cred-ai-{}", Uuid::new_v4()));
            let cred = Credential {
                id: cred_id.clone(),
                kind: "ai_api_key".to_string(),
                ciphertext,
                nonce,
                passphrase_ciphertext: None,
                passphrase_nonce: None,
                name: format!("AI Key: {}", input.name),
                key_type: "API_KEY".to_string(),
                public_key: String::new(),
                fingerprint: String::new(),
                username: None,
                created_at: now.clone(),
                updated_at: now.clone(),
            };
            state.db.save_credential(&cred).map_err(|e| e.to_string())?;
            credential_id = Some(cred_id);
        } else if existing.is_some() && key.is_empty() {
            // Explicitly cleared
            if let Some(ref old_cid) = credential_id {
                let _ = state.db.delete_credential(old_cid);
            }
            credential_id = None;
        }
    }

    let provider = AiProvider {
        id: provider_id,
        name: input.name,
        provider_type: input.provider_type,
        base_url: input.base_url,
        model_name: input.model_name,
        credential_id: credential_id.clone(),
        is_active: input.is_active,
        created_at,
        updated_at: now.clone(),
    };

    state.db.save_ai_provider(&provider).map_err(|e| e.to_string())?;

    Ok(AiProviderSummary {
        id: provider.id,
        name: provider.name,
        provider_type: provider.provider_type,
        base_url: provider.base_url,
        model_name: provider.model_name,
        has_api_key: credential_id.is_some(),
        is_active: provider.is_active,
        created_at: provider.created_at,
        updated_at: now,
    })
}

#[tauri::command]
pub fn ai_provider_set_active(state: State<AppState>, id: String) -> Result<(), String> {
    state.db.set_active_ai_provider(&id).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn ai_provider_delete(state: State<AppState>, id: String) -> Result<(), String> {
    if let Ok(Some(provider)) = state.db.get_ai_provider(&id) {
        if let Some(cred_id) = provider.credential_id {
            let _ = state.db.delete_credential(&cred_id);
        }
    }
    state.db.delete_ai_provider(&id).map_err(|e| e.to_string())
}

fn resolve_api_key_for_provider(state: &AppState, provider_id: &str) -> Result<Option<String>, String> {
    let provider = state.db.get_ai_provider(provider_id).map_err(|e| e.to_string())?
        .ok_or_else(|| "AI Provider not found".to_string())?;

    if let Some(ref cred_id) = provider.credential_id {
        if !state.vault.is_unlocked() {
            return Err("Vault is locked. Unlock vault to use the saved API key.".to_string());
        }
        let cred = state.db.get_credential(cred_id).map_err(|e| e.to_string())?
            .ok_or_else(|| "API Key credential not found in vault".to_string())?;
        let decrypted_bytes = state.vault.decrypt(&cred.ciphertext, &cred.nonce)?;
        let key_str = String::from_utf8(decrypted_bytes)
            .map_err(|_| "Failed to decode API key as valid UTF-8".to_string())?;
        Ok(Some(key_str))
    } else {
        Ok(None)
    }
}

/// The key typed into the provider form, else the one saved for provider `id`.
fn resolve_input_api_key(
    state: &AppState,
    id: Option<&str>,
    input: &AiProviderInput,
) -> Result<Option<String>, String> {
    match (input.api_key.as_deref().map(str::trim).filter(|k| !k.is_empty()), id) {
        (Some(key), _) => Ok(Some(key.to_string())),
        (None, Some(id)) => resolve_api_key_for_provider(state, id),
        (None, None) => Ok(None),
    }
}

#[tauri::command]
pub async fn ai_provider_test(
    state: State<'_, AppState>,
    id: Option<String>,
    temp_input: Option<AiProviderInput>,
) -> Result<String, String> {
    let (provider_type, base_url, model_name, api_key_opt) = if let Some(input) = temp_input {
        let key = resolve_input_api_key(&state, id.as_deref(), &input)?;
        (input.provider_type, input.base_url, input.model_name, key)
    } else if let Some(ref pid) = id {
        let p = state.db.get_ai_provider(pid).map_err(|e| e.to_string())?
            .ok_or_else(|| "AI Provider not found".to_string())?;
        let key = resolve_api_key_for_provider(&state, pid)?;
        (p.provider_type, p.base_url, p.model_name, key)
    } else {
        return Err("No provider configuration specified to test".to_string());
    };

    state.ai.test_connection(
        &provider_type,
        &base_url,
        &model_name,
        api_key_opt.as_deref(),
    ).await
}

/// Models offered by the provider being edited, for the model picker.
#[tauri::command]
pub async fn ai_provider_list_models(
    state: State<'_, AppState>,
    id: Option<String>,
    input: AiProviderInput,
) -> Result<Vec<String>, String> {
    let key = resolve_input_api_key(&state, id.as_deref(), &input)?;
    state.ai.list_models(&input.provider_type, &input.base_url, key.as_deref()).await
}

/// Detects OS / shell / user / package manager of a terminal session.
/// SSH: runs a probe on a new exec channel over the existing (already
/// host-key-verified) connection — nothing is typed into the user's PTY.
/// Local: runs the same probe on this machine.
#[tauri::command]
pub async fn ai_detect_environment(
    state: State<'_, AppState>,
    session_id: String,
    is_local: bool,
) -> Result<crate::ai::TerminalEnvironment, String> {
    if is_local {
        return crate::ai::detect_local_environment().await;
    }
    let output = state
        .ssh
        .exec_capture(
            &session_id,
            crate::ai::PROBE_SCRIPT,
            std::time::Duration::from_secs(6),
            16 * 1024,
        )
        .await?;
    Ok(crate::ai::parse_probe_output(&output))
}

/// Risk classification for a command the user is about to run from the Copilot
/// (e.g. a fix suggested inside an Explain answer). Uses the same local
/// heuristic as generated commands, independent of the model.
#[derive(serde::Serialize)]
pub struct AiCommandRisk {
    pub risk: crate::ai::RiskLevel,
    pub reasons: Vec<String>,
}

#[tauri::command]
pub fn ai_classify_command(command: String) -> Result<AiCommandRisk, String> {
    let (risk, reasons) = crate::ai::classify_risk(&command);
    Ok(AiCommandRisk { risk, reasons })
}

/// Aborts an in-flight `ai_generate_terminal_command` / `ai_explain_terminal_error`.
#[tauri::command]
pub fn ai_cancel(state: State<'_, AppState>, request_id: String) -> Result<bool, String> {
    Ok(state.ai.cancel(&request_id))
}

/// Shared streaming runner: resolves the active provider + key, streams chunks
/// to `ai-stream-{request_id}`, and makes the request cancellable.
async fn run_ai_stream(
    app: &AppHandle,
    state: &AppState,
    request_id: &str,
    messages: Vec<crate::ai::ChatMessage>,
) -> Result<String, String> {
    let provider = state.db.get_active_ai_provider().map_err(|e| e.to_string())?
        .ok_or_else(|| "No active AI provider configured. Open Settings > AI Copilot to configure a provider (OpenAI, DeepSeek, Ollama, etc.).".to_string())?;
    let api_key = resolve_api_key_for_provider(state, &provider.id)?;

    let event_name = format!("ai-stream-{request_id}");
    let app_handle = app.clone();
    let stream_event = event_name.clone();

    let result = state
        .ai
        .run_cancellable(
            request_id,
            state.ai.stream_chat_completion(
                &provider.provider_type,
                &provider.base_url,
                &provider.model_name,
                api_key.as_deref(),
                &messages,
                move |chunk, done| {
                    let _ = app_handle.emit(
                        &stream_event,
                        crate::ai::AiStreamChunk {
                            chunk: chunk.to_string(),
                            done,
                            error: None,
                        },
                    );
                    Ok(())
                },
            ),
        )
        .await;

    if let Err(ref e) = result {
        // A user cancel is not an error worth surfacing on the stream.
        if e != crate::ai::AI_CANCELLED {
            let _ = app.emit(
                &event_name,
                crate::ai::AiStreamChunk {
                    chunk: String::new(),
                    done: true,
                    error: Some(e.clone()),
                },
            );
        }
    }
    result
}

fn build_user_content(header: &str, buffer: Option<&str>) -> String {
    let mut content = String::new();
    if let Some(buf) = buffer {
        let trimmed = buf.trim();
        if !trimmed.is_empty() {
            content.push_str(header);
            content.push_str("\n```\n");
            content.push_str(&crate::ai::sanitize_terminal_buffer(trimmed));
            content.push_str("\n```\n\n");
        }
    }
    content
}

#[tauri::command]
pub async fn ai_generate_terminal_command(
    app: AppHandle,
    state: State<'_, AppState>,
    request: TerminalAiRequest,
) -> Result<crate::ai::AiCommandResult, String> {
    let system_prompt = crate::ai::build_command_system_prompt(&request.prompt_target());

    let mut user_content =
        build_user_content("Recent terminal output:", request.buffer_context.as_deref());
    user_content.push_str(if request.previous.is_some() { "Follow-up task: " } else { "Task: " });
    user_content.push_str(&request.prompt);

    let messages = ai_messages(system_prompt, request.previous.as_ref(), user_content);

    let raw = run_ai_stream(&app, &state, &request.request_id, messages).await?;
    let result = crate::ai::parse_command_response(&raw);
    if result.command.trim().is_empty() {
        return Err("The AI provider returned an empty command.".to_string());
    }
    Ok(result)
}

#[tauri::command]
pub async fn ai_explain_terminal_error(
    app: AppHandle,
    state: State<'_, AppState>,
    request: TerminalAiRequest,
) -> Result<String, String> {
    let system_prompt = crate::ai::build_explain_system_prompt(&request.prompt_target());

    let mut user_content =
        build_user_content("Terminal error / output:", request.buffer_context.as_deref());
    if !request.prompt.trim().is_empty() {
        user_content.push_str("User note / question: ");
        user_content.push_str(&request.prompt);
    } else if request.previous.is_some() {
        user_content.push_str("Re-check the issue against the output above and update the diagnosis and fix.");
    } else {
        user_content.push_str("Please diagnose this terminal issue and provide the fix command.");
    }

    let messages = ai_messages(system_prompt, request.previous.as_ref(), user_content);

    let raw = run_ai_stream(&app, &state, &request.request_id, messages).await?;
    Ok(crate::ai::command::strip_code_fences(&raw))
}

#[cfg(test)]
mod ai_message_tests {
    use super::*;

    #[test]
    fn without_previous_sends_system_and_user() {
        let m = ai_messages("sys".into(), None, "ask".into());
        let roles: Vec<_> = m.iter().map(|m| m.role.as_str()).collect();
        assert_eq!(roles, ["system", "user"]);
    }

    #[test]
    fn follow_up_replays_one_turn_before_new_question() {
        let prev = AiPreviousTurn { prompt: "why?".into(), answer: "because".into() };
        let m = ai_messages("sys".into(), Some(&prev), "and now?".into());
        let pairs: Vec<_> = m.iter().map(|m| (m.role.as_str(), m.content.as_str())).collect();
        assert_eq!(
            pairs,
            [("system", "sys"), ("user", "why?"), ("assistant", "because"), ("user", "and now?")]
        );
    }

    #[test]
    fn empty_previous_answer_is_ignored_and_long_one_truncated() {
        let empty = AiPreviousTurn { prompt: "q".into(), answer: "  ".into() };
        assert_eq!(ai_messages("s".into(), Some(&empty), "u".into()).len(), 2);

        let long = AiPreviousTurn { prompt: "".into(), answer: "x".repeat(20_000) };
        let m = ai_messages("s".into(), Some(&long), "u".into());
        assert_eq!(m[2].content.chars().count(), AI_PREVIOUS_ANSWER_MAX_CHARS);
        assert!(!m[1].content.is_empty());
    }
}

#[cfg(test)]
mod sync_vault_tests {
    //! Two-device simulation of issue #62 with real vault crypto: two
    //! independent databases stand in for device A and device B, and backup
    //! bundles stand in for what travels through the sync relay.
    use super::*;

    const SECRET: &[u8] = b"ssh-password-123";

    /// Same steps as the `vault_setup` command; returns the derived key.
    fn setup_vault(db: &Database, password: &str) -> [u8; 32] {
        let salt = VaultManager::generate_salt();
        let key = VaultManager::derive_key(password, &salt).unwrap();
        let (ct, nonce) = VaultManager::encrypt_with_key(&key, VaultManager::verification_payload()).unwrap();
        db.set_vault_meta("salt", &salt).unwrap();
        db.set_vault_meta("verifier_ciphertext", &ct).unwrap();
        db.set_vault_meta("verifier_nonce", &nonce).unwrap();
        key
    }

    /// Same steps as `vault_change_password`: fresh salt, re-encrypt every
    /// credential with a bumped `updated_at`, commit atomically.
    fn change_password(db: &Database, old_key: &[u8; 32], new_password: &str) -> [u8; 32] {
        let new_salt = VaultManager::generate_salt();
        let new_key = VaultManager::derive_key(new_password, &new_salt).unwrap();
        let mut updated = Vec::new();
        for mut cred in db.list_credentials().unwrap() {
            let plain = VaultManager::decrypt_with_key(old_key, &cred.ciphertext, &cred.nonce).unwrap();
            let (ct, nonce) = VaultManager::encrypt_with_key(&new_key, &plain).unwrap();
            cred.ciphertext = ct;
            cred.nonce = nonce;
            cred.updated_at = "2099-01-01T00:00:00+00:00".into();
            updated.push(cred);
        }
        let (vct, vnonce) = VaultManager::encrypt_with_key(&new_key, VaultManager::verification_payload()).unwrap();
        db.rekey_vault(&new_salt, &vct, &vnonce, &updated).unwrap();
        new_key
    }

    #[test]
    fn an_edited_host_only_keeps_a_credential_that_fits_its_login() {
        let db = Database::open_in_memory().unwrap();
        let key = setup_vault(&db, "pw");
        add_credential(&db, &key, "saved-password");
        let host = Host {
            id: "h1".into(),
            folder_id: None,
            label: "h1".into(),
            address: "10.0.0.1".into(),
            port: 22,
            username: "root".into(),
            auth_method: "password".into(),
            credential_id: Some("saved-password".into()),
            tags: vec![],
            last_connected_at: None,
            os_icon: None,
            jump_host_id: None,
            created_at: String::new(),
            updated_at: String::new(),
        };
        let kept = |method: &str, cleared| kept_credential(&db, &host, method, cleared).unwrap();
        assert_eq!(kept("password", false).as_deref(), Some("saved-password"));
        assert_eq!(kept("password", true), None);
        // Switching the login method must not reuse the other kind of secret.
        assert_eq!(kept("private_key", false), None);
    }

    fn add_credential(db: &Database, key: &[u8; 32], id: &str) {
        let (ct, nonce) = VaultManager::encrypt_with_key(key, SECRET).unwrap();
        db.save_credential(&Credential {
            id: id.into(),
            kind: "password".into(),
            ciphertext: ct,
            nonce,
            passphrase_ciphertext: None,
            passphrase_nonce: None,
            name: id.into(),
            key_type: String::new(),
            public_key: String::new(),
            fingerprint: String::new(),
            username: None,
            created_at: "2026-01-01T00:00:00+00:00".into(),
            updated_at: "2026-01-01T00:00:00+00:00".into(),
        })
        .unwrap();
    }

    fn add_credential_secret(state: &AppState, id: &str, secret: &[u8]) {
        let (ct, nonce) = state.vault.encrypt(secret).unwrap();
        state
            .db
            .save_credential(&Credential {
                id: id.into(),
                kind: "password".into(),
                ciphertext: ct,
                nonce,
                passphrase_ciphertext: None,
                passphrase_nonce: None,
                name: id.into(),
                key_type: String::new(),
                public_key: String::new(),
                fingerprint: String::new(),
                username: None,
                created_at: "2026-01-01T00:00:00+00:00".into(),
                updated_at: "2026-01-01T00:00:00+00:00".into(),
            })
            .unwrap();
    }

    fn decrypts(db: &Database, key: &[u8; 32], id: &str) -> bool {
        let c = db.get_credential(id).unwrap().unwrap();
        VaultManager::decrypt_with_key(key, &c.ciphertext, &c.nonce).as_deref() == Ok(SECRET)
    }

    fn sync_blob(state: &AppState, passphrase: &str) -> String {
        let snapshot = export_sync_snapshot(state).unwrap();
        encrypt_sync_snapshot(&snapshot, passphrase).unwrap()
    }

    fn pull_sync_blob(
        state: &AppState,
        blob: &str,
        passphrase: &str,
        replace_all: bool,
    ) -> Result<ImportSummary, String> {
        match decode_sync_payload(blob, passphrase)? {
            DecodedSyncPayload::Snapshot(snapshot) => {
                import_sync_snapshot(state, &snapshot, replace_all)
            }
            DecodedSyncPayload::LegacyBundle(bundle) => {
                import_legacy_sync_bundle(state, &bundle, replace_all)
            }
        }
    }

    #[test]
    fn encrypted_and_unencrypted_devices_sync_in_both_directions() {
        // Device A: encrypted vault with cred-a.
        let a = test_state(Database::open_in_memory().unwrap());
        let key_a = setup_vault(&a.db, "a-password");
        a.vault.set_key(key_a);
        add_credential(&a.db, &key_a, "cred-a");
        let salt_a = a.db.get_vault_meta("salt").unwrap();

        // Device B: no-encryption mode with its own cred-b.
        let b = test_state(Database::open_in_memory().unwrap());
        b.db.set_vault_encryption_disabled(&[]).unwrap();
        b.vault.set_encryption_enabled(false);
        add_credential_secret(&b, "cred-b", b"b-secret");

        // A -> B: sync payload is plaintext inside the sync-passphrase
        // envelope, so B stores it according to its own (unencrypted) mode.
        let blob_a = sync_blob(&a, "sync-passphrase");
        assert!(!blob_a.contains("ssh-password-123"));
        let DecodedSyncPayload::Snapshot(snapshot) = decode_sync_payload(&blob_a, "sync-passphrase").unwrap() else {
            panic!("expected a new-format sync snapshot");
        };
        assert_eq!(snapshot.credentials[0].secret, SECRET);
        let snapshot_json = serde_json::to_string(&snapshot).unwrap();
        assert!(!snapshot_json.contains("vault_salt"));
        assert!(!snapshot_json.contains("vault_encryption_enabled"));

        let summary = pull_sync_blob(&b, &blob_a, "sync-passphrase", false).unwrap();
        assert_eq!(summary.credentials_skipped_incompatible, 0);
        assert!(!summary.vault_meta_restored);
        let cred_a_on_b = b.db.get_credential("cred-a").unwrap().unwrap();
        assert_eq!(cred_a_on_b.ciphertext, SECRET);
        assert!(cred_a_on_b.nonce.is_empty());
        assert_eq!(
            b.db.get_credential("cred-b").unwrap().unwrap().ciphertext,
            b"b-secret"
        );
        assert!(!b.db.vault_encryption_enabled().unwrap());
        assert!(b.db.get_vault_meta("salt").unwrap().is_none());

        // B -> A: plaintext snapshot credentials are re-encrypted with A's key.
        let blob_b = sync_blob(&b, "sync-passphrase");
        let summary = pull_sync_blob(&a, &blob_b, "sync-passphrase", false).unwrap();
        assert_eq!(summary.credentials_skipped_incompatible, 0);
        assert!(!summary.vault_meta_restored);
        let cred_b_on_a = a.db.get_credential("cred-b").unwrap().unwrap();
        assert!(!cred_b_on_a.nonce.is_empty());
        assert_eq!(
            a.vault
                .decrypt(&cred_b_on_a.ciphertext, &cred_b_on_a.nonce)
                .unwrap(),
            b"b-secret"
        );
        assert!(a.db.vault_encryption_enabled().unwrap());
        assert_eq!(a.db.get_vault_meta("salt").unwrap(), salt_a);
        assert!(decrypts(&a.db, &key_a, "cred-a"));
    }

    #[test]
    fn independent_vaults_and_password_changes_no_longer_pause_sync() {
        // Issue #62: same master password, separately created vaults have
        // different salts/keys. With the plaintext sync snapshot, credentials
        // are re-encrypted for the receiving device instead of pausing sync.
        let a = test_state(Database::open_in_memory().unwrap());
        let key_a = setup_vault(&a.db, "same-password");
        a.vault.set_key(key_a);
        add_credential(&a.db, &key_a, "cred-a");
        let salt_a = a.db.get_vault_meta("salt").unwrap();

        let b = test_state(Database::open_in_memory().unwrap());
        let key_b = setup_vault(&b.db, "same-password");
        b.vault.set_key(key_b);
        assert_ne!(key_a, key_b);
        add_credential(&b.db, &key_b, "cred-b");

        // B changes its master password (fresh salt + re-encrypted cred-b),
        // then pushes. A can still merge it with its own key.
        let key_b_new = change_password(&b.db, &key_b, "new-password");
        b.vault.set_key(key_b_new);
        let blob_b = sync_blob(&b, "sync-passphrase");
        let summary = pull_sync_blob(&a, &blob_b, "sync-passphrase", false).unwrap();
        assert_eq!(summary.credentials_skipped_incompatible, 0);
        let cred_b_on_a = a.db.get_credential("cred-b").unwrap().unwrap();
        assert_eq!(
            a.vault
                .decrypt(&cred_b_on_a.ciphertext, &cred_b_on_a.nonce)
                .unwrap(),
            SECRET
        );
        // A's own vault mode/key and existing credential are untouched.
        assert!(decrypts(&a.db, &key_a, "cred-a"));
        assert_eq!(a.db.get_vault_meta("salt").unwrap(), salt_a);
    }

    #[test]
    fn sync_export_requires_unlocked_vault_for_encrypted_credentials() {
        let a = test_state(Database::open_in_memory().unwrap());
        let key_a = setup_vault(&a.db, "a-password");
        add_credential(&a.db, &key_a, "cred-a");
        // Key was never loaded into the in-memory vault, so it is locked.
        assert!(export_sync_snapshot(&a).is_err());
    }

    #[test]
    fn regular_backups_never_include_plaintext_credentials() {
        let a = test_state(Database::open_in_memory().unwrap());
        let key_a = setup_vault(&a.db, "a-password");
        a.vault.set_key(key_a);
        add_credential(&a.db, &key_a, "cred-a");

        let bundle = a.db.export_backup_bundle("test").unwrap();
        let json = serde_json::to_string(&bundle).unwrap();
        assert!(!json.contains("ssh-password-123"));
        assert!(!json.contains("portable_credentials"));
        assert!(!json.contains("sync_format_version"));
    }

    #[test]
    fn sync_snapshot_round_trips_through_the_encrypted_envelope() {
        let a = test_state(Database::open_in_memory().unwrap());
        let key_a = setup_vault(&a.db, "a-password");
        a.vault.set_key(key_a);
        add_credential(&a.db, &key_a, "cred-a");

        let snapshot = export_sync_snapshot(&a).unwrap();
        let blob = encrypt_sync_snapshot(&snapshot, "sync-passphrase").unwrap();
        assert!(!blob.contains("ssh-password-123"));
        let DecodedSyncPayload::Snapshot(decoded) =
            decode_sync_payload(&blob, "sync-passphrase").unwrap()
        else {
            panic!("expected a new-format sync snapshot");
        };
        assert_eq!(decoded.credentials[0].secret, SECRET);
        // Wrong passphrase or missing passphrase cannot decrypt it.
        assert!(decode_sync_payload(&blob, "wrong-passphrase").is_err());
    }

    #[test]
    fn fresh_encrypted_vault_needs_local_setup_but_plain_mode_imports_directly() {
        let src = test_state(Database::open_in_memory().unwrap());
        let key_src = setup_vault(&src.db, "src-password");
        src.vault.set_key(key_src);
        add_credential(&src.db, &key_src, "cred-a");
        let blob = sync_blob(&src, "sync-passphrase");

        // Fresh encrypted vault: sync layer asks the UI to set up the local
        // vault (or skip local encryption) instead of switching modes itself.
        let fresh = test_state(Database::open_in_memory().unwrap());
        let err = pull_sync_blob(&fresh, &blob, "sync-passphrase", false).unwrap_err();
        assert!(err.starts_with(LOCAL_VAULT_SETUP_REQUIRED));
        assert!(fresh.db.list_credentials().unwrap().is_empty());
        assert!(fresh.db.vault_encryption_enabled().unwrap());
        assert!(!fresh.db.vault_initialized().unwrap());

        // No-encryption local vault can import the same snapshot immediately.
        let plain = test_state(Database::open_in_memory().unwrap());
        plain.db.set_vault_encryption_disabled(&[]).unwrap();
        plain.vault.set_encryption_enabled(false);
        let summary = pull_sync_blob(&plain, &blob, "sync-passphrase", false).unwrap();
        assert_eq!(summary.credentials_skipped_incompatible, 0);
        assert_eq!(
            plain.db.get_credential("cred-a").unwrap().unwrap().ciphertext,
            SECRET
        );
    }

    #[test]
    fn legacy_vault_bound_sync_bundle_only_imports_when_vault_matches() {
        let a = test_state(Database::open_in_memory().unwrap());
        let key_a = setup_vault(&a.db, "a-password");
        a.vault.set_key(key_a);
        add_credential(&a.db, &key_a, "cred-a");
        let legacy_blob = encrypt_backup_bundle(&a.db.export_backup_bundle("test").unwrap(), "sync-passphrase").unwrap();

        // Different vault key: refuse without switching modes or corrupting data.
        let b = test_state(Database::open_in_memory().unwrap());
        let key_b = setup_vault(&b.db, "b-password");
        b.vault.set_key(key_b);
        let err = pull_sync_blob(&b, &legacy_blob, "sync-passphrase", false).unwrap_err();
        assert!(err.contains("older Termimus"));
        assert!(b.db.list_credentials().unwrap().is_empty());
        assert!(b.db.vault_encryption_enabled().unwrap());

        // Same vault key: legacy credentials still merge, metadata untouched.
        let summary = pull_sync_blob(&a, &legacy_blob, "sync-passphrase", false).unwrap();
        assert_eq!(summary.credentials_skipped_incompatible, 0);
        assert!(!summary.vault_meta_restored);
        assert!(decrypts(&a.db, &key_a, "cred-a"));
    }

    #[test]
    fn replace_all_sync_import_never_switches_the_local_vault_mode() {
        let src = test_state(Database::open_in_memory().unwrap());
        let key_src = setup_vault(&src.db, "src-password");
        src.vault.set_key(key_src);
        add_credential(&src.db, &key_src, "cred-a");
        let blob = sync_blob(&src, "sync-passphrase");

        // Encrypted destination with its own key keeps that key; the imported
        // credential is re-encrypted under it instead of adopting the source.
        let enc = test_state(Database::open_in_memory().unwrap());
        let key_enc = setup_vault(&enc.db, "dest-password");
        enc.vault.set_key(key_enc);
        let salt_enc = enc.db.get_vault_meta("salt").unwrap();
        add_credential(&enc.db, &key_enc, "old-cred");
        pull_sync_blob(&enc, &blob, "sync-passphrase", true).unwrap();
        assert!(enc.db.vault_encryption_enabled().unwrap());
        assert_eq!(enc.db.get_vault_meta("salt").unwrap(), salt_enc);
        assert!(enc.db.get_credential("old-cred").unwrap().is_none());
        let imported = enc.db.get_credential("cred-a").unwrap().unwrap();
        assert!(!imported.nonce.is_empty());
        assert_eq!(
            enc.vault.decrypt(&imported.ciphertext, &imported.nonce).unwrap(),
            SECRET
        );

        // No-encryption destination stays unencrypted after Replace All.
        let plain = test_state(Database::open_in_memory().unwrap());
        plain.db.set_vault_encryption_disabled(&[]).unwrap();
        plain.vault.set_encryption_enabled(false);
        add_credential_secret(&plain, "old-cred", b"old-secret");
        pull_sync_blob(&plain, &blob, "sync-passphrase", true).unwrap();
        assert!(!plain.db.vault_encryption_enabled().unwrap());
        assert!(plain.db.get_vault_meta("salt").unwrap().is_none());
        assert!(plain.db.get_credential("old-cred").unwrap().is_none());
        assert_eq!(
            plain.db.get_credential("cred-a").unwrap().unwrap().ciphertext,
            SECRET
        );
    }

    fn test_state(db: Database) -> AppState {
        AppState {
            db: Arc::new(db),
            vault: Arc::new(VaultManager::new()),
            ssh: Arc::new(SessionManager::new()),
            sftp: Arc::new(SftpManager::new()),
            tunnel: Arc::new(TunnelManager::new()),
            pty: Arc::new(PtyManager::new()),
            serial: Arc::new(crate::serial::SerialManager::new()),
            ai: Arc::new(crate::ai::AiClient::new()),
        }
    }

    #[test]
    fn disabling_encryption_before_setup_skips_vault_without_unlock() {
        let state = test_state(Database::open_in_memory().unwrap());
        assert!(state.vault.encryption_enabled());
        assert!(!state.vault.is_unlocked());
        assert!(!state.db.vault_initialized().unwrap());

        vault_encryption_disable_impl(&state).unwrap();

        assert!(!state.vault.encryption_enabled());
        assert!(state.vault.is_unlocked());
        assert!(!state.db.vault_encryption_enabled().unwrap());
        assert!(!state.db.vault_initialized().unwrap());
    }

    #[test]
    fn disabling_encryption_plaintexts_secrets_and_re_enabling_encrypts_them_again() {
        let state = test_state(Database::open_in_memory().unwrap());
        let key = setup_vault(&state.db, "old-password");
        state.vault.set_key(key);
        add_credential(&state.db, &key, "cred-1");

        vault_encryption_disable_impl(&state).unwrap();
        assert!(!state.vault.encryption_enabled());
        assert!(state.vault.is_unlocked());
        let cred = state.db.get_credential("cred-1").unwrap().unwrap();
        assert_eq!(cred.ciphertext, SECRET);
        assert!(cred.nonce.is_empty());
        assert!(state.db.get_vault_meta("salt").unwrap().is_none());

        // A credential saved while encryption is off is stored plaintext too.
        let (ct, nonce) = state.vault.encrypt(b"added-later").unwrap();
        state.db.save_credential(&Credential {
            id: "cred-2".into(),
            kind: "password".into(),
            ciphertext: ct,
            nonce,
            passphrase_ciphertext: None,
            passphrase_nonce: None,
            name: "c2".into(),
            key_type: String::new(),
            public_key: String::new(),
            fingerprint: String::new(),
            username: None,
            created_at: "2026-01-01T00:00:00+00:00".into(),
            updated_at: "2026-01-01T00:00:00+00:00".into(),
        }).unwrap();
        let cred2 = state.db.get_credential("cred-2").unwrap().unwrap();
        assert_eq!(cred2.ciphertext, b"added-later");
        assert!(cred2.nonce.is_empty());

        vault_encryption_enable_impl(&state, "new-password".to_string()).unwrap();
        assert!(state.vault.encryption_enabled());
        assert!(state.vault.is_unlocked());
        let reopened = |id: &str| -> Vec<u8> {
            let c = state.db.get_credential(id).unwrap().unwrap();
            assert!(!c.nonce.is_empty(), "stored again as AES-GCM ciphertext");
            state.vault.decrypt(&c.ciphertext, &c.nonce).unwrap()
        };
        assert_eq!(reopened("cred-1"), SECRET);
        assert_eq!(reopened("cred-2"), b"added-later");

        // The new master password is the one that unlocks the re-encrypted vault.
        state.vault.lock();
        assert!(!state.vault.is_unlocked());
        let salt = state.db.get_vault_meta("salt").unwrap().unwrap();
        state.vault.set_key(VaultManager::derive_key("new-password", &salt).unwrap());
        assert!(state.vault.is_unlocked());
        assert_eq!(reopened("cred-1"), SECRET);
    }
}
