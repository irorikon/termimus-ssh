import { useState, useEffect, useMemo } from "react";
import { X, Terminal, Lock, Eye, EyeOff } from "lucide-react";
import { useTranslation } from "react-i18next";
import { useSnippetStore } from "../../stores/useSnippetStore";
import { SnippetInput } from "../../lib/api";
import { CustomSelect } from "../ui/CustomSelect";
import { buildFolderTree, flattenFolderTree } from "../../lib/folderTree";

export function SnippetModal() {
  const { t } = useTranslation();
  const {
    isModalOpen,
    editingSnippet,
    folders,
    selectedFolderId,
    closeModal,
    saveSnippet,
  } = useSnippetStore();

  const [title, setTitle] = useState("");
  const [command, setCommand] = useState("");
  const [tagInput, setTagInput] = useState("");
  const [folderId, setFolderId] = useState("");
  const [isSecret, setIsSecret] = useState(false);
  const [showCommandText, setShowCommandText] = useState(true);
  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const folderOptions = useMemo(() => {
    const tree = buildFolderTree(folders);
    return [
      { value: "", label: t("snippets.modal.folderNone") },
      ...flattenFolderTree(tree).map(({ folder, depth }) => ({
        value: folder.id,
        label: `${"\u2003".repeat(depth)}${depth > 0 ? "└ " : ""}${folder.name}`,
      })),
    ];
  }, [folders, t]);

  useEffect(() => {
    if (editingSnippet) {
      setTitle(editingSnippet.title);
      setCommand(editingSnippet.command);
      const isSec = editingSnippet.tags.some((t) => t.toLowerCase() === "secret");
      setIsSecret(isSec);
      setShowCommandText(!isSec);
      const cleanTags = editingSnippet.tags.filter((t) => t.toLowerCase() !== "secret");
      setTagInput(cleanTags.join(", "));
      // Unknown folder (deleted elsewhere) counts as top level.
      const fid = editingSnippet.folder_id ?? "";
      setFolderId(fid && folders.some((f) => f.id === fid) ? fid : "");
    } else {
      setTitle("");
      setCommand("");
      setTagInput("");
      // New snippets start in the folder currently opened in the browser.
      setFolderId(selectedFolderId ?? "");
      setIsSecret(false);
      setShowCommandText(true);
    }
    setError(null);
    // `folders` deliberately omitted: a background refresh while the modal is
    // open should not overwrite the folder the user picked (stale ids are
    // cleared by the effect below instead).
  }, [editingSnippet, isModalOpen]);

  // Fall back to top level if the selected folder disappears while open.
  useEffect(() => {
    if (folderId && !folders.some((f) => f.id === folderId)) setFolderId("");
  }, [folders, folderId]);

  if (!isModalOpen) return null;

  async function handleSubmit(e: React.FormEvent) {
    e.preventDefault();
    setError(null);

    if (!title.trim()) {
      setError(t("snippets.modal.titleRequired"));
      return;
    }
    if (!command.trim()) {
      setError(t("snippets.modal.commandRequired"));
      return;
    }

    const tags = tagInput
      .split(",")
      .map((t) => t.trim())
      .filter((t) => t.length > 0 && t.toLowerCase() !== "secret");

    if (isSecret) {
      tags.push("secret");
    }

    const input: SnippetInput = {
      title: title.trim(),
      // Normalized (leading whitespace stripped, trailing spaces/tabs collapsed)
      // by the snippet store on save.
      command,
      tags,
      folder_id: folderId || null,
    };

    setSubmitting(true);
    try {
      await saveSnippet(input, editingSnippet?.id);
      closeModal();
    } catch (err) {
      setError(String(err));
    } finally {
      setSubmitting(false);
    }
  }

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/60 backdrop-blur-sm p-4">
      <div className="w-full max-w-lg rounded-xl border border-[var(--border)] bg-[var(--surface-low)] p-5 shadow-2xl">
        <div className="mb-4 flex items-center justify-between border-b border-[var(--border)] pb-3">
          <div className="flex items-center gap-2">
            <Terminal size={17} className="text-[var(--primary)]" />
            <h2 className="text-sm font-semibold text-[var(--text-primary)]">
              {editingSnippet ? t("snippets.modal.titleEdit") : t("snippets.modal.titleNew")}
            </h2>
          </div>
          <button
            onClick={closeModal}
            className="rounded-lg p-1.5 text-[var(--text-muted)] transition-colors hover:bg-[var(--surface-high)] hover:text-[var(--text-primary)] cursor-pointer"
          >
            <X size={16} />
          </button>
        </div>

        {error && (
          <div className="mb-3 rounded-md border border-[var(--danger)]/30 bg-[var(--danger)]/10 p-2 text-xs text-[var(--danger)]">
            {error}
          </div>
        )}

        <form onSubmit={handleSubmit} className="space-y-4 text-xs">
          {/* Snippet Type Selector: Standard vs Secret */}
          <div>
            <label className="mb-1.5 block text-xs font-medium text-[var(--text-muted)]">
              {t("snippets.modal.typeField")}
            </label>
            <div className="grid grid-cols-2 gap-2">
              <button
                type="button"
                onClick={() => {
                  setIsSecret(false);
                  setShowCommandText(true);
                }}
                className={`flex items-center gap-2 rounded-lg border p-2 text-left transition-colors cursor-pointer ${
                  !isSecret
                    ? "border-[var(--primary)]/60 bg-[var(--primary)]/10"
                    : "border-[var(--border)] bg-[var(--surface-container)] hover:border-[var(--border-subtle)] hover:bg-[var(--surface-high)]"
                }`}
              >
                <Terminal
                  size={15}
                  className={`shrink-0 ${!isSecret ? "text-[var(--primary)]" : "text-[var(--text-muted)]"}`}
                />
                <div className="min-w-0">
                  <p className="text-xs font-semibold leading-none text-[var(--text-primary)]">
                    {t("snippets.modal.typeStandard")}
                  </p>
                  <p className="mt-1 text-[10px] text-[var(--text-muted)]">{t("snippets.modal.typeStandardDesc")}</p>
                </div>
              </button>

              <button
                type="button"
                onClick={() => {
                  setIsSecret(true);
                  setShowCommandText(false);
                }}
                className={`flex items-center gap-2 rounded-lg border p-2 text-left transition-colors cursor-pointer ${
                  isSecret
                    ? "border-[var(--warning)]/50 bg-[var(--warning)]/10"
                    : "border-[var(--border)] bg-[var(--surface-container)] hover:border-[var(--border-subtle)] hover:bg-[var(--surface-high)]"
                }`}
              >
                <Lock
                  size={15}
                  className={`shrink-0 ${isSecret ? "text-[var(--warning)]" : "text-[var(--text-muted)]"}`}
                />
                <div className="min-w-0">
                  <p className="text-xs font-semibold leading-none text-[var(--text-primary)]">
                    {t("snippets.modal.typeSecret")}
                  </p>
                  <p className="mt-1 text-[10px] text-[var(--text-muted)]">{t("snippets.modal.typeSecretDesc")}</p>
                </div>
              </button>
            </div>
          </div>

          <div>
            <label className="mb-1 block text-xs font-medium text-[var(--text-muted)]">
              {t("snippets.modal.titleField")}
            </label>
            <input
              type="text"
              required
              value={title}
              onChange={(e) => setTitle(e.target.value)}
              placeholder={t("snippets.modal.titlePlaceholder")}
              className="w-full rounded-md border border-[var(--border)] bg-[var(--canvas)] px-3 py-2 text-sm text-[var(--text-primary)] placeholder:text-[var(--text-muted)]/50 transition-colors focus:border-[var(--primary)] focus:outline-none"
            />
          </div>

          <div>
            <div className="flex items-center justify-between mb-1">
              <label className="text-xs font-medium text-[var(--text-muted)]">
                {isSecret ? t("snippets.modal.commandSecretField") : t("snippets.modal.commandField")}
              </label>
              {isSecret && (
                <button
                  type="button"
                  onClick={() => setShowCommandText((prev) => !prev)}
                  className="flex items-center gap-1 text-[11px] text-[var(--text-muted)] hover:text-[var(--text-primary)] transition-colors cursor-pointer"
                >
                  {showCommandText ? <EyeOff size={13} /> : <Eye size={13} />}
                  <span>{showCommandText ? t("snippets.modal.hideText") : t("snippets.modal.revealText")}</span>
                </button>
              )}
            </div>
            <textarea
              required
              rows={isSecret ? 3 : 6}
              value={command}
              onChange={(e) => setCommand(e.target.value)}
              placeholder={
                isSecret
                  ? t("snippets.modal.commandSecretPlaceholder")
                  : t("snippets.modal.commandPlaceholder")
              }
              style={
                {
                  WebkitTextSecurity: isSecret && !showCommandText ? "disc" : "none",
                } as React.CSSProperties
              }
              className="w-full font-mono rounded-md border border-[var(--border)] bg-[var(--canvas)] px-3 py-2 text-xs text-[var(--text-primary)] placeholder:text-[var(--text-muted)]/50 transition-colors focus:border-[var(--primary)] focus:outline-none"
            />
            {isSecret && (
              <p className="mt-1 text-[10px] text-[var(--text-muted)]">
                {t("snippets.modal.secretNotice")}
              </p>
            )}
          </div>

          <div>
            <label className="mb-1 block text-xs font-medium text-[var(--text-muted)]">
              {t("snippets.modal.tagsField")}
            </label>
            <input
              type="text"
              value={tagInput}
              onChange={(e) => setTagInput(e.target.value)}
              placeholder={t("snippets.modal.tagsPlaceholder")}
              className="w-full rounded-md border border-[var(--border)] bg-[var(--canvas)] px-3 py-2 text-sm text-[var(--text-primary)] placeholder:text-[var(--text-muted)]/50 transition-colors focus:border-[var(--primary)] focus:outline-none"
            />
          </div>

          <div>
            <label className="mb-1 block text-xs font-medium text-[var(--text-muted)]">
              {t("snippets.modal.folderField")}
            </label>
            <CustomSelect
              field
              value={folderId}
              onChange={setFolderId}
              options={folderOptions}
              searchable={folderOptions.length > 8}
            />
          </div>

          <div className="flex justify-end gap-2 border-t border-[var(--border)] pt-3">
            <button
              type="button"
              onClick={closeModal}
              className="rounded-md px-3.5 py-1.5 text-xs text-[var(--text-muted)] hover:bg-[var(--border)] hover:text-white cursor-pointer"
            >
              {t("common.cancel")}
            </button>
            <button
              type="submit"
              disabled={submitting}
              className="rounded-md bg-[var(--primary)] px-3.5 py-1.5 text-xs font-semibold text-[var(--on-primary)] transition hover:bg-[var(--primary-hover)] disabled:opacity-50 cursor-pointer"
            >
              {submitting ? t("snippets.modal.saving") : editingSnippet ? t("snippets.modal.updateButton") : t("snippets.modal.saveButton")}
            </button>
          </div>
        </form>
      </div>
    </div>
  );
}
