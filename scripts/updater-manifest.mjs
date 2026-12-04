// Rebuild a release's updater manifest (latest.json) after every build job in
// release.yml has uploaded its files.
//
// Each build job downloads latest.json, adds its own platforms and uploads it
// again. Two jobs that finish together can both download it before either
// uploads, and the later upload drops the other's platforms: v0.2.55 shipped
// without Windows that way. This rebuilds every platform's entry from its
// installer and that installer's .sig file.
//
// A platform whose .sig is gone keeps the entry latest.json already has. The
// release workflow deletes .sig files at the end, so re-running one build
// later re-uploads only that build's .sig. A platform with neither fails.
//
// Usage: node scripts/updater-manifest.mjs <dir>
// <dir> holds latest.json, the release's .sig files, and assets.json from
// `gh release view <tag> --json assets`. latest.json is rewritten in place.
import { readFile, writeFile } from "node:fs/promises";
import { join } from "node:path";

// Installer name ending -> the platform keys tauri-action writes for it.
const platforms = [
  ["_x64-setup.exe", ["windows-x86_64", "windows-x86_64-nsis"]],
  ["_amd64.AppImage", ["linux-x86_64", "linux-x86_64-appimage"]],
  ["_amd64.deb", ["linux-x86_64-deb"]],
  [
    "_universal.app.tar.gz",
    [
      "darwin-aarch64",
      "darwin-x86_64",
      "darwin-universal",
      "darwin-aarch64-app",
      "darwin-x86_64-app",
      "darwin-universal-app",
    ],
  ],
];

async function readSignature(path) {
  try {
    return await readFile(path, "utf8");
  } catch (error) {
    if (error.code === "ENOENT") return null;
    throw error;
  }
}

const dir = process.argv[2];
if (!dir) throw new Error("Usage: node scripts/updater-manifest.mjs <dir>");
const manifest = JSON.parse(await readFile(join(dir, "latest.json"), "utf8"));
const { assets } = JSON.parse(await readFile(join(dir, "assets.json"), "utf8"));

const missing = [];
for (const [ending, keys] of platforms) {
  const installers = assets.filter((asset) => asset.name.endsWith(ending));
  if (installers.length !== 1) {
    throw new Error(`Expected one installer ending in ${ending}, found ${installers.length}`);
  }
  const [installer] = installers;
  // tauri-action stores the .sig file's text as the signature, and the
  // asset's API address as the url; match both.
  const signature = await readSignature(join(dir, `${installer.name}.sig`));
  if (signature !== null) {
    for (const key of keys) manifest.platforms[key] = { signature, url: installer.apiUrl };
    console.log(`${installer.name}: rebuilt from its .sig file`);
  } else if (keys.every((key) => manifest.platforms[key])) {
    console.log(`${installer.name}: no .sig file, kept its existing entries`);
  } else {
    missing.push(...keys.filter((key) => !manifest.platforms[key]));
  }
}
if (missing.length > 0) {
  throw new Error(`No .sig file or existing entry for: ${missing.join(", ")}`);
}

// Same layout as tauri-action writes it.
await writeFile(join(dir, "latest.json"), JSON.stringify(manifest, null, 2));
