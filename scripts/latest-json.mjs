// Writes dist/latest.json, which the in-app updater reads (ADR 0005), from the signed packages in dist/.
// Usage: node scripts/latest-json.mjs <version>
// Fails if a package or its signature is missing: installed apps would silently see no update for that platform.
import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const version = process.argv[2];
if (!/^\d+\.\d+\.\d+$/.test(version ?? "")) throw new Error("usage: latest-json.mjs <version>");
const dist = join(resolve(dirname(fileURLToPath(import.meta.url)), ".."), "dist");
const base = `https://github.com/marklechtermann/jabberwrite/releases/download/v${version}`;

// The names without a format are what versions up to 0.1.x look for, and the fallback of later ones
// (src/update/install.rs).
const packages = {
  "windows-x86_64": "x64-setup.exe",
  "windows-x86_64-nsis": "x64-setup.exe",
  "linux-x86_64": "amd64.AppImage",
  "linux-x86_64-appimage": "amd64.AppImage",
  "linux-x86_64-deb": "amd64.deb",
  "linux-x86_64-pacman": "x86_64.pkg.tar.zst",
  "darwin-aarch64": "aarch64.app.tar.gz",
  "darwin-aarch64-app": "aarch64.app.tar.gz",
};

const platforms = {};
for (const [target, suffix] of Object.entries(packages)) {
  const file = `Jabberwrite_${version}_${suffix}`;
  readFileSync(join(dist, file));
  const signature = readFileSync(join(dist, `${file}.sig`), "utf8").trim();
  if (!signature) throw new Error(`${file}.sig is empty`);
  platforms[target] = { signature, url: `${base}/${file}` };
}

const latest = { version, notes: "", pub_date: new Date().toISOString(), platforms };
writeFileSync(join(dist, "latest.json"), JSON.stringify(latest, null, 2) + "\n");
console.log(`latest.json: ${Object.keys(platforms).join(", ")}`);
