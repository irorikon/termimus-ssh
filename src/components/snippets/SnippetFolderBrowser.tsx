import { useMemo } from "react";
import { ArrowLeft, ChevronRight, Folder as FolderIcon, Pencil, Trash2 } from "lucide-react";
import { useTranslation } from "react-i18next";
import { useShallow } from "zustand/react/shallow";
import { useSnippetStore } from "../../stores/useSnippetStore";
import { useConfirmStore } from "../../stores/useConfirmStore";
import { buildFolderTree, countItemsRecursive } from "../../lib/folderTree";
import type { Folder as FolderRow } from "../../lib/api";

interface Props {
  /** Dense layout for the narrow right-panel sidebar. */
  compact?: boolean;
}

/**
 * Folder navigation for snippets, mirroring the host group browser: shows the
 * folders of the current level and a breadcrumb once a folder is opened.
 */
export function SnippetFolderBrowser({ compact = false }: Props) {
  const { t } = useTranslation();
  const { folders, snippets, selectedFolderId, setSelectedFolderId, openEditFolderModal, deleteFolder } =
    useSnippetStore(
      useShallow((s) => ({
        folders: s.folders,
        snippets: s.snippets,
        selectedFolderId: s.selectedFolderId,
        setSelectedFolderId: s.setSelectedFolderId,
        openEditFolderModal: s.openEditFolderModal,
        deleteFolder: s.deleteFolder,
      }))
    );

  const tree = useMemo(() => buildFolderTree(folders), [folders]);
  const counts = useMemo(() => countItemsRecursive(tree, snippets), [tree, snippets]);
  const visible = useMemo(() => tree.childrenOf(selectedFolderId), [tree, selectedFolderId]);
  const activeFolder = selectedFolderId ? tree.byId.get(selectedFolderId) ?? null : null;
  const breadcrumb = useMemo(
    () => (selectedFolderId ? tree.pathOf(selectedFolderId) : []),
    [tree, selectedFolderId]
  );

  // Nothing to show until the first folder exists (the header button creates it).
  if (!activeFolder && visible.length === 0) return null;

  const handleDelete = (e: React.MouseEvent, folder: FolderRow) => {
    e.stopPropagation();
    const parentId = tree.parentOf(folder.id);
    useConfirmStore.getState().confirm({
      title: t("snippets.folderModal.deleteTitle"),
      message: t("snippets.folderModal.deleteMsg", { name: folder.name }),
      confirmLabel: t("snippets.folderModal.deleteTitle"),
      isDanger: true,
      onConfirm: async () => {
        // Deleting moves its snippets/subfolders up, so show the parent.
        const wasOpen = useSnippetStore.getState().selectedFolderId === folder.id;
        await deleteFolder(folder.id);
        if (wasOpen) setSelectedFolderId(parentId);
      },
    });
  };

  const iconButton =
    "rounded p-1 text-[var(--text-muted)] hover:bg-[var(--surface-highest)] hover:text-[var(--text-primary)] cursor-pointer";
  const cardIconButton =
    "flex h-6 w-6 items-center justify-center rounded-md text-[var(--text-muted)] hover:bg-[var(--surface-high)] hover:text-[var(--text-primary)] cursor-pointer";

  return (
    <div className={compact ? "mb-2.5 space-y-1.5" : "mb-4 space-y-3"}>
      {activeFolder && (
        <div
          className={`flex items-center justify-between gap-1.5 border-b border-[var(--border)] ${
            compact ? "pb-1.5" : "pb-3"
          }`}
        >
          <div className="flex min-w-0 items-center gap-1.5">
            <button
              onClick={() => setSelectedFolderId(tree.parentOf(activeFolder.id))}
              title={t("snippets.folders.backToTop")}
              className={
                compact
                  ? "flex h-6 w-6 shrink-0 items-center justify-center rounded border border-[var(--border)] bg-[var(--surface-container)] text-[var(--text-secondary)] hover:bg-[var(--surface-high)] hover:text-[var(--text-primary)] cursor-pointer"
                  : "flex h-7 w-7 shrink-0 items-center justify-center rounded-lg border border-[var(--border)] bg-[var(--surface-container)] text-[var(--text-secondary)] transition-colors hover:bg-[var(--surface-high)] hover:text-[var(--text-primary)] cursor-pointer"
              }
            >
              <ArrowLeft size={compact ? 12 : 13} />
            </button>
            <nav className="flex min-w-0 items-center gap-1.5" aria-label={t("snippets.title")}>
              <button
                onClick={() => setSelectedFolderId(null)}
                className={`shrink-0 font-medium text-[var(--text-secondary)] transition-colors hover:text-[var(--primary)] cursor-pointer ${
                  compact ? "text-[11px]" : "text-xs"
                }`}
              >
                {t("snippets.folders.allSnippets")}
              </button>
              {breadcrumb.map((f, i) => {
                const isLast = i === breadcrumb.length - 1;
                if (compact) {
                  return (
                    <div key={f.id} className="flex min-w-0 items-center gap-1">
                      <ChevronRight size={12} className="shrink-0 text-[var(--text-muted)]" />
                      <span
                        className={`truncate text-[11px] ${
                          isLast
                            ? "font-semibold text-[var(--text-primary)]"
                            : "text-[var(--text-secondary)]"
                        }`}
                      >
                        {f.name}
                      </span>
                    </div>
                  );
                }
                return (
                  <div
                    key={f.id}
                    className={`flex items-center gap-1.5 ${isLast ? "min-w-0" : "shrink-0"}`}
                  >
                    <ChevronRight size={13} className="shrink-0 text-[var(--text-muted)]" />
                    {isLast ? (
                      <div className="flex min-w-0 items-center gap-2">
                        <div className="flex h-7 w-7 shrink-0 items-center justify-center rounded-lg bg-[var(--primary)]/15 text-[var(--primary)]">
                          <FolderIcon size={14} />
                        </div>
                        <h2 className="truncate text-sm font-semibold text-[var(--text-primary)]">
                          {f.name}
                        </h2>
                      </div>
                    ) : (
                      <button
                        onClick={() => setSelectedFolderId(f.id)}
                        className="max-w-[10rem] truncate text-xs font-medium text-[var(--text-secondary)] transition-colors hover:text-[var(--primary)] cursor-pointer"
                      >
                        {f.name}
                      </button>
                    )}
                  </div>
                );
              })}
              <span
                className={
                  compact
                    ? "shrink-0 rounded bg-[var(--surface-container)] px-1.5 py-0.5 font-mono text-[10px] text-[var(--text-muted)]"
                    : "ml-1 shrink-0 rounded-md border border-[var(--border)] bg-[var(--surface-container)] px-2 py-0.5 font-mono text-xs text-[var(--text-muted)]"
                }
              >
                {t("snippets.folders.snippetCount", { count: counts.get(activeFolder.id) ?? 0 })}
              </span>
            </nav>
          </div>
          <div className="flex shrink-0 items-center gap-0.5">
            <button
              onClick={() => openEditFolderModal(activeFolder)}
              title={t("snippets.folders.rename")}
              className={iconButton}
            >
              <Pencil size={12} />
            </button>
            <button
              onClick={(e) => handleDelete(e, activeFolder)}
              title={t("snippets.folders.delete")}
              className={`${iconButton} hover:bg-[var(--danger)]/15 hover:text-[var(--danger)]`}
            >
              <Trash2 size={12} />
            </button>
          </div>
        </div>
      )}

      {visible.length > 0 && (
        <div
          className={
            compact
              ? "grid grid-cols-1 gap-2"
              : "grid grid-cols-1 gap-3 sm:grid-cols-2 md:grid-cols-3 lg:grid-cols-4"
          }
        >
          {visible.map((folder) => {
            const sub = tree.childrenOf(folder.id).length;
            // Mirror the global group cards (HostList's FolderCard): a tinted
            // folder badge, package name/counts, and hover actions. Compact
            // uses the dense surface of a sidebar snippet card.
            const cardClass = compact
              ? "group flex cursor-pointer items-center justify-between gap-2 rounded-lg border border-[var(--border)] bg-[var(--surface-container)] p-2.5 shadow-xs transition-all hover:border-[var(--border-subtle)]"
              : "group relative flex cursor-pointer items-center gap-3.5 rounded-2xl border border-[var(--border)] bg-[var(--surface-container)] p-3.5 shadow-sm transition-all hover:border-[var(--primary)]/60 hover:shadow-md";
            return (
              <div
                key={folder.id}
                role="button"
                tabIndex={0}
                onClick={() => setSelectedFolderId(folder.id)}
                onKeyDown={(e) => {
                  if (e.key === "Enter" || e.key === " ") {
                    e.preventDefault();
                    setSelectedFolderId(folder.id);
                  }
                }}
                className={cardClass}
              >
                <div
                  className={
                    compact
                      ? "flex h-8 w-8 shrink-0 items-center justify-center rounded-lg bg-[var(--primary)]/10 text-[var(--primary)]"
                      : "flex h-11 w-11 shrink-0 items-center justify-center rounded-xl bg-[var(--primary)]/15 text-[var(--primary)] shadow-sm transition-transform duration-200 group-hover:scale-105"
                  }
                >
                  <FolderIcon size={compact ? 15 : 18} />
                </div>
                <div className="min-w-0 flex-1">
                  <h3
                    className={
                      compact
                        ? "truncate text-xs font-semibold text-[var(--text-primary)]"
                        : "truncate text-sm font-semibold text-[var(--text-primary)] transition-colors group-hover:text-[var(--primary)]"
                    }
                    title={folder.name}
                  >
                    {folder.name}
                  </h3>
                  <p
                    className={
                      compact
                        ? "mt-0.5 truncate font-mono text-[10px] text-[var(--text-muted)]"
                        : "mt-0.5 truncate text-xs text-[var(--text-muted)]"
                    }
                  >
                    {t("snippets.folders.snippetCount", { count: counts.get(folder.id) ?? 0 })}
                    {sub > 0 ? ` · ${t("snippets.folders.subgroupCount", { count: sub })}` : ""}
                  </p>
                </div>
                <div
                  className={`flex shrink-0 items-center gap-0.5 transition-opacity ${
                    compact
                      ? "opacity-80 group-hover:opacity-100"
                      : "opacity-0 group-hover:opacity-100 focus-within:opacity-100"
                  }`}
                  onClick={(e) => e.stopPropagation()}
                >
                  <button
                    onClick={(e) => {
                      e.stopPropagation();
                      openEditFolderModal(folder);
                    }}
                    title={t("snippets.folders.rename")}
                    className={cardIconButton}
                  >
                    <Pencil size={12} />
                  </button>
                  <button
                    onClick={(e) => handleDelete(e, folder)}
                    title={t("snippets.folders.delete")}
                    className={`${cardIconButton} hover:bg-[var(--danger)]/15 hover:text-[var(--danger)]`}
                  >
                    <Trash2 size={12} />
                  </button>
                </div>
              </div>
            );
          })}
        </div>
      )}
    </div>
  );
}
