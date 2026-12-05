import { execFileSync } from "node:child_process";
import { readdir, readFile, writeFile } from "node:fs/promises";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("../", import.meta.url));
const arch = process.env.TAURI_ENV_ARCH === "aarch64" || process.arch === "arm64" ? "aarch64" : "x86_64";
const target = `${arch}-pc-windows-msvc`;
const meta = JSON.parse(execFileSync("cargo", [
  "metadata", "--locked", "--format-version", "1", "--filter-platform", target,
  "--manifest-path", "src-tauri/Cargo.toml", "--features", "tauri/custom-protocol",
], { cwd: root, encoding: "utf8", maxBuffer: 16 * 1024 * 1024 }));
const packages = new Map(meta.packages.map(pkg => [pkg.id, pkg]));
const nodes = new Map(meta.resolve.nodes.map(node => [node.id, node]));

const runtime = new Set();
const pending = [meta.resolve.root];
while (pending.length) {
  const id = pending.pop();
  if (runtime.has(id)) continue;
  const pkg = packages.get(id);
  if (pkg.targets.some(item => item.kind.includes("proc-macro"))) continue;
  runtime.add(id);
  for (const dependency of nodes.get(id).deps) {
    if (dependency.dep_kinds.some(kind => kind.kind === null)) pending.push(dependency.pkg);
  }
}
runtime.delete(meta.resolve.root);

const metadata = [...runtime].map(id => packages.get(id)).map(pkg => ({
  name: `${pkg.name} ${pkg.version}`,
  directory: dirname(pkg.manifest_path),
  license: pkg.license,
  licenseFile: pkg.license_file,
}));
const apiDirectory = resolve(root, "node_modules/@tauri-apps/api");
const api = JSON.parse(await readFile(resolve(apiDirectory, "package.json"), "utf8"));
metadata.push({ name: `${api.name} ${api.version}`, directory: apiDirectory, license: api.license });
metadata.sort((a, b) => a.name.localeCompare(b.name, "en"));

const licenseTexts = new Map();
for (const pkg of metadata) {
  const candidates = (await readdir(pkg.directory, { withFileTypes: true }))
    .filter(entry => entry.isFile() && /^(license|notice|copying)(\b|_)/i.test(entry.name))
    .map(entry => entry.name);
  if (pkg.licenseFile) candidates.push(pkg.licenseFile);
  for (const name of new Set(candidates.sort())) {
    const content = (await readFile(resolve(pkg.directory, name), "utf8")).replace(/\r\n/g, "\n").trim();
    if (!content) continue;
    const label = `${pkg.name} / ${name}`;
    if (licenseTexts.has(content)) licenseTexts.get(content).push(label);
    else licenseTexts.set(content, [label]);
  }
}

const inventory = metadata.map(pkg => `  ${pkg.name} — ${pkg.license ?? pkg.licenseFile ?? "see license text"}`);
const licenses = [...licenseTexts].map(([text, labels]) => `${labels.join("\n")}\n\n${text}`);
await writeFile(resolve(root, "dist/third-party-licenses.txt"),
  `Codex Proxy Launcher — third-party notices\n\nRuntime dependency inventory (${target})\n${inventory.join("\n")}\n\nLicense texts supplied by the dependency packages\n\n${licenses.join("\n\n==========\n\n")}\n`);
