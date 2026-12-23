import { useEffect, useMemo, useState, useCallback, memo } from "react";
import {
  Braces,
  Plus,
  Play,
  Pencil,
  Trash2,
  Search,
  AlertCircle,
  Loader2,
  CheckCircle2,
  Copy,
  Check,
  Radio,
  Unlink,
  X,
  Tag,
  Lock,
  Eye,
  EyeOff,
  FolderPlus,
  ClipboardPaste,
} from "lucide-react";
import { useTranslation } from "react-i18next";
import { useShallow } from "zustand/react/shallow";
import { RightPanelTabs, RightPanelCloseButton } from "../terminal/RightPanelTabs";
import { useSnippetStore } from "../../stores/useSnippetStore";
import { useSessionStore } from "../../stores/useSessionStore";
import { useConfirmStore } from "../../stores/useConfirmStore";
import { getAllLeafPanes } from "../../lib/layoutTree";
import { buildFolderTree } from "../../lib/folderTree";
import { copyText } from "../../lib/clipboard";
import { Snippet } from "../../lib/api";
import { SnippetFolderBrowser } from "./SnippetFolderBrowser";

export function SnippetSidebar() {
  const { t } = useTranslation();
  const {
    snippets,
    folders,
    selectedFolderId,
    isLoading,
    refresh,
    deleteSnippet,
    openCreateModal,
    openEditModal,
    openCreateFolderModal,
  } = useSnippetStore();

  const {
    tabs,
    rootPane,
    activeTabId,
    activeGroupId,
    broadcastGroupIds,
    toggleGroupBroadcast,
    sendSnippetToTerminals,
  } = useSessionStore(
    useShallow((s) => ({
      tabs: s.tabs,
      rootPane: s.rootPane,
      activeTabId: s.activeTabId,
      activeGroupId: s.activeGroupId,
      broadcastGroupIds: s.broadcastGroupIds,
      toggleGroupBroadcast: s.toggleGroupBroadcast,
      sendSnippetToTerminals: s.sendSnippetToTerminals,
    }))
  );

  const [searchQuery, setSearchQuery] = useState("");
  const [selectedTag, setSelectedTag] = useState<string | null>(null);
  const [runFeedback, setRunFeedback] = useState<{
    id: string;
    message: string;
    ok: boolean;
  } | null>(null);
  const [copiedId, setCopiedId] = useState<string | null>(null);
  const [selectedSnippetId, setSelectedSnippetId] = useState<string | null>(null);
  const [contextMenu, setContextMenu] = useState<{
    x: number;
    y: number;
    type: "snippet" | "background";
    snippet?: Snippet;
  } | null>(null);

  const handleSnippetContextMenu = useCallback((e: React.MouseEvent, snippet: Snippet) => {
    e.preventDefault();
    e.stopPropagation();
    const x = Math.min(e.clientX, window.innerWidth - 220);
    const y = Math.min(e.clientY, window.innerHeight - 250);
    setContextMenu({ x, y, type: "snippet", snippet });
  }, []);

  const handleBackgroundContextMenu = useCallback((e: React.MouseEvent) => {
    e.preventDefault();
    e.stopPropagation();
    const x = Math.min(e.clientX, window.innerWidth - 220);
    const y = Math.min(e.clientY, window.innerHeight - 150);
    setContextMenu({ x, y, type: "background" });
  }, []);

  useEffect(() => {
    if (!contextMenu) return;
    const handleClose = () => setContextMenu(null);
    const handleKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") setContextMenu(null);
    };
    window.addEventListener("pointerdown", handleClose);
    window.addEventListener("keydown", handleKeyDown);
    return () => {
      window.removeEventListener("pointerdown", handleClose);
      window.removeEventListener("keydown", handleKeyDown);
    };
  }, [contextMenu]);

  useEffect(() => {
    if (snippets.length === 0) {
      refresh();
    }
  }, [snippets.length, refresh]);

  // Terminal state evaluation
  const activeTab = tabs.find((t) => t.id === activeTabId);
  const isBroadcast = activeGroupId ? broadcastGroupIds.includes(activeGroupId) : false;

  const leafPanes = rootPane ? getAllLeafPanes(rootPane) : [];
  const connectedLeafTabs = leafPanes
    .map((l) => tabs.find((t) => t.id === l.activeTabId))
    .filter((t) => Boolean(t?.connected));

  const hasConnectedTerminal = Boolean(activeTab?.connected) || connectedLeafTabs.length > 0;
  const isMultiTerminal = connectedLeafTabs.length > 1;

  // Snippets visible at the current folder level. While searching, a folder
  // also searches its whole subtree so matches in subgroups aren't hidden. At
  // the top level only snippets outside any package are listed (packaged ones
  // live inside their package), while search still covers every package.
  const folderTree = useMemo(() => buildFolderTree(folders), [folders]);
  const activeFolder = selectedFolderId ? folderTree.byId.get(selectedFolderId) : undefined;
  const hasSearchQuery = searchQuery.trim().length > 0;
  const scopedSnippets = useMemo(() => {
    if (!selectedFolderId) {
      if (hasSearchQuery) return snippets;
      return snippets.filter((s) => !s.folder_id || !folderTree.byId.has(s.folder_id));
    }
    if (hasSearchQuery) {
      const ids = folderTree.descendantIds(selectedFolderId);
      return snippets.filter((s) => s.folder_id != null && ids.has(s.folder_id));
    }
    return snippets.filter((s) => s.folder_id === selectedFolderId);
  }, [snippets, selectedFolderId, folderTree, hasSearchQuery]);

  // Extract all unique tags (excluding system tag "secret")
  const allTags = useMemo(() => {
    const tagSet = new Set<string>();
    scopedSnippets.forEach((s) =>
      s.tags.forEach((t) => {
        if (t.toLowerCase() !== "secret") tagSet.add(t);
      })
    );
    return Array.from(tagSet).sort();
  }, [scopedSnippets]);

  // Filter snippets by query and selected tag
  const filteredSnippets = useMemo(() => {
    let result = scopedSnippets;
    if (selectedTag) {
      result = result.filter((s) => s.tags.includes(selectedTag));
    }
    const q = searchQuery.trim().toLowerCase();
    if (!q) return result;
    return result.filter(
      (s) =>
        s.title.toLowerCase().includes(q) ||
        s.command.toLowerCase().includes(q) ||
        s.tags.some((t) => t.toLowerCase().includes(q))
    );
  }, [scopedSnippets, searchQuery, selectedTag]);

  // Opened a folder that holds no snippets at all (empty or only subgroups).
  const isEmptyFolder = Boolean(activeFolder) && scopedSnippets.length === 0;
  // Top level with every snippet packaged away and no active search/tag: the
  // package cards above are the content, so no empty-state placeholder is shown.
  const isEmptyRoot =
    !selectedFolderId && scopedSnippets.length === 0 && !hasSearchQuery && !selectedTag;

  // Run execution handler (broadcast to every split terminal in the group)
  const handleExecute = useCallback(
    async (snippet: Snippet, mode: "auto" | "broadcast" | "single") => {
      const res = await sendSnippetToTerminals(snippet.command, mode);
      const feedbackMsg = res.ok
        ? res.count > 1
          ? t("snippets.sidebar.broadcastSuccess", { count: res.count })
          : t("snippets.sidebar.sentSuccess", { target: res.targets[0] || "terminal" })
        : t("snippets.sidebar.sendFailed");

      setRunFeedback({ id: snippet.id, message: feedbackMsg, ok: res.ok });
      setTimeout(() => {
        setRunFeedback((prev) => (prev?.id === snippet.id ? null : prev));
      }, 2000);
    },
    [sendSnippetToTerminals, t]
  );

  const handlePaste = useCallback(
    async (snippet: Snippet) => {
      // Typed into the shell's input line without pressing Enter.
      const res = await sendSnippetToTerminals(snippet.command, "auto", false);
      const feedbackMsg = res.ok
        ? res.count > 1
          ? t("snippets.sidebar.pasteSuccessMulti", { count: res.count })
          : t("snippets.sidebar.pasteSuccess", { target: res.targets[0] || "terminal" })
        : t("snippets.sidebar.sendFailed");

      setRunFeedback({ id: snippet.id, message: feedbackMsg, ok: res.ok });
      setTimeout(() => {
        setRunFeedback((prev) => (prev?.id === snippet.id ? null : prev));
      }, 2000);
    },
    [sendSnippetToTerminals, t]
  );

  const handleCopy = useCallback(async (id: string, text: string) => {
    try {
      await copyText(text);
      setCopiedId(id);
      setTimeout(() => setCopiedId((prev) => (prev === id ? null : prev)), 1800);
    } catch {
      // ignore
    }
  }, []);

  const handleDelete = useCallback(
    (id: string, snippetTitle?: string) => {
      useConfirmStore.getState().confirm({
        title: t("snippets.deleteConfirm.title"),
        message: t("snippets.deleteConfirm.message", {
          title: snippetTitle ? `"${snippetTitle}"` : "this snippet",
        }),
        confirmLabel: t("snippets.deleteConfirm.confirmLabel"),
        isDanger: true,
        onConfirm: async () => {
          await deleteSnippet(id);
        },
      });
    },
    [deleteSnippet, t]
  );

  return (
    <div
      onContextMenu={handleBackgroundContextMenu}
      className="flex h-full w-full min-h-0 flex-col overflow-hidden bg-[var(--canvas)] select-none"
      aria-label="Snippets Sidebar"
    >
      {/* ── Top Header ────────────────────────────────────────────────────── */}
      <div className="flex h-11 shrink-0 items-center justify-between gap-1 border-b border-[var(--border)] px-2">
        <RightPanelTabs />

        <div className="flex shrink-0 items-center gap-0.5">
          <button
            onClick={() => openCreateFolderModal(selectedFolderId ?? undefined)}
            title={t("snippets.folders.newFolderTooltip")}
            className="flex h-7 w-7 items-center justify-center rounded-md text-[var(--text-muted)] hover:bg-[var(--surface-high)] hover:text-[var(--primary)] transition-colors cursor-pointer"
          >
            <FolderPlus size={14} />
          </button>
          <button
            onClick={openCreateModal}
            title={t("snippets.sidebar.createTooltip")}
            className="flex h-7 items-center gap-1 rounded-md px-2 text-xs font-medium text-[var(--primary)] hover:bg-[var(--primary)]/10 transition-colors cursor-pointer"
          >
            <Plus size={14} />
            <span className="text-[11px]">{t("snippets.sidebar.new")}</span>
          </button>
          <RightPanelCloseButton />
        </div>
      </div>

      {/* ── Multi-Terminal Sync Adaptation Status Banner ──────────────────── */}
      <div className="border-b border-[var(--border)] p-2.5 bg-[var(--surface-low)]">
        {!hasConnectedTerminal ? (
          <div className="flex items-start gap-2 rounded-lg border border-[var(--warning)]/30 bg-[var(--warning)]/10 p-2 text-xs text-[var(--warning)]">
            <AlertCircle size={14} className="shrink-0 mt-0.5" />
            <div className="min-w-0">
              <p className="font-semibold text-[11px]">{t("snippets.sidebar.noActiveSession")}</p>
              <p className="text-[10px] text-[var(--warning)]/80 mt-0.5 leading-tight">
                {t("snippets.sidebar.noActiveSessionDesc")}
              </p>
            </div>
          </div>
        ) : isMultiTerminal ? (
          /* Multi-Terminal: Sync vs Non-Sync Adaptation */
          <div
            className={`rounded-lg border p-2 transition-colors ${
              isBroadcast
                ? "border-[var(--primary)]/40 bg-[var(--primary)]/10"
                : "border-[var(--border)] bg-[var(--surface-container)]"
            }`}
          >
            <div className="flex items-center justify-between">
              <div className="flex items-center gap-1.5 font-mono text-[11px]">
                <Radio
                  size={12}
                  className={`shrink-0 ${
                    isBroadcast
                      ? "text-[var(--primary)] animate-pulse"
                      : "text-[var(--text-muted)]"
                  }`}
                />
                <span
                  className={`font-semibold text-[10px] uppercase tracking-wider ${
                    isBroadcast ? "text-[var(--primary)]" : "text-[var(--text-secondary)]"
                  }`}
                >
                  {isBroadcast ? t("snippets.sidebar.syncActive") : t("snippets.sidebar.singleMode")}
                </span>
              </div>

              {/* Quick Sync Toggle Button */}
              <button
                onClick={() => toggleGroupBroadcast(activeGroupId || undefined)}
                title={
                  isBroadcast
                    ? t("snippets.sidebar.syncTurnOffTooltip")
                    : t("snippets.sidebar.syncTurnOnTooltip", { count: connectedLeafTabs.length })
                }
                className={`flex items-center gap-1 rounded px-2 py-0.5 text-[10px] font-mono font-medium transition-colors cursor-pointer ${
                  isBroadcast
                    ? "bg-[var(--primary)] text-black hover:bg-[var(--primary-hover)] shadow-xs"
                    : "border border-[var(--border)] bg-[var(--surface-high)] text-[var(--text-primary)] hover:border-[var(--primary)]/50 hover:text-[var(--primary)]"
                }`}
              >
                {isBroadcast ? (
                  <>
                    <Unlink size={10} />
                    <span>{t("snippets.sidebar.syncOn")}</span>
                  </>
                ) : (
                  <>
                    <Radio size={10} />
                    <span>{t("snippets.sidebar.enableSync")}</span>
                  </>
                )}
              </button>
            </div>

            <p className="text-[10px] text-[var(--text-muted)] mt-1.5 leading-tight">
              {isBroadcast ? (
                <span>
                  {t("snippets.sidebar.syncActiveDesc", { count: connectedLeafTabs.length })}
                </span>
              ) : (
                <span>
                  {t("snippets.sidebar.singleActiveDesc", {
                    target: activeTab?.hostLabel || "Active Pane",
                    count: connectedLeafTabs.length,
                  })}
                </span>
              )}
            </p>
          </div>
        ) : (
          /* Single Active Terminal */
          <div className="flex items-center justify-between rounded-lg border border-[var(--border)] bg-[var(--surface-container)] px-2.5 py-1.5 text-xs font-mono">
            <div className="flex items-center gap-2 min-w-0">
              <span className="h-1.5 w-1.5 rounded-full bg-[var(--primary)] shrink-0" />
              <div className="min-w-0">
                <span className="text-[11px] font-medium text-[var(--text-primary)] truncate block">
                  {activeTab?.hostLabel || "Connected"}
                </span>
                <span className="text-[10px] text-[var(--text-muted)] truncate block">
                  {activeTab?.hostAddress}
                </span>
              </div>
            </div>
            <span className="text-[10px] text-[var(--text-muted)] shrink-0 font-sans">
              {t("snippets.sidebar.singleTermBadge")}
            </span>
          </div>
        )}
      </div>

      {/* ── Search & Tag Filter ───────────────────────────────────────────── */}
      <div className="border-b border-[var(--border)] p-2.5 flex flex-col gap-2">
        <div className="relative">
          <Search size={13} className="absolute left-2.5 top-2 text-[var(--text-muted)]" />
          <input
            type="text"
            value={searchQuery}
            onChange={(e) => setSearchQuery(e.target.value)}
            placeholder={t("snippets.sidebar.searchPlaceholder")}
            className="w-full rounded-md border border-[var(--border)] bg-[var(--surface-container)] pl-8 pr-7 py-1 text-xs text-[var(--text-primary)] placeholder:text-[var(--text-muted)] focus:border-[var(--primary)] focus:outline-none transition-colors"
          />
          {searchQuery && (
            <button
              onClick={() => setSearchQuery("")}
              className="absolute right-2 top-2 text-[var(--text-muted)] hover:text-[var(--text-primary)] cursor-pointer"
            >
              <X size={12} />
            </button>
          )}
        </div>

        {allTags.length > 0 && (
          <div className="flex items-center gap-1 overflow-x-auto pb-0.5 no-scrollbar">
            <button
              onClick={() => setSelectedTag(null)}
              className={`rounded px-1.5 py-0.5 text-[10px] font-medium shrink-0 transition-colors cursor-pointer ${
                selectedTag === null
                  ? "bg-[var(--primary)] text-black"
                  : "bg-[var(--surface-container)] text-[var(--text-muted)] hover:text-[var(--text-primary)]"
              }`}
            >
              {t("snippets.sidebar.allTags")}
            </button>
            {allTags.map((tag) => (
              <button
                key={tag}
                onClick={() => setSelectedTag((prev) => (prev === tag ? null : tag))}
                className={`flex items-center gap-1 rounded px-1.5 py-0.5 text-[10px] font-medium shrink-0 transition-colors cursor-pointer ${
                  selectedTag === tag
                    ? "bg-[var(--primary)] text-black"
                    : "bg-[var(--surface-container)] text-[var(--text-muted)] hover:text-[var(--text-primary)]"
                }`}
              >
                <Tag size={9} />
                <span>{tag}</span>
              </button>
            ))}
          </div>
        )}
      </div>

      {/* ── Snippets List ─────────────────────────────────────────────────── */}
      <div className="flex-1 overflow-y-auto p-2.5 space-y-2">
        <SnippetFolderBrowser compact />
        {isLoading && snippets.length === 0 ? (
          <div className="flex h-32 flex-col items-center justify-center text-xs text-[var(--text-muted)] gap-2">
            <Loader2 size={16} className="animate-spin text-[var(--primary)]" />
            <span>{t("snippets.sidebar.loadingLibrary")}</span>
          </div>
        ) : isEmptyRoot ? null : filteredSnippets.length === 0 ? (
          <div className="flex h-48 flex-col items-center justify-center text-center text-[var(--text-muted)] px-3">
            <Braces size={28} className="mb-2 opacity-30" />
            <p className="text-xs font-semibold text-[var(--text-primary)]">
              {snippets.length === 0
                ? t("snippets.sidebar.noSnippetsTitle")
                : isEmptyFolder
                  ? t("snippets.folders.noSnippetsInFolder")
                  : t("snippets.sidebar.noSnippetsSearchTitle")}
            </p>
            <p className="text-[11px] mt-1 text-[var(--text-muted)]">
              {snippets.length === 0
                ? t("snippets.sidebar.noSnippetsDesc")
                : isEmptyFolder
                  ? t("snippets.folders.emptyFolderDesc", { folder: activeFolder?.name ?? "" })
                  : t("snippets.sidebar.noSnippetsSearchDesc")}
            </p>
            {snippets.length === 0 && (
              <button
                onClick={openCreateModal}
                className="mt-3 flex items-center gap-1 rounded-md bg-[var(--primary)] px-2.5 py-1 text-xs font-semibold text-black hover:bg-[var(--primary-hover)] transition-colors shadow-xs cursor-pointer"
              >
                <Plus size={13} />
                <span>{t("snippets.sidebar.addFirstSnippet")}</span>
              </button>
            )}
          </div>
        ) : (
          filteredSnippets.map((snippet) => (
            <SidebarSnippetRow
              key={snippet.id}
              snippet={snippet}
              hasActiveTerminal={hasConnectedTerminal}
              isMultiTerminal={isMultiTerminal}
              isSyncActive={isBroadcast}
              connectedCount={connectedLeafTabs.length}
              activeHostLabel={activeTab?.hostLabel || "Active"}
              feedback={runFeedback?.id === snippet.id ? runFeedback : null}
              isSelected={selectedSnippetId === snippet.id}
              onSelect={setSelectedSnippetId}
              onExecute={handleExecute}
              onPaste={handlePaste}
              onContextMenu={handleSnippetContextMenu}
            />
          ))
        )}
      </div>

      {/* Right-Click Context Menu */}
      {contextMenu && (
        <div
          className="fixed z-50 min-w-[200px] rounded-xl border border-[var(--border)] bg-[var(--surface-low)] p-1.5 text-xs text-[var(--text-primary)] shadow-2xl select-none animate-in fade-in zoom-in-95 duration-100"
          style={{ left: `${contextMenu.x}px`, top: `${contextMenu.y}px` }}
          onPointerDown={(e) => e.stopPropagation()}
        >
          {contextMenu.type === "snippet" && contextMenu.snippet ? (
            (() => {
              const snippet = contextMenu.snippet;
              const close = () => setContextMenu(null);
              return (
                <>
                  {/* Run in the current terminal (or all, when sync is on) */}
                  <button
                    role="menuitem"
                    onClick={() => {
                      handleExecute(snippet, "auto");
                      close();
                    }}
                    disabled={!hasConnectedTerminal}
                    title={
                      hasConnectedTerminal
                        ? undefined
                        : t("snippets.sidebar.connectSessionPrompt")
                    }
                    className={`${MENU_ITEM} hover:bg-[var(--primary)] hover:text-[var(--on-primary)] disabled:opacity-40 disabled:pointer-events-none`}
                  >
                    <Play size={13} />
                    <span>
                      {isMultiTerminal && isBroadcast
                        ? t("snippets.sidebar.runOnAll", { count: connectedLeafTabs.length })
                        : t("snippets.sidebar.runInTerminal")}
                    </span>
                  </button>

                  {/* Edit */}
                  <button
                    role="menuitem"
                    onClick={() => {
                      openEditModal(snippet);
                      close();
                    }}
                    className={MENU_ITEM}
                  >
                    <Pencil size={13} />
                    <span>{t("snippets.modal.titleEdit")}</span>
                  </button>

                  {/* Run in All Tabs */}
                  <button
                    role="menuitem"
                    onClick={() => {
                      handleExecute(snippet, "broadcast");
                      close();
                    }}
                    disabled={!hasConnectedTerminal || !isMultiTerminal}
                    title={
                      !hasConnectedTerminal
                        ? t("snippets.sidebar.connectSessionPrompt")
                        : !isMultiTerminal
                          ? t("snippets.sidebar.runInAllTabsHint")
                          : t("snippets.sidebar.broadcastToAllTooltip", { count: connectedLeafTabs.length })
                    }
                    className={`${MENU_ITEM} disabled:opacity-40 disabled:pointer-events-none`}
                  >
                    <Radio size={13} />
                    <span>{t("snippets.sidebar.runInAllTabs")}</span>
                  </button>

                  {/* Paste (typed into the input line without pressing Enter) */}
                  <button
                    role="menuitem"
                    onClick={() => {
                      handlePaste(snippet);
                      close();
                    }}
                    disabled={!hasConnectedTerminal}
                    title={
                      hasConnectedTerminal
                        ? t("snippets.sidebar.pasteTooltip")
                        : t("snippets.sidebar.connectSessionPrompt")
                    }
                    className={`${MENU_ITEM} disabled:opacity-40 disabled:pointer-events-none`}
                  >
                    <ClipboardPaste size={13} />
                    <span>{t("snippets.sidebar.paste")}</span>
                  </button>

                  {/* Copy */}
                  <button
                    role="menuitem"
                    onClick={() => {
                      handleCopy(snippet.id, snippet.command);
                      close();
                    }}
                    className={MENU_ITEM}
                  >
                    {copiedId === snippet.id ? (
                      <Check size={13} className="text-[var(--success)]" />
                    ) : (
                      <Copy size={13} />
                    )}
                    <span>
                      {copiedId === snippet.id ? t("snippets.sidebar.copiedToast") : t("snippets.copy")}
                    </span>
                  </button>

                  <div className="my-1 h-[1px] bg-[var(--border)]" />

                  {/* Delete */}
                  <button
                    role="menuitem"
                    onClick={() => {
                      handleDelete(snippet.id, snippet.title);
                      close();
                    }}
                    className={`${MENU_ITEM} text-[var(--danger)] hover:bg-[var(--danger)]/20 hover:text-[var(--danger)]`}
                  >
                    <Trash2 size={13} />
                    <span>{t("snippets.deleteConfirm.confirmLabel")}</span>
                  </button>
                </>
              );
            })()
          ) : (
            <button
              role="menuitem"
              onClick={() => {
                openCreateModal();
                setContextMenu(null);
              }}
              className={`${MENU_ITEM} hover:bg-[var(--primary)] hover:text-[var(--on-primary)]`}
            >
              <Plus size={13} />
              <span>{t("snippets.newSnippet")}</span>
            </button>
          )}
        </div>
      )}
    </div>
  );
}

