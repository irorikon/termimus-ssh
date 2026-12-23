import { create } from "zustand";
import { api } from "../lib/api";
import { useSettingsStore } from "./useSettingsStore";

interface VaultState {
  isInitialized: boolean;
  isUnlocked: boolean;
  /** False in explicit no-encryption mode: no master password, no lock/unlock. */
  isEncryptionEnabled: boolean;
  /** Whether the setup/unlock prompt is shown. Cancellable once the vault
   *  exists; the user can reopen it from Settings > Security & Vault. */
  isUnlockPromptOpen: boolean;
  /** Whether the open prompt may be cancelled. The app-startup prompt is
   *  mandatory (the vault must be unlocked to use the app); prompts raised
   *  in-session (manual lock, reopened from Settings) are cancellable. */
  isUnlockPromptDismissable: boolean;
  /** Full app lock (Header padlock): the UI is covered by the AppLockScreen
   *  overlay until the user re-authenticates. SSH/SFTP sessions and terminal
   *  buffers stay alive underneath; only the vault key is zeroized. */
  isAppLocked: boolean;
  isLoading: boolean;
  error: string | null;
  isBiometricSupported: boolean;
  refresh: () => Promise<void>;
  setup: (password: string) => Promise<void>;
  unlock: (password: string) => Promise<void>;
  unlockWithBiometric: () => Promise<boolean>;
  disableEncryption: () => Promise<void>;
  enableEncryption: (password: string) => Promise<void>;
  lock: () => Promise<void>;
  lockApp: () => Promise<void>;
  autoLock: () => Promise<void>;
  openUnlockPrompt: () => void;
  closeUnlockPrompt: () => void;
}

// Set when a keyring auto-unlock attempt found no usable entry: the next
// manual unlock should refresh the stored key instead of leaving biometrics
// permanently broken. Avoids rewriting the keychain on every normal unlock.
let keyringNeedsRefresh = false;

