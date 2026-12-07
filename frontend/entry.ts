import { getCurrentWindow } from "@tauri-apps/api/window";

if (getCurrentWindow().label === "tray") {
  void import("./tray.ts");
} else {
  void import("./main.ts");
}
