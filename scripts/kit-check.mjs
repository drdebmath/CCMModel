// The shared visual kit (web/kit/) is exactly what its manifest says:
//  - every file in the kit has the SHA-256 recorded in kit.json, no file is missing and none is extra;
//  - the kit stands alone: its scripts import only each other, its stylesheets fetch nothing.
// The kit is written in LCMmodel and copied into the other simulators; a copy that has been edited, or
// has fallen behind, fails here.
//
//   node scripts/kit-check.mjs                       check (CI runs this)
//   node scripts/kit-check.mjs --write               after a change to the kit: record the new hashes
//   node scripts/kit-check.mjs --write --version 1.1.0   … and a new version
//   node scripts/kit-check.mjs --sync ../LCMmodel/web/kit   in another simulator: copy the kit from there
//   … --dir site/kit                                 where this repository keeps the kit (default web/kit)
//
// Line endings do not count (CRLF is hashed as LF), so a Windows checkout checks the same.
import { createHash } from "node:crypto";
import { copyFileSync, existsSync, mkdirSync, readFileSync, readdirSync, statSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = fileURLToPath(new URL("..", import.meta.url));
const args = process.argv.slice(2);
const option = (name) => { const i = args.indexOf(name); return i >= 0 ? args[i + 1] : undefined; };
const KIT = resolve(ROOT, option("--dir") ?? "web/kit");
const MANIFEST = "kit.json";

/** Every file under `dir`, as paths relative to it with `/`, sorted; the manifest itself is left out. */
function filesOf(dir, prefix = "") {
  const out = [];
  for (const name of readdirSync(dir).sort()) {
    if (name.startsWith(".")) continue;
    const rel = prefix + name;
    if (statSync(join(dir, name)).isDirectory()) out.push(...filesOf(join(dir, name), `${rel}/`));
    else if (rel !== MANIFEST) out.push(rel);
  }
  return out;
}
const sha256 = (path) => createHash("sha256").update(readFileSync(path, "utf8").replace(/\r\n/g, "\n")).digest("hex");
const hashes = (dir) => Object.fromEntries(filesOf(dir).map((f) => [f, sha256(join(dir, f))]));
const readManifest = (dir) => JSON.parse(readFileSync(join(dir, MANIFEST), "utf8"));
const writeManifest = (dir, manifest) => writeFileSync(join(dir, MANIFEST), `${JSON.stringify(manifest, null, 2)}\n`);

/** What is wrong with the kit in `dir`, as lines; empty when it matches its manifest and stands alone. */
function problems(dir) {
  const out = [];
  if (!existsSync(join(dir, MANIFEST))) return [`${MANIFEST} is missing from ${dir}`];
  const manifest = readManifest(dir), now = hashes(dir);
  if (!/^\d+\.\d+\.\d+$/.test(manifest.version ?? "")) out.push(`${MANIFEST}: version "${manifest.version}" is not x.y.z`);
  for (const [file, hash] of Object.entries(manifest.files ?? {})) {
    if (!(file in now)) out.push(`${file}: listed in ${MANIFEST}, but the file is not there`);
    else if (now[file] !== hash) out.push(`${file}: differs from ${MANIFEST} (now ${now[file].slice(0, 12)}…, recorded ${hash.slice(0, 12)}…)`);
  }
  for (const file of Object.keys(now)) if (!(file in (manifest.files ?? {}))) out.push(`${file}: in the kit, but not listed in ${MANIFEST}`);
  // The kit stands alone: nothing in it reaches outside its folder or to the network.
  for (const file of Object.keys(now)) {
    const text = readFileSync(join(dir, file), "utf8");
    if (file.endsWith(".js")) {
      for (const m of text.matchAll(/(?:^|\n)\s*(?:import|export)\b[^\n;]*?\bfrom\s*["']([^"']+)["']|\bimport\(\s*["']([^"']+)["']/g)) {
        const from = m[1] ?? m[2];
        if (!from.startsWith("./") || !existsSync(join(dir, dirname(file), from))) out.push(`${file}: imports ${from}, which is not in the kit`);
      }
    }
    if (file.endsWith(".css") && /@import|url\(/.test(text.replace(/\/\*[\s\S]*?\*\//g, ""))) out.push(`${file}: fetches something (@import or url())`);
  }
  return out;
}

if (args.includes("--sync")) {
  // Another simulator takes the kit from LCMmodel: the files its manifest lists, and the manifest.
  const src = resolve(process.cwd(), option("--sync") ?? "");
  if (!option("--sync") || !existsSync(join(src, MANIFEST))) { console.log(`FAIL --sync needs the folder of a kit (with ${MANIFEST}): ${src}`); process.exit(1); }
  if (src === KIT) { console.log(`FAIL --sync: ${src} is this repository's own kit`); process.exit(1); }
  const wrong = problems(src);
  if (wrong.length) { for (const line of wrong) console.log(`FAIL source kit: ${line}`); process.exit(1); }
  const manifest = readManifest(src), before = existsSync(KIT) ? hashes(KIT) : {};
  mkdirSync(KIT, { recursive: true });
  let changed = 0;
  for (const [file, hash] of Object.entries(manifest.files)) {
    if (before[file] === hash) continue;
    mkdirSync(dirname(join(KIT, file)), { recursive: true });
    copyFileSync(join(src, file), join(KIT, file));
    console.log(`${file in before ? "updated" : "added  "} ${file}`);
    changed++;
  }
  writeManifest(KIT, manifest);
  const extra = Object.keys(before).filter((f) => !(f in manifest.files));
  for (const file of extra) console.log(`FAIL ${file}: not part of kit ${manifest.version}; remove it (a simulator's own files live outside the kit)`);
  console.log(`\nkit ${manifest.version} from ${src}: ${changed} of ${Object.keys(manifest.files).length} files copied`);
  process.exit(extra.length ? 1 : 0);
}

if (args.includes("--write")) {
  const old = existsSync(join(KIT, MANIFEST)) ? readManifest(KIT) : {};
  const version = option("--version") ?? old.version ?? "1.0.0";
  if (!/^\d+\.\d+\.\d+$/.test(version)) { console.log(`FAIL --version ${version} is not x.y.z`); process.exit(1); }
  const files = hashes(KIT);
  const changed = Object.keys(files).filter((f) => old.files?.[f] !== files[f]);
  writeManifest(KIT, { name: old.name ?? "mobility-matters-kit", version, source: old.source ?? "LCMmodel web/kit", files });
  console.log(`${MANIFEST}: version ${version}, ${Object.keys(files).length} files${changed.length ? `, changed: ${changed.join(", ")}` : ", nothing changed"}`);
}

const wrong = problems(KIT);
if (wrong.length) {
  for (const line of wrong) console.log(`FAIL kit: ${line}`);
  console.log(`\nThe kit is copied from LCMmodel web/kit and not edited in place. In LCMmodel, after a change: node scripts/kit-check.mjs --write`);
  process.exit(1);
}
const manifest = readManifest(KIT);
for (const file of Object.keys(manifest.files)) console.log(`ok   ${file}  ${manifest.files[file].slice(0, 12)}…`);
console.log(`ok   the kit imports and fetches nothing outside itself`);
console.log(`\nkit ${manifest.version}: ${Object.keys(manifest.files).length} files match ${MANIFEST}`);
