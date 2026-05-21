import type React from "react";
import { X } from "lucide-react";
import { t } from "../../i18n";
import { IconButton } from "../ui";
import type { RuntimeHeaderTab } from "./RunSummaryDetails";

export function RuntimeDocumentPanel({
  tab,
  filesPanel,
  changesPanel,
  terminalPanel,
  onClose,
}: {
  tab?: RuntimeHeaderTab;
  filesPanel?: React.ReactNode;
  changesPanel?: React.ReactNode;
  terminalPanel?: React.ReactNode;
  onClose: () => void;
}) {
  const panel = runtimeDocumentPanel(tab, {
    filesPanel,
    changesPanel,
    terminalPanel,
  });
  const title = tab ? runtimeDocumentTitle(tab) : undefined;
  if (!panel || !title || !tab) return null;

  return (
    <section
      className={`runtime-document-panel runtime-document-panel-${tab}`}
      aria-label={title}
    >
      <div className="runtime-document-panel-header">
        <strong>{title}</strong>
        <IconButton
          type="button"
          size="sm"
          aria-label={t("close")}
          onClick={onClose}
        >
          <X size={14} aria-hidden="true" />
        </IconButton>
      </div>
      <div className="runtime-document-panel-body">
        {panel}
      </div>
    </section>
  );
}

function runtimeDocumentPanel(
  tab: RuntimeHeaderTab | undefined,
  panels: {
    filesPanel?: React.ReactNode;
    changesPanel?: React.ReactNode;
    terminalPanel?: React.ReactNode;
  },
) {
  if (tab === "files") return panels.filesPanel;
  if (tab === "changes") return panels.changesPanel;
  if (tab === "terminal") return panels.terminalPanel;
  return null;
}

function runtimeDocumentTitle(tab: RuntimeHeaderTab) {
  if (tab === "files") return t("files");
  if (tab === "changes") return t("changes");
  return t("terminal");
}
