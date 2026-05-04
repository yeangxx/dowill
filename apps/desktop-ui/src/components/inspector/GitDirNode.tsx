import { useState } from "react";
import { t } from "../../i18n";
import type { GitStatusEntry } from "../../types";
import { statusColorClass } from "./gitStatus";
import { countAllFiles, type DirTreeNode } from "./gitTree";

export function DirNode({
  node,
  depth,
  section,
  expandedDefault,
  activeDiff,
  diffBusy,
  onDiff,
  onStageDir,
  onUnstageDir,
  onDiscardDir,
  onStage,
  onUnstage,
  onDiscard,
}: {
  node: DirTreeNode;
  depth: number;
  section: string;
  expandedDefault: boolean;
  activeDiff: string | null;
  diffBusy: boolean;
  onDiff: (path: string) => void;
  onStageDir: (dir: string) => void;
  onUnstageDir: ((dir: string) => void) | undefined;
  onDiscardDir: ((dir: string) => void) | undefined;
  onStage: ((path: string) => void) | undefined;
  onUnstage: ((path: string) => void) | undefined;
  onDiscard: ((path: string) => void) | undefined;
}) {
  const [open, setOpen] = useState(expandedDefault && depth === 0);
  const dirName = node.dir;
  const totalFiles = countAllFiles(node);

  // For root node (dir="."), don't render a directory row
  const isRoot = depth === 0 && dirName === ".";

  const dirActions = (
    <div className="gc-dir-actions">
      {onUnstageDir && (
        <button
          type="button"
          className="gc-file-action"
          onClick={(e) => {
            e.stopPropagation();
            onUnstageDir(dirName);
          }}
        >
          {t("unstage")}
        </button>
      )}
      {section !== "staged" && onStageDir && (
        <button
          type="button"
          className="gc-file-action"
          onClick={(e) => {
            e.stopPropagation();
            onStageDir(dirName);
          }}
        >
          {t("stage")}
        </button>
      )}
      {onDiscardDir && (
        <button
          type="button"
          className="gc-file-action gc-action-danger"
          onClick={(e) => {
            e.stopPropagation();
            onDiscardDir(dirName);
          }}
        >
          {t("discard")}
        </button>
      )}
    </div>
  );

  // Sort subdirectories alphabetically
  const subDirs = Object.entries(node.children).sort(([a], [b]) =>
    a.localeCompare(b),
  );
  // Sort files alphabetically
  const files = [...node.files].sort((a, b) => a.path.localeCompare(b.path));

  return (
    <>
      {!isRoot && (
        <div
          className="gc-dir-row"
          style={{ paddingLeft: depth * 16 }}
          onClick={() => setOpen((v) => !v)}
          role="button"
          tabIndex={0}
        >
          <span className="gc-dir-chevron" aria-hidden="true">
            {open ? "▼" : "▶"}
          </span>
          <span className="gc-dir-name">
            {dirName.includes("/")
              ? dirName.slice(dirName.lastIndexOf("/") + 1)
              : dirName}
          </span>
          <span className="gc-dir-count">{totalFiles}</span>
          {dirActions}
        </div>
      )}

      {(isRoot || open) && (
        <div style={{ paddingLeft: isRoot ? 0 : 16 }}>
          {/* files in this directory */}
          {files.map((f) => (
            <div
              key={f.path}
              className={`gc-file-row ${activeDiff === f.path && diffBusy ? "gc-file-loading" : ""} ${activeDiff === f.path ? "gc-file-active" : ""}`}
              onClick={() => onDiff(f.path)}
              role="button"
              tabIndex={0}
            >
              <span
                className={`gc-status-badge ${statusColorClass(f.status)}`}
                onClick={(e) => e.stopPropagation()}
              >
                {f.status}
              </span>
              <span className="gc-file-path" title={f.path}>
                {isRoot ? f.path : f.path.slice(dirName.length + 1)}
              </span>
              <div className="gc-file-actions">
                {onUnstage && (
                  <button
                    type="button"
                    className="gc-file-action"
                    onClick={(e) => {
                      e.stopPropagation();
                      onUnstage(f.path);
                    }}
                  >
                    {t("unstage")}
                  </button>
                )}
                {section !== "staged" && onStage && (
                  <button
                    type="button"
                    className="gc-file-action"
                    onClick={(e) => {
                      e.stopPropagation();
                      onStage(f.path);
                    }}
                  >
                    {t("stage")}
                  </button>
                )}
                {onDiscard && (
                  <button
                    type="button"
                    className="gc-file-action gc-action-danger"
                    onClick={(e) => {
                      e.stopPropagation();
                      onDiscard(f.path);
                    }}
                  >
                    {t("discard")}
                  </button>
                )}
              </div>
            </div>
          ))}

          {/* sub-directories */}
          {subDirs.map(([name, child]) => (
            <DirNode
              key={name}
              node={child}
              depth={depth + 1}
              section={section}
              expandedDefault={expandedDefault}
              activeDiff={activeDiff}
              diffBusy={diffBusy}
              onDiff={onDiff}
              onStageDir={onStageDir}
              onUnstageDir={onUnstageDir}
              onDiscardDir={onDiscardDir}
              onStage={onStage}
              onUnstage={onUnstage}
              onDiscard={onDiscard}
            />
          ))}
        </div>
      )}
    </>
  );
}
