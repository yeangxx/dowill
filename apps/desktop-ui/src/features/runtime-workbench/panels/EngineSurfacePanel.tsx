import { AlertTriangle, Cpu, ShieldCheck } from "lucide-react";
import { t } from "../../../i18n";
import type { RuntimeSurface, RuntimeTool } from "../../../types";
import { Badge } from "../../../components/ui";
import type { RunTraceView } from "../../chat-runtime";

export function EngineSurfacePanel({
  surface,
  trace,
}: {
  surface?: RuntimeSurface;
  trace?: RunTraceView;
}) {
  if (!surface) {
    return (
      <div className="runtime-empty-state">
        <Cpu size={18} aria-hidden="true" />
        <span>{t("empty")}</span>
      </div>
    );
  }

  const activeToolNames = activeTraceToolNames(trace, surface.tools);

  return (
    <div className="runtime-engine-surface">
      <section className="runtime-surface-section">
        <div className="runtime-section-heading">
          <span>{t("engines")}</span>
          <Badge tone="neutral">{surface.engines.length}</Badge>
        </div>
        <div className="runtime-engine-grid">
          {surface.engines.map((engine) => (
            <article className="runtime-engine-row" key={engine.id}>
              <div className="runtime-engine-title">
                <Cpu size={15} aria-hidden="true" />
                <span>{engine.display_name}</span>
              </div>
              <div className="runtime-engine-meta">
                <Badge tone={engine.health === "healthy" ? "success" : "warning"}>
                  {engine.health}
                </Badge>
                <span>{engine.kind}</span>
                <span>{engine.version}</span>
              </div>
              <div className="runtime-engine-capabilities">
                {engine.capabilities.map((capability) => (
                  <Badge key={capability} tone="neutral">
                    {capability}
                  </Badge>
                ))}
              </div>
            </article>
          ))}
        </div>
      </section>

      <section className="runtime-surface-section">
        <div className="runtime-section-heading">
          <span>{t("tools")}</span>
          <Badge tone="neutral">{surface.tools.length}</Badge>
        </div>
        <div className="runtime-tool-list">
          {surface.tools.map((tool) => (
            <RuntimeToolRow
              key={tool.name}
              tool={tool}
              active={activeToolNames.has(tool.name)}
            />
          ))}
        </div>
      </section>

      {surface.internal_actions.length > 0 ? (
        <section className="runtime-surface-section">
          <div className="runtime-section-heading">
            <span>{t("actions")}</span>
            <Badge tone="neutral">{surface.internal_actions.length}</Badge>
          </div>
          <div className="runtime-internal-actions">
            {surface.internal_actions.map((action) => (
              <span className="runtime-internal-action" key={action.name}>
                {action.name}
                {action.owner_display_name ? (
                  <small>{action.owner_display_name}</small>
                ) : null}
              </span>
            ))}
          </div>
        </section>
      ) : null}

      {surface.conflicts.length > 0 ? (
        <section className="runtime-surface-section runtime-conflict-section">
          <div className="runtime-section-heading">
            <span>{t("problems")}</span>
            <Badge tone="warning">{surface.conflicts.length}</Badge>
          </div>
          {surface.conflicts.map((conflict) => (
            <div className="runtime-conflict-row" key={`${conflict.tool_name}:${conflict.skipped_owner}`}>
              <AlertTriangle size={15} aria-hidden="true" />
              <span>{conflict.tool_name}</span>
              <small>
                {conflict.existing_owner} / {conflict.skipped_owner}
              </small>
            </div>
          ))}
        </section>
      ) : null}
    </div>
  );
}

function RuntimeToolRow({
  tool,
  active,
}: {
  tool: RuntimeTool;
  active: boolean;
}) {
  return (
    <article className={active ? "runtime-tool-row is-active" : "runtime-tool-row"}>
      <div className="runtime-tool-main">
        <span className="runtime-tool-name">{tool.name}</span>
        <span className="runtime-tool-owner">{tool.owner_display_name}</span>
      </div>
      <div className="runtime-tool-meta">
        <Badge tone={permissionTone(tool.permission_level)}>
          <ShieldCheck size={12} aria-hidden="true" />
          {tool.permission_level}
        </Badge>
        <Badge tone="neutral">{tool.visibility}</Badge>
        <Badge tone="neutral">{tool.owner_kind}</Badge>
        {active ? <Badge tone="accent">{t("running")}</Badge> : null}
      </div>
      {tool.capability_tags.length > 0 || tool.side_effects.length > 0 ? (
        <div className="runtime-tool-capabilities">
          {tool.capability_tags.map((tag) => (
            <Badge key={`capability:${tag}`} tone="neutral">
              {tag}
            </Badge>
          ))}
          {tool.side_effects.map((effect) => (
            <Badge key={`effect:${effect}`} tone="neutral">
              {effect}
            </Badge>
          ))}
        </div>
      ) : null}
      {tool.description ? (
        <p className="runtime-tool-description">{tool.description}</p>
      ) : null}
    </article>
  );
}

function permissionTone(permission: RuntimeTool["permission_level"]) {
  if (permission === "execute") return "warning";
  if (permission === "write") return "danger";
  return "success";
}

function activeTraceToolNames(trace: RunTraceView | undefined, tools: RuntimeTool[]) {
  const names = new Set<string>();
  if (!trace) return names;
  const haystack = [...trace.steps, ...trace.permissions, trace.finalStep]
    .filter(Boolean)
    .map((step) => `${step?.title ?? ""} ${step?.target ?? ""} ${step?.detail ?? ""}`)
    .join(" ")
    .toLowerCase();
  for (const tool of tools) {
    if (haystack.includes(tool.name.toLowerCase())) {
      names.add(tool.name);
    }
  }
  return names;
}
