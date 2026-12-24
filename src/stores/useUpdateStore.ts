import { create } from "zustand";
import { getVersion } from "@tauri-apps/api/app";
import { api } from "../lib/api";

interface UpdateState {
  currentVersion: string;
  latestVersion: string | null;
  hasUpdate: boolean;
  releaseUrl: string;
  releaseNotes: string | null;
  isChecking: boolean;
  lastChecked: number | null;
  error: string | null;
  /** This copy of the app can download and install updates itself. */
  canInstall: boolean;
  installPhase: "idle" | "downloading" | "ready" | "installing";
  /** Percent, or null while the size is unknown. */
  downloadPercent: number | null;
  installError: string | null;
  init: () => Promise<void>;
  checkForUpdates: (manual?: boolean) => Promise<boolean>;
  downloadUpdate: () => Promise<void>;
  /** Installs the downloaded update and restarts the app. */
  installUpdate: () => Promise<void>;
}

const RELEASES_LATEST_API = "https://api.github.com/repos/irorikon/termimus-ssh/releases/latest";
const RELEASES_TAGS_API = "https://api.github.com/repos/irorikon/termimus-ssh/tags";
/** Fail a check that hangs instead of leaving the button stuck on "Checking...". */
const CHECK_TIMEOUT_MS = 10_000;
/** Keep "Checking..." on screen for at least this long, so a click always gets visible feedback even when the answer is instant. */
const MIN_CHECKING_MS = 600;

function parseSemver(v: string): number[] {
  return v.replace(/^v/, "").split(".").map((n) => parseInt(n, 10) || 0);
}

export function isNewerVersion(latest: string, current: string): boolean {
  const l = parseSemver(latest);
  const c = parseSemver(current);
  for (let i = 0; i < Math.max(l.length, c.length); i++) {
    const lPart = l[i] ?? 0;
    const cPart = c[i] ?? 0;
    if (lPart > cPart) return true;
    if (lPart < cPart) return false;
  }
  return false;
}

export const useUpdateStore = create<UpdateState>((set, get) => ({
  currentVersion: "0.11.0",
  latestVersion: null,
  hasUpdate: false,
  releaseUrl: "https://github.com/irorikon/termimus-ssh/releases",
  releaseNotes: null,
  isChecking: false,
  lastChecked: null,
  error: null,
  canInstall: false,
  installPhase: "idle",
  downloadPercent: null,
  installError: null,

  init: async () => {
    api
      .updateSupported()
      .then((canInstall) => set({ canInstall }))
      .catch(() => {}); // Outside Tauri: keep the browser download
    try {
      const ver = await getVersion();
      if (ver) {
        set({ currentVersion: ver });
      }
    } catch {
      // Running outside Tauri or preview; keep the default version
    }

    // Auto-check on launch (fire & forget)
    get().checkForUpdates(false);
  },

  checkForUpdates: async (manual = false) => {
    // Prevent spamming check within 5 minutes unless manual
    const { lastChecked, isChecking, currentVersion } = get();
    const now = Date.now();
    if (!manual && lastChecked && now - lastChecked < 5 * 60 * 1000) {
      return get().hasUpdate;
    }

    if (isChecking) return get().hasUpdate;

    set({ isChecking: true, error: null });
    const startedAt = now;

    // Stops a hanging request (blocked network, no answer) and guarantees the
    // "Checking..." state stays visible long enough to notice.
    const controller = new AbortController();
    const timeout = setTimeout(() => controller.abort(), CHECK_TIMEOUT_MS);
    const finish = async (patch: Partial<UpdateState>) => {
      clearTimeout(timeout);
      const remaining = MIN_CHECKING_MS - (Date.now() - startedAt);
      if (remaining > 0) {
        await new Promise((resolve) => setTimeout(resolve, remaining));
      }
      set({ ...patch, isChecking: false, lastChecked: Date.now() });
    };

    try {
      let latestTag: string | null = null;
      let targetUrl = "https://github.com/irorikon/termimus-ssh/releases";
      let notes: string | null = null;
      const headers = { Accept: "application/vnd.github.v3+json" };

      // 1. Try GitHub Releases API first
      try {
        const releaseRes = await fetch(RELEASES_LATEST_API, { headers, signal: controller.signal });
        if (releaseRes.ok) {
          const data = await releaseRes.json();
          if (data && data.tag_name) {
            latestTag = data.tag_name;
            targetUrl = data.html_url || targetUrl;
            notes = data.body || null;
          }
        }
      } catch {
        // Ignore and fallback to tags
      }

      // 2. If no release found, fallback to GitHub Tags API
      if (!latestTag) {
        const tagsRes = await fetch(RELEASES_TAGS_API, { headers, signal: controller.signal });
        if (tagsRes.ok) {
          const tags = await tagsRes.json();
          if (Array.isArray(tags) && tags.length > 0 && tags[0]?.name) {
            latestTag = tags[0].name;
          }
        }
      }

      if (!latestTag) {
        await finish({ error: "Could not retrieve latest version information." });
        return false;
      }

      const cleanLatest = latestTag.replace(/^v/, "");
      const cleanCurrent = currentVersion.replace(/^v/, "");
      const hasUpdate = isNewerVersion(cleanLatest, cleanCurrent);

      await finish({
        latestVersion: cleanLatest,
        hasUpdate,
        releaseUrl: targetUrl,
        releaseNotes: notes,
        error: null,
      });

      return hasUpdate;
    } catch (err) {
      console.warn("Update check failed:", err);
      await finish({ error: "Failed to connect to update server." });
      return false;
    }
  },

  downloadUpdate: async () => {
    if (get().installPhase !== "idle") return;
    set({ installPhase: "downloading", downloadPercent: null, installError: null });
    try {
      const version = await api.updateDownload(({ downloaded, total }) => {
        if (total) set({ downloadPercent: Math.min(100, Math.floor((downloaded / total) * 100)) });
      });
      set({ installPhase: "ready", latestVersion: version });
    } catch (err) {
      set({ installPhase: "idle", installError: String(err) });
    }
  },

  installUpdate: async () => {
    if (get().installPhase !== "ready") return;
    set({ installPhase: "installing", installError: null });
    try {
      // On success the app restarts; false means the user cancelled.
      if (!(await api.updateInstall())) set({ installPhase: "ready" });
    } catch (err) {
      set({ installPhase: "ready", installError: String(err) });
    }
  },
}));
