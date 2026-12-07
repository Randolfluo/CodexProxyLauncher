import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import "./generated/settings.css";
import "./tray.css";
import markup from "./generated/tray.html?raw";

type TrayState = {
  revision: number;
  appearance: "System" | "Light" | "Dark";
  endpoint: string | null;
  launching: boolean;
  canLaunch: boolean;
  canExit: boolean;
};

document.querySelector("#app")!.innerHTML = markup;
const root = document.querySelector<HTMLElement>("#launcher-ui-preview")!;
const menu = root.querySelector<HTMLElement>('[data-ui="trayMenu"]')!;
const protocol = menu.querySelector<HTMLElement>('[data-ui="trayProtocol"]')!;
const endpoint = menu.querySelector<HTMLElement>('[data-ui="trayEndpoint"]')!;
const launch = menu.querySelector<HTMLButtonElement>('[data-ui="trayLaunch"]')!;
const launchText = launch.querySelector<HTMLElement>('[data-ui="trayLaunchText"]')!;
const settings = menu.querySelector<HTMLButtonElement>('[data-ui="traySettings"]')!;
const exit = menu.querySelector<HTMLButtonElement>('[data-ui="trayExit"]')!;
const launchLabel = launchText.textContent!;
const actions = [launch, settings, exit];
let revision = -1;
let currentHeight = 0;

function render(state: TrayState) {
  if (state.revision < revision) return;
  revision = state.revision;
  root.dataset.theme = state.appearance.toLowerCase();
  protocol.hidden = !state.endpoint;
  endpoint.textContent = state.endpoint ?? "请在设置中修正代理地址";
  endpoint.title = endpoint.textContent;
  launchText.textContent = state.launching ? "正在启动 Codex…" : launchLabel;
  launch.disabled = !state.canLaunch;
  exit.disabled = !state.canExit;
  if (document.activeElement instanceof HTMLButtonElement && document.activeElement.disabled) {
    actions.find(button => !button.disabled)?.focus();
  }
}

function measure() {
  const height = Math.ceil(menu.getBoundingClientRect().height);
  if (height > 0 && height !== currentHeight) {
    currentHeight = height;
    void invoke("tray_ready", { height }).catch(console.error);
  }
}

function act(action: "launch" | "settings" | "exit" | "dismiss") {
  void invoke("tray_action", { action }).catch(console.error);
}

async function start() {
  await listen<TrayState>("tray-update", event => render(event.payload));
  render(await invoke<TrayState>("tray_snapshot"));
  new ResizeObserver(measure).observe(menu);
  measure();

  launch.addEventListener("click", () => act("launch"));
  settings.addEventListener("click", () => act("settings"));
  exit.addEventListener("click", () => act("exit"));
  window.addEventListener("focus", () => actions.find(button => !button.disabled)?.focus());
  document.addEventListener("contextmenu", event => event.preventDefault());
  document.addEventListener("keydown", event => {
    if (event.key === "Escape") {
      event.preventDefault();
      act("dismiss");
      return;
    }
    if (!["ArrowUp", "ArrowDown", "Home", "End"].includes(event.key)) return;
    event.preventDefault();
    const enabled = actions.filter(button => !button.disabled);
    const active = enabled.findIndex(button => button === document.activeElement);
    const direction = event.key === "ArrowUp" ? -1 : 1;
    let next = active < 0 ? 0 : (active + direction + enabled.length) % enabled.length;
    if (event.key === "Home") next = 0;
    if (event.key === "End" || (active < 0 && event.key === "ArrowUp")) next = enabled.length - 1;
    enabled[next]?.focus();
  });
}

void start().catch(console.error);
