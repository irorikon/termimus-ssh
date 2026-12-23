import { create } from "zustand";
import { api, Folder, Snippet, SnippetInput } from "../lib/api";
import { normalizeSnippetCommand } from "../lib/snippetCommand";
import { useRightPanelStore } from "./useRightPanelStore";

interface SnippetState {
  snippets: Snippet[];
  /** Named groups for snippets (`snippet_folders`), mirroring host groups. */
  folders: Folder[];
  isLoading: boolean;
  error: string | null;
  isModalOpen: boolean;
  editingSnippet: Snippet | null;
  /** Folder currently opened in the folder browser (`null` = top level). */
  selectedFolderId: string | null;
  isFolderModalOpen: boolean;
  editingFolder: Folder | null;
  defaultParentFolderId: string | null;

  refresh: () => Promise<void>;
  saveSnippet: (input: SnippetInput, snippetId?: string) => Promise<void>;
  deleteSnippet: (id: string) => Promise<void>;
  saveFolder: (name: string, parentId?: string, id?: string) => Promise<void>;
  deleteFolder: (id: string) => Promise<void>;
  openCreateModal: () => void;
  openEditModal: (snippet: Snippet) => void;
  closeModal: () => void;
  setSelectedFolderId: (id: string | null) => void;
  openCreateFolderModal: (parentId?: string) => void;
  openEditFolderModal: (folder: Folder) => void;
  closeFolderModal: () => void;
  /** Toggles the Snippets tab of the shared right panel (Alt+S). */
  toggleSidebar: () => void;
  setSidebarOpen: (open: boolean) => void;
}

export const useSnippetStore = create<SnippetState>((set, get) => ({
  snippets: [],
  folders: [],
  isLoading: false,
  error: null,
  isModalOpen: false,
  editingSnippet: null,
  selectedFolderId: null,
  isFolderModalOpen: false,
  editingFolder: null,
  defaultParentFolderId: null,

  refresh: async () => {
    if (get().snippets.length === 0) {
      set({ isLoading: true, error: null });
    }
    try {
      const [snippets, folders] = await Promise.all([
        api.listSnippets(),
        api.listSnippetFolders(),
      ]);
      const selected = get().selectedFolderId;
      set({
        snippets,
        folders,
        isLoading: false,
        // The open folder may have been removed by a sync pull.
        selectedFolderId: selected && !folders.some((f) => f.id === selected) ? null : selected,
      });
    } catch (e) {
      set({ isLoading: false, error: String(e) });
    }
  },

  saveSnippet: async (input, snippetId) => {
    await api.saveSnippet(
      { ...input, command: normalizeSnippetCommand(input.command) },
      snippetId
    );
    await get().refresh();
    import("./useSyncStore").then((m) => m.useSyncStore.getState().triggerAutoPush()).catch(() => {});
  },

  deleteSnippet: async (id: string) => {
    await api.deleteSnippet(id);
    await get().refresh();
    import("./useSyncStore").then((m) => m.useSyncStore.getState().triggerAutoPush()).catch(() => {});
  },

  saveFolder: async (name: string, parentId?: string, id?: string) => {
    await api.saveSnippetFolder(name, parentId, id);
    const folders = await api.listSnippetFolders();
    set({ folders });
    import("./useSyncStore").then((m) => m.useSyncStore.getState().triggerAutoPush()).catch(() => {});
  },

  deleteFolder: async (id: string) => {
    await api.deleteSnippetFolder(id);
    const folders = await api.listSnippetFolders();
    // Snippets inside the folder were moved up to its parent, so reload them too.
    const snippets = await api.listSnippets();
    set({ folders, snippets });
    if (get().selectedFolderId && !folders.some((f) => f.id === get().selectedFolderId)) {
      set({ selectedFolderId: null });
    }
    import("./useSyncStore").then((m) => m.useSyncStore.getState().triggerAutoPush()).catch(() => {});
  },

  openCreateModal: () => set({ isModalOpen: true, editingSnippet: null }),
  openEditModal: (snippet) => set({ isModalOpen: true, editingSnippet: snippet }),
  closeModal: () => set({ isModalOpen: false, editingSnippet: null }),

  setSelectedFolderId: (id) => set({ selectedFolderId: id }),

  openCreateFolderModal: (parentId?: string) =>
    set({ isFolderModalOpen: true, editingFolder: null, defaultParentFolderId: parentId ?? null }),
  openEditFolderModal: (folder) =>
    set({ isFolderModalOpen: true, editingFolder: folder, defaultParentFolderId: null }),
  closeFolderModal: () =>
    set({ isFolderModalOpen: false, editingFolder: null, defaultParentFolderId: null }),

  // Snippets live in a tab of the shared right panel (see useRightPanelStore).
  toggleSidebar: () => useRightPanelStore.getState().toggleTab("snippets"),

  setSidebarOpen: (open: boolean) => {
    const panel = useRightPanelStore.getState();
    if (open) panel.open("snippets");
    else if (panel.activeTab === "snippets") panel.close();
  },
}));
