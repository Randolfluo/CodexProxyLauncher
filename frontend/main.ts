import "./generated/settings.css";
import "./desktop.css";
import markup from "./generated/settings.html?raw";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { startResizeGrip } from "./resize.ts";

document.querySelector("#app")!.innerHTML = markup;

type Appearance = "System" | "Light" | "Dark";
type Operation = "idle" | "launching" | "confirming" | "cleaning";
type Tone = "neutral" | "working" | "success" | "warning" | "error";
type Status = { text: string; tone: Tone; detail?: string };
type Draft = {
  host: string;
  port: string;
  restartRunning: boolean;
  appearance: Appearance;
  startSilently: boolean;
  closeToTray: boolean;
  launchCodexOnStartup: boolean;
};
type Snapshot = {
  revision: number;
  version: string;
  draft: Draft;
  validation: { host: boolean; port: boolean };
  startup: {
    enabled: boolean;
    canEdit: boolean;
    registeredPath?: string;
    canSwitch: boolean;
    warning?: string;
  };
  settingsWarning?: string;
  save: Status;
  probe: { tcp: Status; http: Status };
  probing: boolean;
  launch: Status;
  launchAt?: number;
  cleanup: Status;
  operation: Operation;
};

const root = document.querySelector<HTMLElement>("#launcher-ui-preview")!;
const desktop = root.querySelector<HTMLElement>(".desktop")!;
const viewport = root.querySelector<HTMLElement>(".settings")!;
const appWindow = getCurrentWindow();
const element = <T extends HTMLElement = HTMLElement>(name: string) => root.querySelector<T>(`[data-ui="${name}"]`)!;
const preference = (name: string) => root.querySelector<HTMLInputElement>(`[data-preference="${name}"]`)!;
const host = element<HTMLInputElement>("host");
const port = element<HTMLInputElement>("port");
const themeChoices = Array.from(root.querySelectorAll<HTMLInputElement>(".themes input"));
const preferences = {
  restart: preference("restart"),
  login: preference("login"),
  silent: preference("silent"),
  autoLaunch: preference("autoLaunch"),
  close: preference("closeToTray"),
};
const testButton = element<HTMLButtonElement>("test");
const launchButton = element<HTMLButtonElement>("launch");
const startupSwitch = element<HTMLButtonElement>("startupSwitch");
const cleanupButton = element<HTMLButtonElement>("cleanup");
const closeButton = element<HTMLButtonElement>("close");
const maximizeButton = element<HTMLButtonElement>("maximize");
const resize = element<HTMLButtonElement>("resize");
const confirmation = element<HTMLDialogElement>("confirmation");
const failure = element<HTMLDialogElement>("failure");
const help = element<HTMLButtonElement>("help");
const helpPopup = element("helpPopup");
const dateFormat = new Intl.DateTimeFormat("sv-SE", { dateStyle: "short", timeStyle: "medium" });

let snapshot: Snapshot | undefined;
let pendingEdit: Promise<void> = Promise.resolve();
let helpTimer = 0;
let updatingStartup = false;

function setStatus(name: string, status: Status) {
  const target = element(name);
  target.textContent = status.text;
  target.dataset.tone = status.tone;
}

function optionalText(name: string, text?: string) {
  const target = element(name);
  target.textContent = text ?? "";
  target.hidden = !text;
}

function commandLabel(button: HTMLButtonElement, label: string) {
  button.setAttribute("aria-label", label);
  button.dataset.tooltip = label;
}

function readDraft(): Draft {
  const selected = themeChoices.find(choice => choice.checked)?.value;
  return {
    host: host.value,
    port: port.value,
    restartRunning: preferences.restart.checked,
    appearance: selected === "dark" ? "Dark" : selected === "light" ? "Light" : "System",
    startSilently: preferences.silent.checked,
    closeToTray: preferences.close.checked,
    launchCodexOnStartup: preferences.autoLaunch.checked,
  };
}