// ══════════════════════════════════════════════════════════════════════════════
// MENU + ROW SHARED STYLES
// ══════════════════════════════════════════════════════════════════════════════

const MENU_ITEM =
  "flex w-full items-center gap-2 rounded-lg px-2.5 py-1.5 text-left text-[var(--text-primary)] transition-colors cursor-pointer hover:bg-[var(--surface-high)]";

// ══════════════════════════════════════════════════════════════════════════════
// MEMOIZED SIDEBAR SNIPPET ROW
// ══════════════════════════════════════════════════════════════════════════════

interface SidebarSnippetRowProps {
  snippet: Snippet;
  hasActiveTerminal: boolean;
  isMultiTerminal: boolean;
  isSyncActive: boolean;
  connectedCount: number;
  activeHostLabel: string;
  feedback: { message: string; ok: boolean } | null;
  isSelected: boolean;
  onSelect: (id: string) => void;
  onExecute: (snippet: Snippet, mode: "auto" | "broadcast" | "single") => void;
  onPaste: (snippet: Snippet) => void;
  onContextMenu?: (e: React.MouseEvent, snippet: Snippet) => void;
}

/**
 * Termius-style snippet row: `{}` icon + title on the first line, a single
 * muted monospace line of the command below it, Run/Paste buttons on hover,
 * and the full action menu on right-click. Single click selects the row,
 * double click runs it.
 */
