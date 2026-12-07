import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";
import { composeUi } from "../../scripts/compose-ui.mjs";
import { draggedSize } from "../../frontend/resize.ts";

const preview = await readFile(new URL("../../docs/ui-preview.html", import.meta.url), "utf8");
const manifest = JSON.parse(await readFile(new URL("../../package.json", import.meta.url), "utf8"));
const { html, trayHtml, css } = composeUi(preview);

test("the desktop uses the preview's settings, controls, dialogs and theme styles", () => {
  for (const element of [
    "host", "port", "test", "launch", "launchTime", "cleanup", "cleanupDetails", "confirmation", "cancelCleanup",
    "confirmCleanup", "settingsWarning", "failureMessage", "minimize", "maximize", "close", "resize",
    "registration", "registeredPath", "registrationNote", "startupSwitch",
  ]) {
    assert.match(html, new RegExp(`data-ui="${element}"`));
  }
  assert.match(html, new RegExp(`>version ${manifest.version.replaceAll(".", "\\.")}</span>`));
  assert.match(html, /data-ui="cancelCleanup"[^>]+autofocus/);
  assert.match(css, /\[data-theme="dark"\]/);
  assert.match(css, /@container \(max-width: 395px\)/);
  assert.doesNotMatch(html, /<script|data-ui="scene"|data-ui="trayMenu"/);
});

test("the preview can switch its example login registration to this copy", () => {
  assert.match(html, /data-ui="startupSwitch" hidden>将登录自启切换到此版本/);
  assert.match(preview, /ui\.startupSwitch\.addEventListener\("click", \(\) => \{\s*state\.oldStartup = false;/);
  assert.match(preview, /ui\.startupSwitch\.hidden = !state\.oldStartup/);
  assert.match(css, /\.registration-note \{[^}]*overflow-wrap: anywhere/);
  assert.doesNotMatch(css, /\.registration-note \{[^}]*white-space: pre-line/);
});

test("the real tray window reuses only the interactive tray menu from the preview", () => {
  const menu = preview.match(/<!-- BEGIN TRAY MENU -->([\s\S]*?)<!-- END TRAY MENU -->/)[1].trim();
  assert.ok(trayHtml.includes(menu));
  assert.match(trayHtml, /data-tray-popup/);
  for (const control of ["trayProtocol", "trayEndpoint", "trayLaunch", "traySettings", "trayExit"]) {
    assert.ok(trayHtml.includes('data-ui="' + control + '"'), control);
  }
  assert.doesNotMatch(trayHtml, /data-ui="(?:trayToggle|scene|window)"/);
  assert.match(css, /\.tray-menu \{[^}]*var\(--launcher-menu\)/);
});

test("the shared fragment has unique ids and resolvable accessible label references", () => {
  const ids = [...html.matchAll(/\bid="([^"]+)"/g)].map(match => match[1]);
  assert.equal(new Set(ids).size, ids.length);
  for (const reference of html.matchAll(/\b(?:for|aria-labelledby|aria-describedby|aria-controls)="([^"]+)"/g)) {
    for (const id of reference[1].split(/\s+/)) assert.ok(ids.includes(id), `Missing accessible reference ${id}`);
  }
});

test("a missing or ambiguous shared marker fails the build", () => {
  assert.throws(() => composeUi(preview.replace("BEGIN SETTINGS DIALOGS", "removed")), /SETTINGS DIALOGS/);
  assert.throws(() => composeUi(preview + "<!-- END SETTINGS STYLES -->"), /SETTINGS STYLES/);
  assert.throws(() => composeUi(preview.replace("END TRAY MENU", "removed")), /TRAY MENU/);
});

test("the desktop resize grip tracks both dimensions from the original screen position", () => {
  const start = { width: 680, height: 720, screenX: 850, screenY: 780 };
  assert.deepEqual(draggedSize(start, { screenX: 546, screenY: 733 }), { width: 376, height: 673 });
  assert.deepEqual(draggedSize(start, { screenX: 882, screenY: 810 }), { width: 712, height: 750 });
});
