#!/usr/bin/env node
// Uso: node scripts/bump-version.mjs 0.2.0
// Actualiza package.json, src-tauri/Cargo.toml y src-tauri/tauri.conf.json a la misma versión.
import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const v = process.argv[2];
if (!v || !/^\d+\.\d+\.\d+(-[\w.]+)?$/.test(v)) {
  console.error("Uso: node scripts/bump-version.mjs <x.y.z>");
  process.exit(1);
}
const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const edit = (rel, fn) => {
  const p = join(root, rel);
  writeFileSync(p, fn(readFileSync(p, "utf8")));
  console.log(`${rel} -> ${v}`);
};
const json = (s) => s.replace(/("version"\s*:\s*")[^"]+(")/, `$1${v}$2`);
edit("package.json", json);
edit("src-tauri/tauri.conf.json", json);
edit("src-tauri/Cargo.toml", (s) => s.replace(/^version = "[^"]+"/m, `version = "${v}"`));
console.log("Recuerda: cargo update -p serverhub (Cargo.lock) y commit + tag v" + v);