export const useVaultStore = create<VaultState>((set, get) => ({
  isInitialized: false,
  isUnlocked: false,
  isEncryptionEnabled: true,
  isUnlockPromptOpen: true,
  isUnlockPromptDismissable: false,
  isAppLocked: false,
  isLoading: true,
  error: null,
  isBiometricSupported: false,

  refresh: async () => {
    set({ isLoading: true });
    try {
      const [status, biometricSupported] = await Promise.all([
        api.getVaultStatus(),
        api.isVaultBiometricSupported().catch(() => false),
      ]);
      const encryptionEnabled = status.encryption_enabled ?? true;

      // If vault is initialized but locked, attempt silent unlock via OS keyring
      // before surfacing the password modal to the user. Skipped while the app
      // is manually locked: returning from the lock screen must be a conscious
      // authentication (password/biometric), never a silent keyring hit.
      if (
        encryptionEnabled &&
        status.is_initialized &&
        !status.is_unlocked &&
        !get().isAppLocked
      ) {
        const { useOsKeyring } = useSettingsStore.getState();
        if (useOsKeyring) {
          try {
            const unlocked = await api.unlockVaultKeyring();
            if (unlocked) {
              keyringNeedsRefresh = false;
              set({
                isInitialized: true,
                isUnlocked: true,
                isEncryptionEnabled: true,
                isUnlockPromptOpen: false,
                isLoading: false,
                error: null,
                isBiometricSupported: biometricSupported,
              });
              return;
            }
            keyringNeedsRefresh = true;
          } catch {
            // Keyring unavailable or entry missing — fall through to password modal.
          }
        }
      }

      if (!encryptionEnabled) keyringNeedsRefresh = false;
      set((state) => ({
        isInitialized: encryptionEnabled ? status.is_initialized : true,
        isUnlocked: encryptionEnabled ? status.is_unlocked : true,
        isEncryptionEnabled: encryptionEnabled,
        isAppLocked: encryptionEnabled ? state.isAppLocked : false,
        // A missing vault can only be created through the setup prompt, so
        // force it open even if the user dismissed the prompt earlier.
        isUnlockPromptOpen: encryptionEnabled
          ? !status.is_initialized || state.isUnlockPromptOpen
          : false,
        isLoading: false,
        error: null,
        isBiometricSupported: biometricSupported,
      }));
    } catch (e) {
      set({ isLoading: false, error: String(e) });
    }
  },

  setup: async (password: string) => {
    set({ error: null });
    try {
      await api.setupVault(password);
      set({
        isInitialized: true,
        isUnlocked: true,
        isEncryptionEnabled: true,
        isUnlockPromptOpen: false,
      });
    } catch (e) {
      set({ error: String(e) });
      throw e;
    }
  },

  unlock: async (password: string) => {
    set({ error: null });
    try {
      await api.unlockVault(password);
      set({
        isUnlocked: true,
        isAppLocked: false,
        isUnlockPromptOpen: false,
      });

      // Only refresh the keyring entry if a previous keyring unlock failed
      // (missing/stale), never on every ordinary unlock: rewriting the entry
      // triggers another OS keychain prompt on macOS.
      const { useOsKeyring, useBiometrics } = useSettingsStore.getState();
      if (keyringNeedsRefresh && (useOsKeyring || useBiometrics)) {
        keyringNeedsRefresh = false;
        try {
          await api.saveVaultKeyring();
        } catch {
          // Non-fatal.
        }
      }
    } catch (e) {
      set({ error: String(e) });
      throw e;
    }
  },

  unlockWithBiometric: async () => {
    set({ error: null });
    try {
      const unlocked = await api.unlockVaultBiometric();
      if (unlocked) {
        keyringNeedsRefresh = false;
        set({ isUnlocked: true, isAppLocked: false, isUnlockPromptOpen: false, error: null });
          return true;
      }
      return false;
    } catch (e) {
      set({ error: String(e) });
      throw e;
    }
  },

  disableEncryption: async () => {
    set({ error: null });
    try {
      await api.disableVaultEncryption();
      keyringNeedsRefresh = false;
      set({
        isEncryptionEnabled: false,
        isInitialized: true,
        isUnlocked: true,
        isAppLocked: false,
        isUnlockPromptOpen: false,
      });
    } catch (e) {
      set({ error: String(e) });
      throw e;
    }
  },

  enableEncryption: async (password: string) => {
    set({ error: null });
    try {
      await api.enableVaultEncryption(password);
      keyringNeedsRefresh = false;
      set({
        isEncryptionEnabled: true,
        isInitialized: true,
        isUnlocked: true,
        isAppLocked: false,
        isUnlockPromptOpen: false,
      });
    } catch (e) {
      set({ error: String(e) });
      throw e;
    }
  },

  // Manual lock from the UI buttons: the vault locks immediately and the app
  // returns to normal view. The unlock prompt opens only on demand.
  lock: async () => {
    if (!get().isEncryptionEnabled) return;
    await api.lockVault();
    set({ isUnlocked: false, isUnlockPromptOpen: false });
  },

  // Full app lock (Header padlock): zeroize the vault key AND cover the UI
  // with the AppLockScreen until re-authentication. Deliberately does NOT
  // touch SSH/SFTP/tunnel sessions or terminal buffers — remote tasks keep
  // running while the user is away.
  lockApp: async () => {
    if (!get().isEncryptionEnabled) return;
    await api.lockVault();
    set({ isAppLocked: true, isUnlocked: false, isUnlockPromptOpen: false });
  },

  // System-initiated lock (idle timeout, focus loss): the user is away, so
  // surface the unlock prompt for when they return. Still cancellable in
  // session; secrets stay locked either way.
  autoLock: async () => {
    if (!get().isEncryptionEnabled) return;
    await api.lockVault();
    set({
      isUnlocked: false,
      isUnlockPromptOpen: true,
      isUnlockPromptDismissable: true,
    });
  },

  openUnlockPrompt: () => {
    if (!get().isEncryptionEnabled) return;
    set({ isUnlockPromptOpen: true, isUnlockPromptDismissable: true });
  },
  closeUnlockPrompt: () => set({ isUnlockPromptOpen: false }),
}));
