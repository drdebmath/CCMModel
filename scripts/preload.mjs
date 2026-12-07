#!/usr/bin/env node
// Writes the preload block of index.html, so the browser fetches the page's whole module graph and the
// Rust core as soon as it reads <head>, instead of discovering them one round trip at a time
// (page -> app.js -> its imports -> build id -> glue -> .wasm).
//
//   node scripts/preload.mjs          rewrite the block between the markers
//   node scripts/preload.mjs --check  exit 1 if the block is out of date (CI)
//
// The block holds:
//   a script                 that asks for the current build id at once (globalThis.wasmBuild, a
//                            promise of the id or null), in parallel with the preloads. The loader
//                            uses only that answer, never the id written here, so a stale cached page
//                            cannot pair new glue with an old cached core; when it matches the id the
//                            block was written for (it nearly always does) the preloads are used;
//   modulepreload links      for every module the entry imports statically, at any depth;
//   versioned modules        bootstrap modules the loader imports with ?v=<id>;
//   the Rust core            its JS glue (modulepreload) and .wasm (fetch preload), with ?v=<id>.
// Without the block, or when that request fails, the loader fetches the build-id file itself, as before.
import { readFileSync, writeFileSync, existsSync } from "node:fs";
import { dirname, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";

// ---- per-repository settings -------------------------------------------------------------------
const CONFIG = { page: "index.html", anchor: "</head>", entry: "web/app.js", build: { file: "wasm/web/manifest.json", key: "buildId" }, versioned: ["main.js"], core: [{ glue: "wasm/web/ccm_web.js", wasm: "wasm/web/ccm_web_bg.wasm" }] };
// -------------------------------------------------------------------------------------------------

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const START = "<!-- preload:start (written by scripts/preload.mjs; do not edit) -->";
const END = "<!-- preload:end -->";
const rel = (p) => relative(ROOT, p).split("\\").join("/");

/** Static imports of a module, at any depth, in first-seen order (the entry itself excluded). */
function graph(entry) {
  const seen = new Set(), out = [];
  const visit = (file) => {
    const src = readFileSync(file, "utf8")
      .replace(/\/\*[\s\S]*?\*\//g, "")
      .replace(/^\s*\/\/.*$/gm, "");
    // `import x from "./y.js"`, `import "./y.js"`, `export ... from "./y.js"`; not dynamic import().
    const re = /^\s*(?:import|export)\b[^"'();]*?(?:\bfrom\s*)?["'](\.{1,2}\/[^"']+)["']/gm;
    for (const [, spec] of src.matchAll(re)) {
      const cut = spec.indexOf("?");
      const [path, query] = cut < 0 ? [spec, ""] : [spec.slice(0, cut), spec.slice(cut)];
      const dep = resolve(dirname(file), path);
      if (seen.has(dep + (query ?? "")) || !existsSync(dep)) continue;
      seen.add(dep + (query ?? ""));
      out.push({ dep, query: query ?? "" });
      visit(dep);
    }
  };
  visit(join(ROOT, CONFIG.entry));
  return out;
}

function block() {
  const id = CONFIG.build ? JSON.parse(readFileSync(join(ROOT, CONFIG.build.file), "utf8"))[CONFIG.build.key] : "";
  if (CONFIG.build && !id) throw new Error(`${CONFIG.build.file} has no "${CONFIG.build.key}"`);
  const v = id ? `?v=${id}` : "";
  const lines = [];
  if (id) {
    const file = relative(dirname(join(ROOT, CONFIG.page)), join(ROOT, CONFIG.build.file)).split("\\").join("/");
    lines.push(`<script>globalThis.wasmBuild = fetch(${JSON.stringify(file)}, { cache: "no-store" }).then((r) => (r.ok ? r.json() : {})).then((j) => j?.[${JSON.stringify(CONFIG.build.key)}] || null).catch(() => null);</script>`);
  }
  const core = new Set((CONFIG.core ?? []).map((c) => resolve(ROOT, c.glue)));
  for (const { dep, query } of graph(CONFIG.entry)) if (!core.has(dep)) lines.push(`<link rel="modulepreload" href="${rel(dep)}${query}">`);
  for (const m of CONFIG.versioned ?? []) lines.push(`<link rel="modulepreload" href="${m}${v}">`);
  for (const c of CONFIG.core ?? []) {
    lines.push(`<link rel="modulepreload" href="${c.glue}${v}">`);
    lines.push(`<link rel="preload" href="${c.wasm}${v}" as="fetch" crossorigin>`);
  }
  return [START, ...lines, END].map((l) => `  ${l}`).join("\n");
}

const page = join(ROOT, CONFIG.page);
const html = readFileSync(page, "utf8");
const want = block();
const re = /^[ \t]*<!-- preload:start[^\n]*-->[\s\S]*?<!-- preload:end -->[ \t]*$/m;
let next;
if (re.test(html)) next = html.replace(re, want);
else if (html.includes(CONFIG.anchor)) next = html.replace(CONFIG.anchor, `${want}\n${CONFIG.anchor}`);
else throw new Error(`${CONFIG.page}: no preload block and no anchor ${JSON.stringify(CONFIG.anchor)}`);

if (process.argv.includes("--check")) {
  if (next !== html) {
    console.error(`${CONFIG.page}: preload block is out of date. Run node scripts/preload.mjs and commit the result.`);
    process.exit(1);
  }
  console.log(`${CONFIG.page}: preload block is current`);
} else {
  if (next !== html) writeFileSync(page, next);
  console.log(`${CONFIG.page}: preload block written`);
}