const SidebarSnippetRow = memo(function SidebarSnippetRow({
  snippet,
  hasActiveTerminal,
  isMultiTerminal,
  isSyncActive,
  connectedCount,
  activeHostLabel,
  feedback,
  isSelected,
  onSelect,
  onExecute,
  onPaste,
  onContextMenu,
}: SidebarSnippetRowProps) {
  const { t } = useTranslation();
  const isSecret = snippet.tags.some((tag) => tag.toLowerCase() === "secret");
  const displayTags = snippet.tags.filter((tag) => tag.toLowerCase() !== "secret");
  const [isRevealed, setIsRevealed] = useState(false);
  const willBroadcast = isMultiTerminal && isSyncActive;
  // One-line preview: the first non-empty line of the command.
  const preview = snippet.command.split("\n").map((l) => l.trim()).find(Boolean) ?? "";
  const isMasked = isSecret && !isRevealed;

  return (
    <div
      onClick={() => onSelect(snippet.id)}
      onDoubleClick={() => {
        if (hasActiveTerminal) onExecute(snippet, "auto");
      }}
      onContextMenu={(e) => onContextMenu?.(e, snippet)}
      className={`group/item flex cursor-pointer flex-col gap-1.5 rounded-lg border bg-[var(--surface-container)] px-2.5 py-2 shadow-xs transition-all ${
        isSelected
          ? "border-[var(--primary)]/50 bg-[var(--surface-high)]/40"
          : "border-[var(--border)] hover:border-[var(--border-subtle)]"
      }`}
    >
      {/* Header: snippet glyph, title, secret badge, hover actions */}
      <div className="flex min-w-0 items-center gap-1.5">
        <div className="flex h-6 w-6 shrink-0 items-center justify-center rounded-md bg-[var(--primary)]/10 text-[var(--primary)]">
          <Braces size={12} />
        </div>
        <h4
          className="min-w-0 flex-1 truncate text-xs font-semibold text-[var(--text-primary)]"
          title={snippet.title}
        >
          {snippet.title}
        </h4>
        {isSecret && (
          <span
            title={t("snippets.sidebar.secretBadgeTooltip")}
            className="flex shrink-0 items-center gap-1 rounded border border-[var(--warning)]/30 bg-[var(--warning)]/15 px-1.5 py-0.2 font-mono text-[9px] font-semibold text-[var(--warning)]"
          >
            <Lock size={9} />
            <span>{t("snippets.sidebar.secretBadge")}</span>
          </span>
        )}

        {/* Hover actions (kept in layout so the title truncates without shifting) */}
        <div className="flex shrink-0 items-center gap-0.5 opacity-0 transition-opacity group-hover/item:opacity-100 focus-within:opacity-100">
          {isSecret && (
            <button
              onClick={(e) => {
                e.stopPropagation();
                setIsRevealed((prev) => !prev);
              }}
              title={
                isRevealed
                  ? t("snippets.sidebar.hideSecretTooltip")
                  : t("snippets.sidebar.revealSecretTooltip")
              }
              className={`flex h-6 w-6 items-center justify-center rounded-md transition-colors cursor-pointer ${
                isRevealed
                  ? "bg-[var(--warning)]/15 text-[var(--warning)]"
                  : "text-[var(--text-muted)] hover:bg-[var(--surface-high)] hover:text-[var(--text-primary)]"
              }`}
            >
              {isRevealed ? <EyeOff size={11} /> : <Eye size={11} />}
            </button>
          )}
          <button
            onClick={(e) => {
              e.stopPropagation();
              onExecute(snippet, "auto");
            }}
            disabled={!hasActiveTerminal}
            title={
              !hasActiveTerminal
                ? t("snippets.sidebar.connectSessionPrompt")
                : willBroadcast
                  ? t("snippets.sidebar.broadcastToAllTooltip", { count: connectedCount })
                  : t("snippets.sidebar.runInActive", { target: activeHostLabel })
            }
            className={`flex h-6 w-6 items-center justify-center rounded-md border transition-colors cursor-pointer disabled:opacity-40 disabled:cursor-not-allowed ${
              willBroadcast
                ? "border-[var(--primary)] bg-[var(--primary)] text-[var(--on-primary)] hover:bg-[var(--primary-hover)]"
                : "border-[var(--border)] bg-[var(--surface-high)] text-[var(--primary)] hover:border-[var(--primary)] hover:bg-[var(--primary)] hover:text-[var(--on-primary)]"
            }`}
          >
            {willBroadcast ? <Radio size={11} className="animate-pulse" /> : <Play size={11} />}
          </button>
          <button
            onClick={(e) => {
              e.stopPropagation();
              onPaste(snippet);
            }}
            disabled={!hasActiveTerminal}
            title={
              hasActiveTerminal
                ? t("snippets.sidebar.pasteTooltip")
                : t("snippets.sidebar.connectSessionPrompt")
            }
            className="flex h-6 w-6 items-center justify-center rounded-md border border-[var(--border)] bg-[var(--surface-high)] text-[var(--text-muted)] transition-colors hover:bg-[var(--surface-highest)] hover:text-[var(--text-primary)] cursor-pointer disabled:opacity-40 disabled:cursor-not-allowed"
          >
            <ClipboardPaste size={12} />
          </button>
        </div>
      </div>

      {/* Command preview — project code-block styling, single line */}
      <div
        className="truncate rounded-md border border-[var(--border)] bg-[var(--canvas)] px-2 py-1 font-mono text-[10px] leading-4 text-[var(--text-muted)]"
        title={isMasked ? undefined : snippet.command}
      >
        {isMasked ? (
          <span className="tracking-widest select-none">••••••••••••••••••</span>
        ) : (
          <span className="select-text">{preview || snippet.command}</span>
        )}
      </div>

      {/* Tags (secret is already shown as the badge above) */}
      {displayTags.length > 0 && (
        <div className="flex flex-wrap gap-1">
          {displayTags.map((tag) => (
            <span
              key={tag}
              className="rounded bg-[var(--surface-high)] px-1.5 py-0.2 font-mono text-[9px] text-[var(--text-muted)]"
            >
              #{tag}
            </span>
          ))}
        </div>
      )}

      {/* Run / paste result, shown briefly in the row */}
      {feedback && (
        <div
          className={`flex items-center gap-1.5 rounded border px-2 py-1 font-mono text-[10px] font-semibold animate-in fade-in duration-150 ${
            feedback.ok
              ? "border-[var(--success)]/30 bg-[var(--success)]/15 text-[var(--success)]"
              : "border-[var(--danger)]/30 bg-[var(--danger)]/15 text-[var(--danger)]"
          }`}
        >
          {feedback.ok ? (
            <CheckCircle2 size={11} className="shrink-0" />
          ) : (
            <AlertCircle size={11} className="shrink-0" />
          )}
          <span className="truncate">{feedback.message}</span>
        </div>
      )}
    </div>
  );
});

