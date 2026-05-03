import { t } from "../../i18n";
import type { FileEntry } from "../../types";
import { parentDirectory } from "../../utils";
import { List, Panel } from "../common/Panel";

export function FilesPanel({
  currentDirectory,
  currentFile,
  files,
  onOpen,
}: {
  currentDirectory: string;
  currentFile: string;
  files: FileEntry[];
  onOpen: (file: FileEntry) => void;
}) {
  const parent = parentDirectory(currentDirectory);
  return (
    <Panel title={t("files")} className="files-panel">
      <div className="file-browser-header">
        <div>
          <div className="label">{t("currentDirectory")}</div>
          <div className="path">{currentDirectory}</div>
        </div>
        {parent ? (
          <button
            type="button"
            className="command compact-command"
            onClick={() =>
              onOpen({ path: parent, name: "..", directory: true })
            }
          >
            ..
          </button>
        ) : null}
      </div>
      <List
        items={files}
        empty={t("empty")}
        render={(file) => (
          <button
            key={file.path}
            type="button"
            aria-label={`${file.directory ? t("folder") : t("file")} ${file.name}`}
            className={[
              "item",
              "file-item",
              file.directory ? "directory-item" : "document-item",
              currentFile === file.path ? "selected" : "",
            ]
              .filter(Boolean)
              .join(" ")}
            onClick={() => onOpen(file)}
          >
            <span className="file-mark">
              {file.directory ? t("folder") : t("file")}
            </span>
            <span className="item-title">{file.name}</span>
          </button>
        )}
      />
    </Panel>
  );
}
