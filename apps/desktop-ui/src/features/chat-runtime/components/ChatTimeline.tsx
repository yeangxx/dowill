import type { RuntimeProjectionState } from "../domain/run-state";
import { selectTimelineRows } from "../store/timeline-selectors";

export function ChatTimeline({
  runtime,
}: {
  runtime: RuntimeProjectionState;
}) {
  const rows = selectTimelineRows(runtime);

  return (
    <section className="chat-runtime-timeline" aria-label="Chat timeline">
      {rows.length === 0 ? (
        <div className="muted">No runtime events yet.</div>
      ) : (
        rows.map((row, index) => {
          const previous = index > 0 ? rows[index - 1] : undefined;
          const showGroupLabel = previous?.groupLabel !== row.groupLabel;

          return (
            <div key={row.id} className="chat-runtime-entry">
              {showGroupLabel ? (
                <div className="chat-runtime-group-label">{row.groupLabel}</div>
              ) : null}
              <article
                data-event-type={row.type}
                className={`chat-runtime-card chat-runtime-card-${row.kind} chat-runtime-card-status-${row.status} chat-runtime-card-accent-${row.accent} chat-runtime-card-emphasis-${row.emphasis}`}
              >
                <div className="chat-runtime-card-rail" aria-hidden="true" />
                <div className="chat-runtime-card-body">
                  <header className="chat-runtime-card-header">
                    <div className="chat-runtime-card-heading">
                      <div className="chat-runtime-card-tags">
                        <span className="chat-runtime-card-badge">{row.badge}</span>
                        <span className="chat-runtime-card-stage">{row.stageLabel}</span>
                      </div>
                      <strong>{row.title}</strong>
                    </div>
                    <small>{row.timestamp ?? row.type}</small>
                  </header>
                  {row.meta && row.emphasis !== "tertiary" ? (
                    <div className="chat-runtime-card-meta">{row.meta}</div>
                  ) : null}
                  {row.detailSummary ? (
                    <div className="chat-runtime-card-detail-block">
                      <p className="chat-runtime-card-detail">{row.detailSummary}</p>
                      {row.canExpand ? (
                        <span className="chat-runtime-card-detail-hint">Expanded view soon</span>
                      ) : null}
                    </div>
                  ) : null}
                </div>
              </article>
            </div>
          );
        })
      )}
    </section>
  );
}
