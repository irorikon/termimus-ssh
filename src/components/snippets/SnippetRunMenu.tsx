import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { Terminal, Server, Search } from "lucide-react";
import { useTranslation } from "react-i18next";
import { useShallow } from "zustand/react/shallow";
import { useSessionStore } from "../../stores/useSessionStore";
import { useHostStore } from "../../stores/useHostStore";
import { useVaultStore } from "../../stores/useVaultStore";
import { Host } from "../../lib/api";

/** Viewport-space rectangle the popover is anchored to (a button or a cursor). */
export interface RunAnchor {
  left: number;
  right: number;
  top: number;
  bottom: number;
}

/** Builds an anchor from a click event on the element the menu should stick to. */
export function anchorFromEvent(e: React.MouseEvent): RunAnchor {
  const rect = (e.currentTarget as HTMLElement).getBoundingClientRect();
  return { left: rect.left, right: rect.right, top: rect.top, bottom: rect.bottom };
}

export type HostRunResult = "sent" | "connect_failed" | "send_failed" | "locked";

/** Resolves once the session is connected, errors out, disappears, or times out. */
function waitForSessionConnected(sessionId: string, timeoutMs = 25000): Promise<boolean> {
  return new Promise((resolve) => {
    let settled = false;
    let unsubscribe = () => {};
    let timer: ReturnType<typeof setTimeout> | undefined;

    const finish = (ok: boolean) => {
      if (settled) return;
      settled = true;
      if (timer) clearTimeout(timer);
      unsubscribe();
      resolve(ok);
    };

    const check = (state: ReturnType<typeof useSessionStore.getState>) => {
      const tab = state.tabs.find((t) => t.id === sessionId);
      if (!tab) return finish(false);
      if (tab.connected) return finish(true);
      if (tab.error) return finish(false);
    };

    unsubscribe = useSessionStore.subscribe(check);
    timer = setTimeout(() => finish(false), timeoutMs);
    check(useSessionStore.getState());
  });
}

/**
 * Runs a snippet in a chosen target: either an already-connected terminal
 * session, or a saved host (which is connected first, reusing an existing
 * session for that host when there is one).
 */
export function useSnippetRunner() {
  const runInSession = useCallback(async (sessionId: string, command: string) => {
    return useSessionStore.getState().writeCommandToSession(sessionId, command, true);
  }, []);

  const runOnHost = useCallback(async (host: Host, command: string): Promise<HostRunResult> => {
    if (!useVaultStore.getState().isUnlocked) {
      useVaultStore.getState().openUnlockPrompt();
      return "locked";
    }

    // Reuse a session already connected to the same host instead of opening
    // a duplicate tab.
    const state = useSessionStore.getState();
    const existing = state.tabs.find((t) => t.hostId === host.id && t.connected);
    if (existing) {
      const ok = await state.writeCommandToSession(existing.id, command, true);
      return ok ? "sent" : "send_failed";
    }

    const sessionId = await state.openSession(host);
    const connected = await waitForSessionConnected(sessionId);
    if (!connected) return "connect_failed";
    const ok = await useSessionStore.getState().writeCommandToSession(sessionId, command, true);
    return ok ? "sent" : "send_failed";
  }, []);

  return { runInSession, runOnHost };
}

interface SnippetRunMenuProps {
  anchor: RunAnchor;
  onPickSession: (sessionId: string) => void;
  onPickHost: (host: Host) => void;
  onClose: () => void;
}

const MENU_WIDTH = 280;
const MENU_MAX_HEIGHT = 340;

const MENU_ITEM =
  "flex w-full items-center gap-2 rounded-lg px-2.5 py-1.5 text-left transition-colors cursor-pointer";
const SECTION_LABEL =
  "px-2 pb-1 pt-1.5 text-[10px] font-semibold uppercase tracking-wide text-[var(--text-muted)]";

/**
 * "Where should this snippet run?" popover. Lists the connected terminal
 * sessions first; below them the saved hosts, so a snippet can also be run by
 * connecting to a host when nothing is open yet.
 */