function applySnapshot(next: Snapshot) {
  if (snapshot && next.revision < snapshot.revision) return;
  if (!snapshot) {
    const { draft } = next;
    host.value = draft.host;
    port.value = draft.port;
    preferences.restart.checked = draft.restartRunning;
    preferences.silent.checked = draft.startSilently;
    preferences.close.checked = draft.closeToTray;
    preferences.autoLaunch.checked = draft.launchCodexOnStartup;
    themeChoices.forEach(choice => { choice.checked = choice.value === draft.appearance.toLowerCase(); });
    root.dataset.theme = draft.appearance.toLowerCase();
    root.querySelector(".window-footer span")!.textContent = `version ${next.version}`;
  }
  snapshot = next;
  renderStartup(next.startup);
  optionalText("settingsWarning", next.settingsWarning);

  const invalid = next.validation.host || next.validation.port;
  host.setAttribute("aria-invalid", String(next.validation.host));
  port.setAttribute("aria-invalid", String(next.validation.port));
  optionalText("validation", next.validation.host ? "请输入有效的代理主机名或 IP 地址。"
    : next.validation.port ? "代理端口必须是 1–65535 之间的整数。" : undefined);
  setStatus("save", next.save);
  setStatus("tcp", next.probe.tcp);
  setStatus("http", next.probe.http);
  setStatus("launchStatus", next.launch);
  setStatus("cleanupStatus", next.cleanup);
  optionalText("launchTime", next.launchAt ? dateFormat.format(next.launchAt) : undefined);
  if (next.launchAt) element<HTMLTimeElement>("launchTime").dateTime = new Date(next.launchAt).toISOString();
  element("launchDetails").hidden = !next.launch.detail;
  element("cleanupDetails").hidden = !next.cleanup.detail;

  testButton.disabled = invalid || next.probing;
  testButton.textContent = next.probing ? "检测中…" : "检测代理";
  launchButton.disabled = invalid || next.operation !== "idle";
  const launching = next.operation === "launching";
  launchButton.dataset.busy = String(launching);
  launchButton.textContent = launching ? "正在启动 Codex…" : "使用代理启动 Codex";
  cleanupButton.disabled = next.operation !== "idle";
  cleanupButton.textContent = next.operation === "cleaning" ? "正在清理…" : "清理旧进程…";
  commandLabel(closeButton, preferences.close.checked ? "关闭时最小化到托盘" : "退出启动器");

  if (next.operation !== "confirming" && confirmation.open) confirmation.close("cancel");
}

function showUnexpected(error: unknown) {
  optionalText("settingsWarning", `无法完成操作。\n${String(error)}`);
}

function saveEdit() {
  const draft = readDraft();
  root.dataset.theme = draft.appearance.toLowerCase();
  commandLabel(closeButton, draft.closeToTray ? "关闭时最小化到托盘" : "退出启动器");
  pendingEdit = pendingEdit.then(() => invoke<void>("edit_settings", { draft })).catch(showUnexpected);
}

async function afterEdits<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  await pendingEdit;
  return invoke<T>(command, args);
}

function renderStartup(state: Snapshot["startup"]) {
  preferences.login.checked = state.enabled;
  preferences.login.disabled = updatingStartup || !state.canEdit;
  element("registration").hidden = !state.registeredPath && !state.warning;
  element("registeredLauncher").hidden = !state.registeredPath;
  element("registeredPath").textContent = state.registeredPath ?? "";
  optionalText("registrationNote", state.warning);
  startupSwitch.hidden = !state.canSwitch;
  startupSwitch.disabled = updatingStartup;
}

async function updateStartup(command: string, args: Record<string, unknown>) {
  if (updatingStartup) return;
  updatingStartup = true;
  preferences.login.disabled = true;
  startupSwitch.disabled = true;
  try {
    applySnapshot(await afterEdits<Snapshot>(command, args));
  } catch (error) {
    showUnexpected(error);
  } finally {
    updatingStartup = false;
    if (snapshot) renderStartup(snapshot.startup);
  }
}

async function windowAction(action: string, largeStep = false) {
  await afterEdits("window_action", { action, largeStep });
  if (action === "maximize") await refreshWindowState();
}

async function refreshWindowState() {
  const maximized = await appWindow.isMaximized();
  desktop.dataset.window = maximized ? "maximized" : "normal";
  resize.hidden = maximized;
  commandLabel(maximizeButton, maximized ? "还原窗口" : "最大化窗口");
}

