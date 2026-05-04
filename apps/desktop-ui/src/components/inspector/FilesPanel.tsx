import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { api as defaultApi, type ApiClient } from "../../ipc";
import { t } from "../../i18n";
import type { FileContent, FileEntry } from "../../types";

type DirRef = {
  expanded: Set<string>;
  loaded: Map<string, FileEntry[]>;
};

/* ---------------------------------------------------------------------------
 * TreeNode – single directory row that recursively renders children
 * ------------------------------------------------------------------------- */

function TreeNode({
  entry,
  depth,
  expanded,
  loaded,
  loading,
  selectedPath,
  onToggle,
  onSelectFile,
}: {
  entry: FileEntry;
  depth: number;
  expanded: Set<string>;
  loaded: Map<string, FileEntry[]>;
  loading: Set<string>;
  selectedPath: string | undefined;
  onToggle: (dirPath: string) => void;
  onSelectFile: (entry: FileEntry) => void;
}) {
  if (entry.directory) {
    const isOpen = expanded.has(entry.path);
    const isLoading = loading.has(entry.path);
    const children = loaded.get(entry.path);
    const sorted = useMemo(() => {
      if (!children) return [];
      const dirs = children
        .filter((c) => c.directory)
        .sort((a, b) => a.name.localeCompare(b.name));
      const files = children
        .filter((c) => !c.directory)
        .sort((a, b) => a.name.localeCompare(b.name));
      return [...dirs, ...files];
    }, [children]);

    return (
      <li
        role="treeitem"
        aria-expanded={isOpen}
        className={["ft-node", "ft-dir", isOpen ? "ft-dir-open" : ""]
          .filter(Boolean)
          .join(" ")}
      >
        <button
          type="button"
          className="ft-row"
          style={{ paddingLeft: depth * 16 + 8 }}
          onClick={() => onToggle(entry.path)}
        >
          <span className="ft-chevron" aria-hidden="true">
            {isOpen ? "▼" : "▶"}
          </span>
          <span className="ft-icon" aria-hidden="true">
            {t("folder")}
          </span>
          <span className="ft-name">{entry.name}</span>
          {isLoading && (
            <span className="ft-loading label">{t("loading")}</span>
          )}
        </button>
        {isOpen && children && (
          <ul role="group" className="ft-children">
            {sorted.length === 0 && !isLoading ? (
              <li
                className="ft-empty"
                style={{ paddingLeft: (depth + 1) * 16 + 8 }}
              >
                {t("empty")}
              </li>
            ) : (
              sorted.map((child) => (
                <TreeNode
                  key={child.path}
                  entry={child}
                  depth={depth + 1}
                  expanded={expanded}
                  loaded={loaded}
                  loading={loading}
                  selectedPath={selectedPath}
                  onToggle={onToggle}
                  onSelectFile={onSelectFile}
                />
              ))
            )}
          </ul>
        )}
      </li>
    );
  }

  return (
    <li
      role="treeitem"
      className={[
        "ft-node",
        "ft-file",
        selectedPath === entry.path ? "ft-selected" : "",
      ]
        .filter(Boolean)
        .join(" ")}
    >
      <button
        type="button"
        className="ft-row"
        style={{ paddingLeft: depth * 16 + 8 }}
        onClick={() => onSelectFile(entry)}
      >
        <span className="ft-chevron" aria-hidden="true" />
        <span className="ft-icon" aria-hidden="true">
          {t("file")}
        </span>
        <span className="ft-name">{entry.name}</span>
      </button>
    </li>
  );
}

/* ---------------------------------------------------------------------------
 * FilesPanel – tree + inline viewer/editor
 * ------------------------------------------------------------------------- */

