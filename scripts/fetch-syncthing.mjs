#!/usr/bin/env node
// Descarga Syncthing (versión fijada), verifica SHA-256 contra sha256sum.txt de la release
// y extrae SOLO el binario a src-tauri/binaries/ con el nombre que espera Tauri (externalBin).
// Solo usa módulos integrados de Node. Los archivos descargados se tratan como no fiables:
// van a un directorio temporal nuevo y solo se lee la entrada del binario (nunca se extrae nada más).
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync, chmodSync, readFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { gunzipSync, inflateRawSync } from "node:zlib";

export const VERSION = "v2.2.0";
const BASE = `https://github.com/syncthing/syncthing/releases/download/${VERSION}`;
const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const outDir = join(root, "src-tauri", "binaries");

const TARGETS = [
  {
    triple: "x86_64-unknown-linux-gnu",
    archive: `syncthing-linux-amd64-${VERSION}.tar.gz`,
    inner: `syncthing-linux-amd64-${VERSION}/syncthing`,
    out: "syncthing-x86_64-unknown-linux-gnu",
    kind: "tar.gz",
  },
  {
    triple: "x86_64-pc-windows-msvc",
    archive: `syncthing-windows-amd64-${VERSION}.zip`,
    inner: `syncthing-windows-amd64-${VERSION}/syncthing.exe`,
    out: "syncthing-x86_64-pc-windows-msvc.exe",
    // Mismo .exe para quien compile con el toolchain windows-gnu (cross desde Linux).
    alsoAs: ["syncthing-x86_64-pc-windows-gnu.exe"],
    kind: "zip",
  },
];

// Huellas fijadas (defensa extra además de sha256sum.txt de la release).
const PINNED = {
  "syncthing-linux-amd64-v2.2.0.tar.gz": "7482a95771c7ac7adf1b59dd1c471ca11ab54387c35557a209d09a7b363dcda4",
  "syncthing-windows-amd64-v2.2.0.zip": "b1d231de3656f3f0160f0cac88c6652da8e568827971a7b418b2c07de3184315",
};

async function get(url) {
  const r = await fetch(url, { redirect: "follow" });
  if (!r.ok) throw new Error(`${url}: HTTP ${r.status}`);
  return Buffer.from(await r.arrayBuffer());
}

export function parseSums(text) {
  const m = new Map();
  for (const line of text.split(/\r?\n/)) {
    const x = /^([0-9a-f]{64})\s+\*?(\S+)$/.exec(line.trim());
    if (x) m.set(x[2], x[1]);
  }
  return m;
}

/** Busca una entrada en un tar (sin comprimir) y devuelve su contenido. */
export function tarExtract(buf, wanted) {
  let off = 0;
  let longName = null;
  while (off + 512 <= buf.length) {
    const h = buf.subarray(off, off + 512);
    if (h.every((b) => b === 0)) break;
    let name = h.subarray(0, 100).toString("utf8").replace(/\0.*$/, "");
    const prefix = h.subarray(345, 500).toString("utf8").replace(/\0.*$/, "");
    if (prefix) name = `${prefix}/${name}`;
    const size = parseInt(h.subarray(124, 136).toString("ascii").replace(/\0.*$/, "").trim() || "0", 8);
    const type = String.fromCharCode(h[156]);
    off += 512;
    const data = buf.subarray(off, off + size);
    off += Math.ceil(size / 512) * 512;
    if (type === "L") { longName = data.toString("utf8").replace(/\0.*$/, ""); continue; }
    if (longName) { name = longName; longName = null; }
    if (name === wanted && (type === "0" || type === "\0")) return Buffer.from(data);
  }
  throw new Error(`No se encontró ${wanted} en el tar`);
}

