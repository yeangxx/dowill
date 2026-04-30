import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import "./styles.css";

type PermissionMode = "ask" | "plan" | "auto";

interface DesktopAppState {
  app_name: string;
  app_version: string;
  app_identifier: string;
  project_path: string;
  current_session_id?: string;
  model: string;
  permission_mode: PermissionMode;
  logs_dir: string;
  crash_dir: string;
}

interface SessionSummary {
  id: string;
  updated_at: string;
  project_path: string;
  message_count: number;
  model_name: string;
  total_tokens: number;
  cost_usd: number;
}

interface FileEntry {
  path: string;
  name: string;
  directory: boolean;
}

interface RuntimeEvent {
  type: string;
  payload: Record<string, unknown>;
}

const appRoot = document.querySelector<HTMLDivElement>("#app");
if (!appRoot) {
  throw new Error("missing app root");
}
const app = appRoot;

const state = {
  app: undefined as DesktopAppState | undefined,
  sessions: [] as SessionSummary[],
  files: [] as FileEntry[],
  activity: [] as RuntimeEvent[],
  pendingPermission: undefined as RuntimeEvent | undefined,
  currentFile: "",
  fileContent: "",
  draft: "",
};

void boot();

async function boot() {
  state.app = await invoke<DesktopAppState>("get_app_state");
  await refreshSessions();
  await refreshFiles();
  await listen<RuntimeEvent>("opend://runtime-event", (event) => {
    state.activity.push(event.payload);
    if (event.payload.type === "permission_request") {
      state.pendingPermission = event.payload;
    }
    render();
  });
  render();
}

async function refreshSessions() {
  state.sessions = await invoke<SessionSummary[]>("list_sessions");
}

async function refreshFiles(path?: string) {
  state.files = await invoke<FileEntry[]>("list_files", { path });
}

function render() {
  app.innerHTML = `
    <main class="shell">
      <aside class="sidebar">
        <section class="project">
          <div class="label">Project</div>
          <div class="path">${escapeHtml(state.app?.project_path ?? "")}</div>
          <button data-action="new-session">New Session</button>
        </section>
        <section>
          <div class="section-title">Sessions</div>
          <div class="list">
            ${state.sessions.map(renderSession).join("")}
          </div>
        </section>
      </aside>
      <section class="workspace">
        <header class="topbar">
          <input id="model" value="${escapeAttr(state.app?.model ?? "")}" />
          <select id="permission">
            ${option("ask", state.app?.permission_mode)}
            ${option("plan", state.app?.permission_mode)}
            ${option("auto", state.app?.permission_mode)}
          </select>
          <button data-action="save-settings">Save</button>
          <button data-action="stop">Stop</button>
        </header>
        <section class="chat">
          <div class="activity">${state.activity.map(renderActivity).join("")}</div>
          ${renderPermission()}
          <form id="composer">
            <textarea id="message" rows="4" placeholder="Ask OpenD"></textarea>
            <button>Send</button>
          </form>
        </section>
      </section>
      <aside class="inspector">
        <section>
          <div class="section-title">Files</div>
          <div class="list">${state.files.map(renderFile).join("")}</div>
        </section>
        <section class="editor">
          <div class="section-title">${escapeHtml(state.currentFile || "Editor")}</div>
          <textarea id="file-content">${escapeHtml(state.fileContent)}</textarea>
          <div class="row">
            <button data-action="preview-diff">Diff</button>
            <button data-action="save-file">Save</button>
          </div>
        </section>
      </aside>
    </main>
  `;

  app.querySelector("#composer")?.addEventListener("submit", onSubmit);
  app.querySelector('[data-action="new-session"]')?.addEventListener("click", newSession);
  app.querySelector('[data-action="stop"]')?.addEventListener("click", () => invoke("stop_generation"));
  app.querySelector('[data-action="save-settings"]')?.addEventListener("click", saveSettings);
  app.querySelector('[data-action="preview-diff"]')?.addEventListener("click", previewDiff);
  app.querySelector('[data-action="save-file"]')?.addEventListener("click", saveFile);
  app.querySelectorAll<HTMLElement>("[data-session]").forEach((item) => {
    item.addEventListener("click", () => resumeSession(item.dataset.session ?? ""));
  });
  app.querySelectorAll<HTMLElement>("[data-file]").forEach((item) => {
    item.addEventListener("click", () => openFile(item.dataset.file ?? "", item.dataset.directory === "true"));
  });
  app.querySelector('[data-permission="allow"]')?.addEventListener("click", () => respondPermission(true, false));
  app.querySelector('[data-permission="always"]')?.addEventListener("click", () => respondPermission(true, true));
  app.querySelector('[data-permission="deny"]')?.addEventListener("click", () => respondPermission(false, false));
}