export function SnippetRunMenu({ anchor, onPickSession, onPickHost, onClose }: SnippetRunMenuProps) {
  const { t } = useTranslation();
  const connectedTabs = useSessionStore(
    useShallow((s) => s.tabs.filter((tab) => tab.connected))
  );
  const hosts = useHostStore((s) => s.hosts);
  const refreshHosts = useHostStore((s) => s.refresh);
  const [query, setQuery] = useState("");
  const menuRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (hosts.length === 0) refreshHosts();
  }, [hosts.length, refreshHosts]);

  useEffect(() => {
    function handlePointerDown(e: MouseEvent) {
      if (menuRef.current && !menuRef.current.contains(e.target as Node)) onClose();
    }
    function handleKeyDown(e: KeyboardEvent) {
      if (e.key === "Escape") onClose();
    }
    window.addEventListener("pointerdown", handlePointerDown);
    window.addEventListener("keydown", handleKeyDown);
    return () => {
      window.removeEventListener("pointerdown", handlePointerDown);
      window.removeEventListener("keydown", handleKeyDown);
    };
  }, [onClose]);

  // Most recently used hosts first, like the host list.
  const sortedHosts = useMemo(
    () =>
      [...hosts].sort((a, b) => {
        const timeA = a.last_connected_at || a.created_at || a.updated_at;
        const timeB = b.last_connected_at || b.created_at || b.updated_at;
        return new Date(timeB).getTime() - new Date(timeA).getTime();
      }),
    [hosts]
  );

  const q = query.trim().toLowerCase();
  const filteredHosts = useMemo(() => {
    if (!q) return sortedHosts;
    return sortedHosts.filter(
      (h) =>
        h.label.toLowerCase().includes(q) ||
        h.address.toLowerCase().includes(q) ||
        h.username.toLowerCase().includes(q) ||
        h.tags.some((tag) => tag.toLowerCase().includes(q))
    );
  }, [sortedHosts, q]);

  const viewportW = window.innerWidth;
  const viewportH = window.innerHeight;
  const left = Math.max(8, Math.min(anchor.right - MENU_WIDTH, viewportW - MENU_WIDTH - 8));
  const spaceBelow = viewportH - anchor.bottom - 8;
  const spaceAbove = anchor.top - 8;
  const openAbove = spaceBelow < 220 && spaceAbove > spaceBelow;
  const style: React.CSSProperties = openAbove
    ? {
        left,
        bottom: viewportH - anchor.top + 6,
        maxHeight: Math.min(MENU_MAX_HEIGHT, Math.max(160, spaceAbove - 6)),
      }
    : {
        left,
        top: anchor.bottom + 6,
        maxHeight: Math.min(MENU_MAX_HEIGHT, Math.max(160, spaceBelow - 6)),
      };

  return createPortal(
    <div
      ref={menuRef}
      role="menu"
      aria-label={t("snippets.runPicker.title")}
      style={style}
      className="fixed z-[9999] flex w-[280px] flex-col overflow-hidden rounded-xl border border-[var(--border)] bg-[var(--surface-low)] p-1.5 text-xs text-[var(--text-primary)] shadow-2xl select-none animate-in fade-in zoom-in-95 duration-75"
    >
      <div className="min-h-0 flex-1 overflow-y-auto">
        <div className={SECTION_LABEL}>{t("snippets.runPicker.sessions")}</div>
        {connectedTabs.length === 0 ? (
          <p className="px-2.5 pb-1.5 text-[11px] leading-snug text-[var(--text-muted)]">
            {t("snippets.runPicker.noSessions")}
          </p>
        ) : (
          connectedTabs.map((tab) => (
            <button
              key={tab.id}
              type="button"
              role="menuitem"
              onClick={() => onPickSession(tab.id)}
              title={t("snippets.runPicker.runInSession", { target: tab.hostLabel })}
              className={`${MENU_ITEM} hover:bg-[var(--surface-high)]`}
            >
              <Terminal size={13} className="shrink-0 text-[var(--primary)]" />
              <span className="min-w-0 flex-1 truncate font-medium">{tab.hostLabel}</span>
              <span className="max-w-[45%] shrink-0 truncate font-mono text-[10px] text-[var(--text-muted)]">
                {tab.hostAddress}
              </span>
            </button>
          ))
        )}

        <div className="my-1 h-[1px] bg-[var(--border)]" />

        <div className={SECTION_LABEL}>{t("snippets.runPicker.hosts")}</div>
        {hosts.length > 5 && (
          <div className="relative mb-1 px-0.5">
            <Search
              size={12}
              className="pointer-events-none absolute left-2.5 top-1/2 -translate-y-1/2 text-[var(--text-muted)]"
            />
            <input
              type="text"
              autoFocus
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              placeholder={t("snippets.runPicker.searchHosts")}
              aria-label={t("snippets.runPicker.searchHosts")}
              className="w-full rounded-lg border border-[var(--border)] bg-[var(--surface-container)] py-1.5 pl-7 pr-2 text-xs text-[var(--text-primary)] placeholder:text-[var(--text-muted)] focus:border-[var(--primary)] focus:outline-none"
            />
          </div>
        )}
        {hosts.length === 0 ? (
          <p className="px-2.5 pb-1.5 text-[11px] text-[var(--text-muted)]">
            {t("snippets.runPicker.noHosts")}
          </p>
        ) : filteredHosts.length === 0 ? (
          <p className="px-2.5 pb-1.5 text-[11px] text-[var(--text-muted)]">
            {t("snippets.runPicker.noHostMatch", { query: query.trim() })}
          </p>
        ) : (
          filteredHosts.map((host) => (
            <button
              key={host.id}
              type="button"
              role="menuitem"
              onClick={() => onPickHost(host)}
              title={t("snippets.runPicker.runOnHost", { host: host.label })}
              className={`${MENU_ITEM} hover:bg-[var(--surface-high)]`}
            >
              <Server size={13} className="shrink-0 text-[var(--text-muted)]" />
              <span className="min-w-0 flex-1 truncate font-medium">{host.label}</span>
              <span className="max-w-[45%] shrink-0 truncate font-mono text-[10px] text-[var(--text-muted)]">
                {host.username}@{host.address}
              </span>
            </button>
          ))
        )}
      </div>
    </div>,
    document.body
  );
}
