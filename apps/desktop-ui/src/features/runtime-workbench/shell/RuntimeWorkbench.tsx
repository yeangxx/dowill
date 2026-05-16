import type React from "react";

export function RuntimeWorkbench({
  sidebar,
  topbar,
  document,
  inspector,
  actions,
  overlays,
  settings,
}: {
  sidebar: React.ReactNode;
  topbar: React.ReactNode;
  document: React.ReactNode;
  inspector?: React.ReactNode;
  actions?: React.ReactNode;
  overlays?: React.ReactNode;
  settings?: React.ReactNode;
}) {
  return (
    <main className="cockpit-shell runtime-workbench-shell">
      {sidebar}
      <section className="cockpit-main runtime-workbench-main" aria-label="Task workspace">
        {topbar}
        <section className="runtime-workbench-content">
          {document}
        </section>
        {overlays}
      </section>
      {inspector}
      {actions}
      {settings}
    </main>
  );
}
