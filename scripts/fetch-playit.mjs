#!/usr/bin/env node
// Descarga el agente de playit.gg (versión fijada, BSD-2-Clause), verifica su SHA-256 contra la huella
// fijada aquí y lo deja en src-tauri/binaries/ (en Windows es el externalBin "binaries/playit"; en Linux se empaqueta como recurso, ver tauri.linux.conf.json).
// Se usa el demonio sin ventana (`playit-linux-amd64` en Linux y `playitd-windows-x86_64-signed.exe` en Windows),
// no la interfaz gráfica. Solo módulos integrados de Node.
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, writeFileSync, readFileSync, chmodSync } from "node:fs";
import { gzipSync } from "node:zlib";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

export const VERSION = "v2.1.0";
const BASE = `https://github.com/playit-cloud/playit-agent/releases/download/${VERSION}`;
const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const outDir = join(root, "src-tauri", "binaries");

const TARGETS = [
  {
    triple: "x86_64-unknown-linux-gnu",
    asset: "playit-linux-amd64",
    out: "playit-x86_64-unknown-linux-gnu",
    sha256: "86f36c295f281b575269c216d58268c4ebdb7efa7fe9d012542295cc7d043e24",
  },
  {
    triple: "x86_64-pc-windows-msvc",
    asset: "playitd-windows-x86_64-signed.exe",
    out: "playit-x86_64-pc-windows-msvc.exe",
    // Mismo .exe para quien compile con el toolchain windows-gnu (cross desde Linux).
    alsoAs: ["playit-x86_64-pc-windows-gnu.exe"],
    sha256: "0d41b44091894fa9f4648264bf6a5dd3e11d17ba2ebcb9ebf7f5f5e0d7613fd6",
  },
];

const sha256 = (b) => createHash("sha256").update(b).digest("hex");

async function get(url) {
  const r = await fetch(url, { redirect: "follow" });
  if (!r.ok) throw new Error(`${url}: HTTP ${r.status}`);
  return Buffer.from(await r.arrayBuffer());
}

// El AppImage hace `strip`/patchelf de todo ELF que encuentre (también como recurso) y rompe el static-pie de playit
// (segfault). En Linux se empaqueta comprimido (no es un ELF) y ServerHub lo descomprime en su carpeta de datos.
function packLinux() {
  const src = join(outDir, "playit-x86_64-unknown-linux-gnu");
  if (!existsSync(src)) return;
  writeFileSync(join(outDir, "playit-linux-x86_64.gz"), gzipSync(readFileSync(src), { level: 9, mtime: 0 }));
}

export async function fetchAll(opts = {}) {
  await fetchBinaries(opts);
  packLinux();
}

async function fetchBinaries({ force = false, only = null } = {}) {
  const targets = TARGETS.filter((t) => !only || only.includes(t.triple));
  const missing = targets.filter((t) => force || [t.out, ...(t.alsoAs ?? [])].some((f) => !existsSync(join(outDir, f))));
  if (!missing.length) { console.log("El agente de playit ya está descargado."); return; }
  mkdirSync(outDir, { recursive: true });
  for (const t of missing) {
    console.log(`Descargando ${t.asset}…`);
    const buf = await get(`${BASE}/${t.asset}`);
    const got = sha256(buf);
    if (got !== t.sha256) throw new Error(`SHA-256 de ${t.asset} no coincide con la huella fijada (${got})`);
    const dest = join(outDir, t.out);
    writeFileSync(dest, buf);
    if (!t.out.endsWith(".exe")) chmodSync(dest, 0o755);
    for (const a of t.alsoAs ?? []) writeFileSync(join(outDir, a), buf);
    console.log(`  OK -> ${dest} (${buf.length} bytes)`);
  }
}

if (process.argv[1] && fileURLToPath(import.meta.url) === resolve(process.argv[1])) {
  const args = process.argv.slice(2);
  // En CI (runner nativo) basta con el binario de la plataforma actual.
  const host = process.platform === "win32" ? "x86_64-pc-windows-msvc" : "x86_64-unknown-linux-gnu";
  const only = args.includes("--linux-only") ? ["x86_64-unknown-linux-gnu"] : process.env.CI ? [host] : null;
  fetchAll({ force: args.includes("--force"), only }).catch((e) => { console.error(e.message); process.exit(1); });
}