/** Lee una entrada de un zip usando el directorio central. */
export function zipExtract(buf, wanted) {
  let eocd = -1;
  for (let i = buf.length - 22; i >= Math.max(0, buf.length - 65557); i--) {
    if (buf.readUInt32LE(i) === 0x06054b50) { eocd = i; break; }
  }
  if (eocd < 0) throw new Error("zip inválido (sin EOCD)");
  const count = buf.readUInt16LE(eocd + 10);
  let p = buf.readUInt32LE(eocd + 16);
  for (let n = 0; n < count; n++) {
    if (buf.readUInt32LE(p) !== 0x02014b50) throw new Error("zip inválido (directorio central)");
    const method = buf.readUInt16LE(p + 10);
    const csize = buf.readUInt32LE(p + 20);
    const usize = buf.readUInt32LE(p + 24);
    const nlen = buf.readUInt16LE(p + 28);
    const elen = buf.readUInt16LE(p + 30);
    const clen = buf.readUInt16LE(p + 32);
    const lho = buf.readUInt32LE(p + 42);
    const name = buf.subarray(p + 46, p + 46 + nlen).toString("utf8");
    p += 46 + nlen + elen + clen;
    if (name !== wanted) continue;
    if (buf.readUInt32LE(lho) !== 0x04034b50) throw new Error("zip inválido (cabecera local)");
    const start = lho + 30 + buf.readUInt16LE(lho + 26) + buf.readUInt16LE(lho + 28);
    const raw = buf.subarray(start, start + csize);
    const data = method === 0 ? raw : method === 8 ? inflateRawSync(raw) : null;
    if (!data) throw new Error(`método de compresión ${method} no soportado`);
    if (data.length !== usize) throw new Error("tamaño descomprimido inesperado");
    return Buffer.from(data);
  }
  throw new Error(`No se encontró ${wanted} en el zip`);
}

const sha256 = (b) => createHash("sha256").update(b).digest("hex");

export async function fetchAll({ force = false, only = null } = {}) {
  const targets = TARGETS.filter((t) => !only || only.includes(t.triple));
  const missing = targets.filter((t) => force || [t.out, ...(t.alsoAs ?? [])].some((f) => !existsSync(join(outDir, f))));
  if (!missing.length) { console.log("Syncthing ya está descargado."); return; }
  const tmp = mkdtempSync(join(tmpdir(), "serverhub-syncthing-"));
  try {
    const sums = parseSums((await get(`${BASE}/sha256sum.txt.asc`)).toString("utf8"));
    mkdirSync(outDir, { recursive: true });
    for (const t of missing) {
      console.log(`Descargando ${t.archive}…`);
      const buf = await get(`${BASE}/${t.archive}`);
      writeFileSync(join(tmp, t.archive), buf);
      const got = sha256(buf);
      const want = sums.get(t.archive);
      if (!want || got !== want) throw new Error(`SHA-256 de ${t.archive} no coincide con sha256sum.txt (${got})`);
      const pin = PINNED[t.archive];
      if (pin && !pin.startsWith("__") && got !== pin) throw new Error(`SHA-256 de ${t.archive} no coincide con la huella fijada`);
      const bin = t.kind === "zip" ? zipExtract(buf, t.inner) : tarExtract(gunzipSync(buf), t.inner);
      const dest = join(outDir, t.out);
      writeFileSync(dest, bin);
      if (!t.out.endsWith(".exe")) chmodSync(dest, 0o755);
      for (const a of t.alsoAs ?? []) writeFileSync(join(outDir, a), bin);
      console.log(`  OK -> ${dest} (${bin.length} bytes)`);
    }
  } finally {
    rmSync(tmp, { recursive: true, force: true });
  }
}

if (process.argv[1] && fileURLToPath(import.meta.url) === resolve(process.argv[1])) {
  const args = process.argv.slice(2);
  // En CI (runner nativo) basta con el binario de la plataforma actual.
  const host = process.platform === "win32" ? "x86_64-pc-windows-msvc" : "x86_64-unknown-linux-gnu";
  const only = args.includes("--linux-only") ? ["x86_64-unknown-linux-gnu"] : process.env.CI ? [host] : null;
  fetchAll({ force: args.includes("--force"), only }).catch((e) => { console.error(e.message); process.exit(1); });
}
