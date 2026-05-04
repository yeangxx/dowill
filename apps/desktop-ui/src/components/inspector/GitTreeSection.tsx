import type { GitStatusEntry } from "../../types";
import { DirNode } from "./GitDirNode";
import { buildDirTree } from "./gitTree";

export function GitTreeSection({
  title,
  count,
  section,
  entries,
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
  headerAction,
}: {
  title: string;
  count: number;
  section: "staged" | "unstaged" | "untracked";
  entries: GitStatusEntry[];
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
  headerAction?: { label: string; onClick: () => void };
}) {
  if (count === 0) return null;

  /* -- build directory tree ------------------------------------------- */
  const tree = buildDirTree(entries);

  return (
    <div className="gc-section">
      <div className="gc-section-head">
        <span className="gc-section-title">
          {title} ({count})
        </span>
        {headerAction && (
          <button
            type="button"
            className="gc-text-btn"
            onClick={headerAction.onClick}
          >
            {headerAction.label}
          </button>
        )}
      </div>
      <DirNode
        node={tree}
        depth={0}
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
    </div>
  );
}
