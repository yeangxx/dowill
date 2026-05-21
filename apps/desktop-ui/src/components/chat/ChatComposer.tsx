import type React from "react";
import { FileText, Paperclip, Send, X } from "lucide-react";
import { t } from "../../i18n";
import type { PendingAttachment } from "../../types";
import { IconButton, Textarea } from "../ui";

export function ChatComposer({
  hasMessageBookmarks,
  composerValue,
  busy,
  pendingAttachments,
  composerRef,
  onComposerChange,
  onSubmit,
  onAttachFiles,
  onRemoveAttachment,
  onDropAttachments,
}: {
  hasMessageBookmarks: boolean;
  composerValue: string;
  busy: boolean;
  pendingAttachments: PendingAttachment[];
  composerRef: React.RefObject<HTMLTextAreaElement | null>;
  onComposerChange: (value: string) => void;
  onSubmit: (event: React.FormEvent<HTMLFormElement>) => void;
  onAttachFiles: () => void;
  onRemoveAttachment: (path: string) => void;
  onDropAttachments: (files: FileList) => void;
}) {
  const canSubmit =
    composerValue.trim().length > 0 || pendingAttachments.length > 0;

  function handleKeyDown(event: React.KeyboardEvent<HTMLTextAreaElement>) {
    if (event.key === "Enter" && !event.shiftKey) {
      event.preventDefault();
      if (canSubmit && !busy) {
        event.currentTarget.form?.requestSubmit();
      }
    }
  }

  function handleDrop(event: React.DragEvent<HTMLFormElement>) {
    if (event.dataTransfer.files.length === 0) return;
    event.preventDefault();
    onDropAttachments(event.dataTransfer.files);
  }

  return (
    <div className="codex-composer">
      <div className="codex-composer-layout">
        {hasMessageBookmarks ? (
          <div className="codex-composer-bookmark-spacer" aria-hidden="true" />
        ) : null}
        <div className="codex-composer-shell">
          {pendingAttachments.length > 0 ? (
            <div className="composer-attachments">
              {pendingAttachments.map((attachment) => (
                <span key={attachment.path} className="composer-attachment">
                  <FileText size={14} aria-hidden="true" />
                  <span>{attachment.name}</span>
                  <small>{attachmentDetail(attachment)}</small>
                  <IconButton
                    type="button"
                    size="sm"
                    aria-label={`${t("delete")} ${attachment.name}`}
                    onClick={() => onRemoveAttachment(attachment.path)}
                  >
                    <X size={13} aria-hidden="true" />
                  </IconButton>
                </span>
              ))}
            </div>
          ) : null}
          <form
            className="codex-composer-form"
            onSubmit={onSubmit}
            onDragOver={(event) => event.preventDefault()}
            onDrop={handleDrop}
          >
            <IconButton
              type="button"
              size="md"
              className="codex-attach-btn"
              aria-label={t("addAttachment")}
              title={t("addAttachment")}
              disabled={busy}
              onClick={onAttachFiles}
            >
              <Paperclip size={17} aria-hidden="true" />
            </IconButton>
            <Textarea
              ref={composerRef}
              aria-label={t("askOpenD")}
              value={composerValue}
              rows={1}
              placeholder={t("askOpenD")}
              onChange={(event) => onComposerChange(event.target.value)}
              onKeyDown={handleKeyDown}
            />
            <IconButton
              type="submit"
              size="md"
              className="codex-send-btn"
              aria-label={t("send")}
              disabled={busy || !canSubmit}
            >
              <Send size={17} aria-hidden="true" />
              <span className="sr-only">{t("send")}</span>
            </IconButton>
          </form>
        </div>
      </div>
    </div>
  );
}

function attachmentDetail(attachment: PendingAttachment) {
  const parts = [];
  if (attachment.mime_type) parts.push(attachment.mime_type);
  if (typeof attachment.size === "number") parts.push(formatBytes(attachment.size));
  return parts.join(" - ") || t("pending");
}

function formatBytes(bytes: number) {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}
