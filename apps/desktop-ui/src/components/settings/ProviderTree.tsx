import { ChevronRight, Plus, Trash2 } from "lucide-react";
import { t } from "../../i18n";
import type { ProviderDraft, ModelVariantDraft } from "../../types";

export type TreeSelection =
  | { kind: "provider"; name: string }
  | { kind: "model"; providerName: string; modelName: string }
  | undefined;

export function ProviderTree({
  providers,
  activeProvider,
  activeModel,
  selection,
  expandedProviders,
  onSelect,
  onToggleExpand,
  onAddProvider,
  onAddModel,
  onDeleteProvider,
  onDeleteModel,
}: {
  providers: ProviderDraft[];
  activeProvider?: string;
  activeModel?: string;
  selection: TreeSelection;
  expandedProviders: Set<string>;
  onSelect: (sel: TreeSelection) => void;
  onToggleExpand: (name: string) => void;
  onAddProvider: () => void;
  onAddModel: (providerName: string) => void;
  onDeleteProvider: (name: string) => void;
  onDeleteModel: (providerName: string, modelName: string) => void;
}) {
  return (
    <div className="provider-tree">
      <div className="provider-tree-header">
        <span className="item-title">{t("providers")}</span>
        <button type="button" className="tree-add-btn" onClick={onAddProvider} title={t("addProvider")}>
          <Plus size={14} />
        </button>
      </div>
      {providers.length === 0 ? (
        <div className="muted">{t("noProviders")}</div>
      ) : (
        <ul className="tree-list">
          {providers.map((provider) => (
            <ProviderNode
              key={provider.name}
              provider={provider}
              isActive={provider.name === activeProvider}
              activeModel={provider.name === activeProvider ? activeModel : undefined}
              selection={selection}
              expanded={expandedProviders.has(provider.name)}
              onSelect={onSelect}
              onToggleExpand={() => onToggleExpand(provider.name)}
              onAddModel={() => onAddModel(provider.name)}
              onDeleteProvider={() => onDeleteProvider(provider.name)}
              onDeleteModel={(modelName) => onDeleteModel(provider.name, modelName)}
            />
          ))}
        </ul>
      )}
    </div>
  );
}

function ProviderNode({
  provider,
  isActive,
  activeModel,
  selection,
  expanded,
  onSelect,
  onToggleExpand,
  onAddModel,
  onDeleteProvider,
  onDeleteModel,
}: {
  provider: ProviderDraft;
  isActive: boolean;
  activeModel?: string;
  selection: TreeSelection;
  expanded: boolean;
  onSelect: (sel: TreeSelection) => void;
  onToggleExpand: () => void;
  onAddModel: () => void;
  onDeleteProvider: () => void;
  onDeleteModel: (modelName: string) => void;
}) {
  const isSelected =
    selection?.kind === "provider" && selection.name === provider.name;

  return (
    <li className={`tree-node provider-node ${isActive ? "active" : ""}`}>
      <div className={`tree-row ${isSelected ? "selected" : ""}`}>
        <button
          type="button"
          className="tree-expand-btn"
          onClick={onToggleExpand}
          aria-expanded={expanded}
        >
          <ChevronRight
            size={14}
            className={expanded ? "expanded" : ""}
          />
        </button>
        <button
          type="button"
          className="tree-label"
          onClick={() => onSelect({ kind: "provider", name: provider.name })}
        >
          <span className="tree-provider-name">{provider.name}</span>
          <span className="tree-badge">{provider.models.length}</span>
        </button>
        <button
          type="button"
          className="tree-delete-btn"
          onClick={onDeleteProvider}
          title={t("deleteProvider")}
        >
          <Trash2 size={12} />
        </button>
      </div>
      {expanded && (
        <ul className="tree-list tree-sub-list">
          {provider.models.map((model) => (
            <ModelNode
              key={model.name}
              model={model}
              isActive={model.name === activeModel}
              isSelected={
                selection?.kind === "model" &&
                selection.providerName === provider.name &&
                selection.modelName === model.name
              }
              onSelect={() =>
                onSelect({
                  kind: "model",
                  providerName: provider.name,
                  modelName: model.name,
                })
              }
              onDelete={() => onDeleteModel(model.name)}
            />
          ))}
          <li className="tree-node">
            <button
              type="button"
              className="tree-add-model-btn"
              onClick={onAddModel}
            >
              <Plus size={12} />
              <span>{t("addModel")}</span>
            </button>
          </li>
        </ul>
      )}
    </li>
  );
}

function ModelNode({
  model,
  isActive,
  isSelected,
  onSelect,
  onDelete,
}: {
  model: ModelVariantDraft;
  isActive: boolean;
  isSelected: boolean;
  onSelect: () => void;
  onDelete: () => void;
}) {
  return (
    <li className={`tree-node model-node ${isActive ? "active" : ""}`}>
      <div className={`tree-row ${isSelected ? "selected" : ""}`}>
        <span className="tree-indent" />
        <button
          type="button"
          className="tree-label"
          onClick={onSelect}
        >
          {model.name}
        </button>
        <button
          type="button"
          className="tree-delete-btn"
          onClick={onDelete}
          title={t("deleteModel")}
        >
          <Trash2 size={12} />
        </button>
      </div>
    </li>
  );
}
