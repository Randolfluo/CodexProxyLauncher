import { mkdir, readFile, writeFile } from "node:fs/promises";
import { pathToFileURL } from "node:url";

function markedBlock(html, name) {
  const begin = `<!-- BEGIN ${name} -->`;
  const end = `<!-- END ${name} -->`;
  const startIndex = html.indexOf(begin);
  const endIndex = html.indexOf(end);
  if (startIndex < 0 || endIndex < startIndex || startIndex !== html.lastIndexOf(begin) || endIndex !== html.lastIndexOf(end)) {
    throw new Error(`Expected exactly one ${name} block in docs/ui-preview.html`);
  }
  return html.slice(startIndex + begin.length, endIndex).trim();
}

export function composeUi(preview) {
  const settings = markedBlock(preview, "SETTINGS WINDOW");
  const dialogs = markedBlock(preview, "SETTINGS DIALOGS");
  const tray = markedBlock(preview, "TRAY MENU");
  const style = markedBlock(preview, "SETTINGS STYLES").match(/^<style>([\s\S]*)<\/style>$/);
  if (!style) throw new Error("Expected shared styles to be inside a style element");
  return {
    html: `<div id="launcher-ui-preview" data-desktop data-theme="system" lang="zh-CN">
      <div class="desktop" data-window="normal">${settings}</div>
      ${dialogs}
    </div>\n`,
    trayHtml: `<div id="launcher-ui-preview" data-tray-popup data-theme="system" lang="zh-CN">${tray}</div>\n`,
    css: style[1].trim() + "\n",
  };
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const preview = await readFile(new URL("../docs/ui-preview.html", import.meta.url), "utf8");
  const output = new URL("../frontend/generated/", import.meta.url);
  const { html, trayHtml, css } = composeUi(preview);
  await mkdir(output, { recursive: true });
  await Promise.all([
    writeFile(new URL("settings.html", output), html),
    writeFile(new URL("settings.css", output), css),
    writeFile(new URL("tray.html", output), trayHtml),
  ]);
}