async function onSubmit(event: Event) {
  event.preventDefault();
  const textarea = app.querySelector<HTMLTextAreaElement>("#message");
  const message = textarea?.value.trim() ?? "";
  if (!message) return;
  textarea!.value = "";
  await invoke("send_message", { input: { message } });
}

async function newSession() {
  await invoke("new_session");
  state.app = await invoke<DesktopAppState>("get_app_state");
  await refreshSessions();
  render();
}

async function resumeSession(id: string) {
  await invoke("resume_session", { id });
  state.app = await invoke<DesktopAppState>("get_app_state");
  render();
}

async function openFile(path: string, directory: boolean) {
  if (directory) {
    await refreshFiles(path);
  } else {
    const file = await invoke<{ path: string; content: string }>("read_file", { path });
    state.currentFile = file.path;
    state.fileContent = file.content;
  }
  render();
}

async function previewDiff() {
  const content = app.querySelector<HTMLTextAreaElement>("#file-content")?.value ?? "";
  const result = await invoke<{ diff: string }>("preview_diff", {
    path: state.currentFile,
    content,
  });
  state.activity.push({ type: "diff_preview", payload: { text: result.diff } });
  render();
}

async function saveFile() {
  const content = app.querySelector<HTMLTextAreaElement>("#file-content")?.value ?? "";
  await invoke("save_file", { path: state.currentFile, content });
  state.fileContent = content;
  render();
}

async function saveSettings() {
  const model = app.querySelector<HTMLInputElement>("#model")?.value;
  const permissionMode = app.querySelector<HTMLSelectElement>("#permission")?.value as PermissionMode;
  state.app = await invoke<DesktopAppState>("update_settings", {
    input: { model, permission_mode: permissionMode },
  });
  render();
}

async function respondPermission(allow: boolean, alwaysAllowSession: boolean) {
  const payload = state.pendingPermission?.payload as { id?: string } | undefined;
  const requestId = payload?.id;
  if (!requestId) return;
  await invoke("respond_permission", {
    input: { request_id: requestId, allow, always_allow_session: alwaysAllowSession },
  });
  state.pendingPermission = undefined;
  render();
}

function renderSession(session: SessionSummary) {
  return `<button class="item" data-session="${escapeAttr(session.id)}">
    <span>${escapeHtml(session.id.slice(0, 8))}</span>
    <small>${session.message_count} messages</small>
  </button>`;
}

function renderFile(file: FileEntry) {
  return `<button class="item" data-file="${escapeAttr(file.path)}" data-directory="${file.directory}">
    <span>${file.directory ? "▸" : "•"} ${escapeHtml(file.name)}</span>
  </button>`;
}

function renderActivity(event: RuntimeEvent) {
  const text = event.type === "text_delta"
    ? String((event.payload as { text?: string }).text ?? "")
    : JSON.stringify(event.payload);
  return `<div class="event"><strong>${escapeHtml(event.type)}</strong><pre>${escapeHtml(text)}</pre></div>`;
}

function renderPermission() {
  if (!state.pendingPermission) return "";
  const payload = state.pendingPermission.payload as {
    action?: unknown;
    context?: { summary?: string };
    dangerous?: boolean;
    reason?: string;
    risk?: string;
  };
  const summary = payload.context?.summary ?? JSON.stringify(payload.action ?? {});
  const risk = payload.risk ?? "unknown";
  const reason = payload.reason ?? "";
  return `<div class="permission">
    <span>Permission required</span>
    <strong>${escapeHtml(risk)}${payload.dangerous ? " dangerous" : ""}</strong>
    <pre>${escapeHtml(summary)}</pre>
    ${reason ? `<small>${escapeHtml(reason)}</small>` : ""}
    <button data-permission="allow">Allow</button>
    <button data-permission="always">Always</button>
    <button data-permission="deny">Deny</button>
  </div>`;
}

function option(value: PermissionMode, selected?: PermissionMode) {
  return `<option value="${value}" ${value === selected ? "selected" : ""}>${value}</option>`;
}

function escapeHtml(value: string) {
  return value.replace(/[&<>"']/g, (char) => ({
    "&": "&amp;",
    "<": "&lt;",
    ">": "&gt;",
    '"': "&quot;",
    "'": "&#039;",
  })[char] ?? char);
}

function escapeAttr(value: string) {
  return escapeHtml(value);
}
