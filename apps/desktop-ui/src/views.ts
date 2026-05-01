import { t } from "./i18n";
import type { ErrorEnvelope, PermissionMode } from "./types";

export function section(title: string) {
  const node = el("section", "panel");
  node.append(textBlock(title, "section-title"));
  return node;
}

export function list<T>(items: T[], renderItem: (item: T) => Node) {
  const node = el("div", "list");
  if (items.length === 0) {
    node.append(textBlock(t("empty"), "muted"));
  } else {
    items.forEach((item) => node.append(renderItem(item)));
  }
  return node;
}

export function actionButton(label: string, action: () => void | Promise<void>) {
  const node = button("command", () => {
    void action();
  });
  node.textContent = label;
  return node;
}

export function button(className: string, action: () => void) {
  const node = document.createElement("button");
  node.type = "button";
  node.className = className;
  node.addEventListener("click", action);
  return node;
}

export function input(id: string, value: string) {
  const node = document.createElement("input");
  node.id = id;
  node.value = value;
  return node;
}

export function select(id: string, values: PermissionMode[], selected: PermissionMode) {
  const node = document.createElement("select");
  node.id = id;
  values.forEach((value) => {
    const option = document.createElement("option");
    option.value = value;
    option.textContent = value;
    option.selected = value === selected;
    node.append(option);
  });
  return node;
}

export function textBlock(text: string, className: string) {
  const node = document.createElement("div");
  node.className = className;
  node.textContent = text;
  return node;
}

export function pretty(value: unknown) {
  const node = el("pre", "json");
  node.textContent = typeof value === "string" ? value : JSON.stringify(value, null, 2);
  return node;
}

export function el<K extends keyof HTMLElementTagNameMap>(tag: K, className: string) {
  const node = document.createElement(tag);
  node.className = className;
  return node;
}

export function formatError(error: unknown) {
  if (isErrorEnvelope(error)) {
    return `${error.code}: ${error.message}`;
  }
  return error instanceof Error ? error.message : String(error);
}

function isErrorEnvelope(value: unknown): value is ErrorEnvelope {
  return typeof value === "object"
    && value !== null
    && "code" in value
    && "message" in value
    && typeof (value as ErrorEnvelope).code === "string"
    && typeof (value as ErrorEnvelope).message === "string";
}