function showDetails(title: string, detail?: string) {
  if (!detail || failure.open || confirmation.open) return;
  failure.querySelector("h2")!.textContent = title;
  element("failureMessage").textContent = detail;
  failure.showModal();
}

function showHelp(visible: boolean) {
  clearTimeout(helpTimer);
  helpPopup.hidden = !visible;
  help.setAttribute("aria-expanded", String(visible));
  if (visible) helpTimer = window.setTimeout(() => showHelp(false), 20_000);
}

async function start() {
  await listen<Snapshot>("launcher-update", event => applySnapshot(event.payload));
  applySnapshot(await invoke<Snapshot>("snapshot"));
  await appWindow.onResized(() => { showHelp(false); void refreshWindowState().catch(showUnexpected); });
  await refreshWindowState();

  for (const input of [host, port]) input.addEventListener("input", saveEdit);
  for (const input of [...themeChoices, preferences.restart, preferences.silent, preferences.autoLaunch, preferences.close]) {
    input.addEventListener("change", saveEdit);
  }
  preferences.login.addEventListener("change", () => {
    void updateStartup("change_startup", { enabled: preferences.login.checked });
  });
  startupSwitch.addEventListener("click", () => {
    const expectedPath = snapshot?.startup.registeredPath;
    if (expectedPath) void updateStartup("switch_startup", { expectedPath });
  });
  launchButton.addEventListener("click", () => void afterEdits("launch_codex").catch(showUnexpected));
  testButton.addEventListener("click", () => void afterEdits("check_proxy").catch(showUnexpected));
  cleanupButton.addEventListener("click", () => {
    void afterEdits<boolean>("request_cleanup").then(requested => {
      if (!requested || confirmation.open) return;
      confirmation.returnValue = "cancel";
      confirmation.showModal();
    }).catch(showUnexpected);
  });
  element("confirmCleanup").addEventListener("click", () => confirmation.close("confirm"));
  element("cancelCleanup").addEventListener("click", () => confirmation.close("cancel"));
  confirmation.addEventListener("close", () => {
    void invoke("confirm_cleanup", { confirmed: confirmation.returnValue === "confirm" }).catch(showUnexpected);
  });
  element("launchDetails").addEventListener("click", () => showDetails("启动失败", snapshot?.launch.detail));
  element("cleanupDetails").addEventListener("click", () => showDetails("清理失败", snapshot?.cleanup.detail));
  element("closeFailure").addEventListener("click", () => failure.close());

  closeButton.addEventListener("click", () => void windowAction("close").catch(showUnexpected));
  maximizeButton.addEventListener("click", () => void windowAction("maximize").catch(showUnexpected));
  element("minimize").addEventListener("click", () => void windowAction("minimize").catch(showUnexpected));
  root.querySelector(".window-name")!.addEventListener("mousedown", event => {
    const mouse = event as MouseEvent;
    if (mouse.button !== 0) return;
    if (mouse.detail === 2) void windowAction("maximize").catch(showUnexpected);
    else void appWindow.startDragging().catch(showUnexpected);
  });
  startResizeGrip(resize, size => invoke("set_window_size", size), showUnexpected);
  resize.addEventListener("dblclick", () => void windowAction("resetSize").catch(showUnexpected));
  resize.addEventListener("keydown", event => {
    if (event.ctrlKey || event.altKey || event.metaKey) return;
    const actions: Record<string, string> = {
      ArrowLeft: "resizeLeft", ArrowRight: "resizeRight", ArrowUp: "resizeUp",
      ArrowDown: "resizeDown", Enter: "resetSize", " ": "resetSize",
    };
    const action = actions[event.key];
    if (!action) return;
    event.preventDefault();
    void windowAction(action, event.shiftKey).catch(showUnexpected);
  });
  help.addEventListener("mouseenter", () => showHelp(true));
  help.addEventListener("mouseleave", () => showHelp(false));
  help.addEventListener("click", () => showHelp(true));
  help.addEventListener("blur", () => showHelp(false));
  viewport.addEventListener("scroll", () => showHelp(false));
  window.addEventListener("blur", () => showHelp(false));
  document.addEventListener("keydown", event => { if (event.key === "Escape") showHelp(false); });
}

void start().catch(showUnexpected);