export function FilesPanel({
  projectPath,
  onOpenFile,
  onSaveFile,
  api = defaultApi,
}: {
  projectPath: string;
  onOpenFile: (file: FileEntry) => void;
  onSaveFile: (
    path: string,
    content: string,
    hash: string,
  ) => Promise<FileContent>;
  /** @internal Injected for testing; defaults to the real ipc client. */
  api?: ApiClient;
}) {
  /* -- tree state -------------------------------------------------------- */
  const [expanded, setExpanded] = useState<Set<string>>(new Set());
  const [loaded, setLoaded] = useState<Map<string, FileEntry[]>>(new Map());
  const [loading, setLoading] = useState<Set<string>>(new Set());
  const [treeError, setTreeError] = useState<string | undefined>();

  /* -- editor state ------------------------------------------------------ */
  const [selectedPath, setSelectedPath] = useState<string | undefined>();
  const [fileContent, setFileContent] = useState<string>("");
  const [fileHash, setFileHash] = useState<string>("");
  const [fileDraft, setFileDraft] = useState<string>("");
  const [editorBusy, setEditorBusy] = useState(false);
  const [editorError, setEditorError] = useState<string | undefined>();

  const dirty = selectedPath ? fileContent !== fileDraft : false;
  const loadSeqRef = useRef(0);
  // Track in-flight loads by path to prevent duplicates.
  const inflightRef = useRef<Set<string>>(new Set());

  /* -- split-pane resize state ------------------------------------------ */
  const layoutRef = useRef<HTMLDivElement | null>(null);
  const [treeFlex, setTreeFlex] = useState(40); // percentage
  const splitDragRef = useRef<{
    startX: number;
    startFlex: number;
  } | null>(null);

  /* -- search state ----------------------------------------------------- */
  const [searchQuery, setSearchQuery] = useState("");
  const [searchResults, setSearchResults] = useState<FileEntry[]>([]);
  const [searchBusy, setSearchBusy] = useState(false);
  const searchTimerRef = useRef<ReturnType<typeof setTimeout> | undefined>(
    undefined,
  );

  /* -- derive project name from path ------------------------------------- */
  const projectName = useMemo(() => {
    if (!projectPath) return ".";
    const normalised = projectPath.replace(/\\/g, "/").replace(/\/+$/, "");
    const idx = normalised.lastIndexOf("/");
    return idx >= 0 ? normalised.slice(idx + 1) : normalised;
  }, [projectPath]);

  /* -- load root on mount ------------------------------------------------
   *
   * Uses a local `cancelled` flag — the React-recommended pattern for async
   * effects.  In Strict Mode (development), React runs effect → cleanup →
   * effect.  The first invocation's cleanup sets cancelled=true so its late
   * async result is discarded; the second invocation starts a fresh load.
   * A shared ref (inflightRef / mountedRef) would persist across the
   * simulated unmount/remount and deadlock the second invocation.
   * --------------------------------------------------------------------- */
  useEffect(() => {
    let cancelled = false;

    setLoading((prev) => {
      const next = new Set(prev);
      next.add(".");
      return next;
    });

    api
      .listFiles(undefined)
      .then((entries) => {
        if (cancelled) return;
        setLoaded((prev) => {
          const next = new Map(prev);
          next.set(".", entries);
          return next;
        });
        setExpanded((prev) => {
          const next = new Set(prev);
          next.add(".");
          return next;
        });
      })
      .catch((err: unknown) => {
        if (cancelled) return;
        setTreeError(String(err));
      })
      .finally(() => {
        if (!cancelled) {
          setLoading((prev) => {
            const next = new Set(prev);
            next.delete(".");
            return next;
          });
        }
      });

    return () => {
      cancelled = true;
    };
  }, [api]);

  /* -- load a subdirectory on toggle ------------------------------------- */
  const loadDirectory = useCallback(
    async (dirPath: string) => {
      if (inflightRef.current.has(dirPath)) return;
      inflightRef.current.add(dirPath);

      setLoading((prev) => {
        const next = new Set(prev);
        next.add(dirPath);
        return next;
      });
      setTreeError(undefined);

      try {
        const entries = await api.listFiles(dirPath);
        setLoaded((prev) => {
          const next = new Map(prev);
          next.set(dirPath, entries);
          return next;
        });
        setExpanded((prev) => {
          const next = new Set(prev);
          next.add(dirPath);
          return next;
        });
      } catch (err) {
        setTreeError(String(err));
      } finally {
        inflightRef.current.delete(dirPath);
        setLoading((prev) => {
          const next = new Set(prev);
          next.delete(dirPath);
          return next;
        });
      }
    },
    [api],
  );

  /* -- toggle a directory node ------------------------------------------- */
  const handleToggle = useCallback(
    (dirPath: string) => {
      if (expanded.has(dirPath)) {
        setExpanded((prev) => {
          const next = new Set(prev);
          next.delete(dirPath);
          return next;
        });
      } else if (loaded.has(dirPath)) {
        setExpanded((prev) => {
          const next = new Set(prev);
          next.add(dirPath);
          return next;
        });
      } else {
        void loadDirectory(dirPath);
      }
    },
    [expanded, loaded, loadDirectory],
  );

  /* -- select a file and load its content -------------------------------- */
  const handleSelectFile = useCallback(
    async (entry: FileEntry) => {
      const seq = ++loadSeqRef.current;
      setSelectedPath(entry.path);
      setEditorBusy(true);
      setEditorError(undefined);
      setFileContent("");
      setFileDraft("");
      setFileHash("");

      try {
        const result = await api.readFile(entry.path);
        if (seq !== loadSeqRef.current) return;
        setFileContent(result.content);
        setFileDraft(result.content);
        setFileHash(result.hash);
      } catch (err) {
        if (seq !== loadSeqRef.current) return;
        setEditorError(String(err));
      } finally {
        if (seq === loadSeqRef.current) {
          setEditorBusy(false);
        }
      }
    },
    [api],
  );

  /* -- save the current file --------------------------------------------- */
  const handleSave = useCallback(async () => {
    if (!selectedPath || !dirty) return;
    const seq = loadSeqRef.current;
    setEditorBusy(true);
    setEditorError(undefined);
    try {
      const result = await onSaveFile(selectedPath, fileDraft, fileHash);
      if (seq !== loadSeqRef.current) return;
      setFileContent(result.content);
      setFileDraft(result.content);
      setFileHash(result.hash);
    } catch (err) {
      if (seq !== loadSeqRef.current) return;
      setEditorError(String(err));
    } finally {
      if (seq === loadSeqRef.current) {
        setEditorBusy(false);
      }
    }
  }, [selectedPath, dirty, fileDraft, fileHash, onSaveFile]);

  /* -- close editor ------------------------------------------------------ */
  const handleCloseEditor = useCallback(() => {
    setSelectedPath(undefined);
    setFileContent("");
    setFileDraft("");
    setFileHash("");
    setEditorError(undefined);
  }, []);

  /* -- fuzzy search with debounce ---------------------------------------- */
  const handleSearchChange = useCallback(
    (value: string) => {
      setSearchQuery(value);
      if (searchTimerRef.current) clearTimeout(searchTimerRef.current);
      if (value.trim().length < 2) {
        setSearchResults([]);
        setSearchBusy(false);
        return;
      }
      setSearchBusy(true);
      searchTimerRef.current = setTimeout(async () => {
        try {
          const results = await api.searchProjectFiles(value.trim());
          setSearchResults(results);
        } catch {
          setSearchResults([]);
        } finally {
          setSearchBusy(false);
        }
      }, 300);
    },
    [api],
  );

  /* -- navigate to a file path in the tree, expanding parents ----------- */
  const navigateToPath = useCallback(
    async (filePath: string, dirRef: DirRef) => {
      const segments = filePath.split("/").filter(Boolean);
      if (segments.length === 0) return;

      // Ensure root is expanded
      if (!dirRef.expanded.has(".")) {
        setExpanded((prev) => {
          const next = new Set(prev);
          next.add(".");
          return next;
        });
        dirRef.expanded.add(".");
      }

      // Load & expand each parent directory in the path
      for (let i = 0; i < segments.length - 1; i++) {
        const dirPath = segments.slice(0, i + 1).join("/");
        if (!dirRef.loaded.has(dirPath)) {
          try {
            const entries = await api.listFiles(dirPath);
            setLoaded((prev) => {
              const next = new Map(prev);
              next.set(dirPath, entries);
              return next;
            });
            dirRef.loaded.set(dirPath, entries);
          } catch {
            return; // can't go deeper
          }
        }
        if (!dirRef.expanded.has(dirPath)) {
          setExpanded((prev) => {
            const next = new Set(prev);
            next.add(dirPath);
            return next;
          });
          dirRef.expanded.add(dirPath);
        }
      }

      // Find and select the target file
      const parentDir =
        segments.length > 1
          ? segments.slice(0, segments.length - 1).join("/")
          : ".";
      const fileName = segments[segments.length - 1];
      const siblings = dirRef.loaded.get(parentDir);
      const entry = siblings?.find((e) => e.name === fileName && !e.directory);
      if (entry) {
        setSelectedPath(entry.path);
        setEditorBusy(true);
        setEditorError(undefined);
        setFileContent("");
        setFileDraft("");
        setFileHash("");
        try {
          const result = await api.readFile(entry.path);
          setFileContent(result.content);
          setFileDraft(result.content);
          setFileHash(result.hash);
        } catch (err) {
          setEditorError(String(err));
        } finally {
          setEditorBusy(false);
        }
      }
    },
    [api],
  );

  /* -- handle search result click ---------------------------------------- */
  const handleSearchSelect = useCallback(
    (entry: FileEntry) => {
      // Snapshot current refs so navigation uses latest state
      const dirRef: DirRef = {
        expanded: new Set(expanded),
        loaded: new Map(loaded),
      };
      setSearchQuery("");
      setSearchResults([]);
      void navigateToPath(entry.path, dirRef);
    },
    [expanded, loaded, navigateToPath],
  );

  /* -- clear search ------------------------------------------------------ */
  const handleClearSearch = useCallback(() => {
    setSearchQuery("");
    setSearchResults([]);
    setSearchBusy(false);
    if (searchTimerRef.current) clearTimeout(searchTimerRef.current);
  }, []);

  /* -- split-pane drag --------------------------------------------------- */
  const handleSplitDragStart = useCallback(
    (e: React.MouseEvent) => {
      e.preventDefault();
      splitDragRef.current = { startX: e.clientX, startFlex: treeFlex };
      const onMove = (ev: MouseEvent) => {
        const info = splitDragRef.current;
        if (!info || !layoutRef.current) return;
        const totalW = layoutRef.current.getBoundingClientRect().width;
        if (totalW <= 0) return;
        const delta = ev.clientX - info.startX;
        const pct = Math.min(
          70,
          Math.max(15, info.startFlex + (delta / totalW) * 100),
        );
        setTreeFlex(pct);
      };
      const onUp = () => {
        splitDragRef.current = null;
        window.removeEventListener("mousemove", onMove);
        window.removeEventListener("mouseup", onUp);
      };
      window.addEventListener("mousemove", onMove);
      window.addEventListener("mouseup", onUp);
    },
    [treeFlex],
  );

  /* -- sorted root entries ----------------------------------------------- */
  const rootEntries = useMemo(() => {
    const children = loaded.get(".");
    if (!children) return [];
    const dirs = children
      .filter((c) => c.directory)
      .sort((a, b) => a.name.localeCompare(b.name));
    const files = children
      .filter((c) => !c.directory)
      .sort((a, b) => a.name.localeCompare(b.name));
    return [...dirs, ...files];
  }, [loaded]);

  /* -- render ------------------------------------------------------------ */

  return (
    <div className="ft-layout" ref={layoutRef}>
      {/* ---- tree pane ---- */}
      <div className="ft-tree-pane" style={{ flex: `0 0 ${treeFlex}%` }}>
        <div className="ft-tree-header">
          <span className="section-title">{t("files")}</span>
          <span className="ft-project-path label">{projectPath}</span>
        </div>

        {/* ---- search input ---- */}
        <div className="ft-search">
          <input
            type="text"
            className="ft-search-input"
            placeholder={t("searchFiles")}
            value={searchQuery}
            onChange={(e) => handleSearchChange(e.target.value)}
          />
          {searchQuery && (
            <button
              type="button"
              className="ft-search-clear"
              onClick={handleClearSearch}
              aria-label={t("clear")}
            >
              ×
            </button>
          )}
        </div>

        {/* ---- search results ---- */}
        {searchQuery.trim().length >= 2 ? (
          <div className="ft-scroll-region">
            {searchBusy ? (
              <div className="muted" style={{ padding: 8 }}>
                {t("loading")}
              </div>
            ) : searchResults.length === 0 ? (
              <div className="muted" style={{ padding: 8 }}>
                {t("noResults")}
              </div>
            ) : (
              searchResults.map((entry) => (
                <button
                  key={entry.path}
                  type="button"
                  className="ft-search-item"
                  onClick={() => handleSearchSelect(entry)}
                >
                  <span className="ft-icon ft-icon-sm" aria-hidden="true">
                    {entry.directory ? t("folder") : t("file")}
                  </span>
                  <span className="ft-search-item-info">
                    <span className="ft-name">{entry.name}</span>
                    <span className="ft-search-path label">
                      {entry.path.includes("/")
                        ? entry.path.substring(0, entry.path.lastIndexOf("/"))
                        : "/"}
                    </span>
                  </span>
                </button>
              ))
            )}
          </div>
        ) : (
          <div className="ft-scroll-region">
            <ul role="tree" className="ft-root">
              {/* virtual root node for the project */}
              <li
                role="treeitem"
                aria-expanded={expanded.has(".")}
                className={[
                  "ft-node",
                  "ft-dir",
                  expanded.has(".") ? "ft-dir-open" : "",
                ]
                  .filter(Boolean)
                  .join(" ")}
              >
                <button
                  type="button"
                  className="ft-row ft-root-row"
                  onClick={() => handleToggle(".")}
                >
                  <span className="ft-chevron" aria-hidden="true">
                    {expanded.has(".") ? "▼" : "▶"}
                  </span>
                  <span className="ft-icon" aria-hidden="true">
                    {t("folder")}
                  </span>
                  <span className="ft-name ft-name-root">{projectName}</span>
                  {loading.has(".") && (
                    <span className="ft-loading label">{t("loading")}</span>
                  )}
                </button>

                {expanded.has(".") && rootEntries.length > 0 && (
                  <ul role="group" className="ft-children">
                    {rootEntries.map((child) => (
                      <TreeNode
                        key={child.path}
                        entry={child}
                        depth={1}
                        expanded={expanded}
                        loaded={loaded}
                        loading={loading}
                        selectedPath={selectedPath}
                        onToggle={handleToggle}
                        onSelectFile={handleSelectFile}
                      />
                    ))}
                  </ul>
                )}

                {expanded.has(".") &&
                  rootEntries.length === 0 &&
                  !loading.has(".") && (
                    <div className="ft-empty" style={{ paddingLeft: 24 }}>
                      {t("empty")}
                    </div>
                  )}
              </li>
            </ul>

            {treeError && <div className="error">{treeError}</div>}
          </div>
        )}
      </div>

      {/* ---- resize handle ---- */}
      <div className="ft-split-handle" onMouseDown={handleSplitDragStart} />

      {/* ---- editor pane ---- */}
      <div className="ft-editor-pane">
        {selectedPath ? (
          <>
            <div className="ft-editor-header">
              <div className="ft-editor-file-info">
                <span className="item-title">{selectedPath}</span>
                <span className="label" style={{ marginLeft: 8 }}>
                  {t("saveState")}:&nbsp;
                  <span className={dirty ? "ft-dirty" : "ft-clean"}>
                    {dirty ? t("dirty") : t("clean")}
                  </span>
                </span>
              </div>
              <div className="row" style={{ marginTop: 0 }}>
                <button
                  type="button"
                  className="command"
                  onClick={handleSave}
                  disabled={!dirty || editorBusy}
                >
                  {t("save")}
                </button>
                <button
                  type="button"
                  className="command"
                  onClick={handleCloseEditor}
                >
                  {t("close")}
                </button>
              </div>
            </div>

            {editorError && <div className="error">{editorError}</div>}

            {editorBusy ? (
              <div className="muted" style={{ padding: 8 }}>
                {t("loading")}
              </div>
            ) : (
              <textarea
                className="file-content ft-editor-textarea"
                spellCheck={false}
                value={fileDraft}
                onChange={(e) => setFileDraft(e.target.value)}
              />
            )}
          </>
        ) : (
          <div className="ft-placeholder">
            <span className="muted">{t("editor")}</span>
          </div>
        )}
      </div>
    </div>
  );
}
