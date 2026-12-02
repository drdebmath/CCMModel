// Every colour on the pages is a design token (web/kit/tokens.css):
//  - in the sources: no colour is written out (#hex, rgb(), hsl(), …) in a page's script, markup or
//    stylesheet outside web/kit/tokens.css; every `var(--name)` and every token a script reads is declared;
//    the two dark blocks of tokens.css say the same; the tokens every simulator shares are there;
//  - on the page (headless Chrome): in light, in dark and with a dark system, each token's computed value is
//    the one in tokens.css, and the renderer draws with those values (its palette holds no colour of its own).
//
//   node scripts/tokens-check.mjs            sources, then the page (CHROME=… where Chrome is not on PATH)
//   node scripts/tokens-check.mjs --static   sources only (no browser)
//
// Allowed outside tokens.css:
//  - a line carrying the comment `tokens-check: allow`, for text that leaves the page (the iframe code handed
//    to the reader, which is pasted into a page that has none of these tokens);
//  - in the stylesheets of PAGE_PALETTES, the declaration of a custom property (`--name: value`): tokens of
//    one page only (the flowchart page's syntax colours, the lecture page's stack colours).
import { execSync } from "node:child_process";
import { readFileSync, readdirSync, statSync } from "node:fs";
import { tmpdir } from "node:os";
import { extname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = fileURLToPath(new URL("..", import.meta.url));
const TOKENS = "web/kit/tokens.css";
const PAGE_PALETTES = [];
const SKIP_DIRS = [];
// The pages, their scripts and stylesheets, and the Rust that draws on the canvas (the generated WebAssembly
// package under wasm/ is not a source). docs.html is generated: it is checked as the page the reader gets.
const ROOT_FILES = ["index.html", "dashboard.html", "docs.html", "app.css", "main.js", "worker.js", "dashboard.js", "docs.js"];
const RUST_DIRS = ["crates/ccm-web/src", "crates/ccm-docgen/src"];
const args = process.argv.slice(2);
const staticOnly = args.includes("--static");

const results = [];
const check = (name, ok, detail = "") => { results.push({ name, ok: Boolean(ok), detail }); };
const read = (path) => readFileSync(join(ROOT, path), "utf8");

/* ------------------------------------------------------------ the sources */
function walk(dir) {
  const out = [];
  for (const name of readdirSync(join(ROOT, dir)).sort()) {
    const path = `${dir}/${name}`;
    if (SKIP_DIRS.includes(path)) continue;
    if (statSync(join(ROOT, path)).isDirectory()) out.push(...walk(path));
    else if ([".js", ".mjs", ".css", ".html", ".rs"].includes(extname(name))) out.push(path);
  }
  return out;
}
const FILES = [...ROOT_FILES, ...walk("web"), ...RUST_DIRS.flatMap(walk)].filter((f) => f !== TOKENS);

// A colour written out: #rgb, #rgba, #rrggbb, #rrggbbaa (not an HTML character reference such as &#39;), or a
// colour function with a number in it. `rgba(${triple}, 0.4)` built from a token is not one.
const LITERAL = /(?<![&\w])#(?:[0-9a-fA-F]{8}|[0-9a-fA-F]{6}|[0-9a-fA-F]{3,4})(?![\w-])|\b(?:rgba?|hsla?|hwb|lab|lch|oklab|oklch|color)\(\s*[\d.+-]/g;
/** True when the text before a match, back to the start of its declaration, declares a custom property. */
const inCustomProperty = (before) => /^\s*--[\w-]+\s*:/.test(before.slice(Math.max(before.lastIndexOf(";"), before.lastIndexOf("{"), before.lastIndexOf("}")) + 1));

const literals = [];
for (const file of FILES) {
  const text = read(file);
  const palette = PAGE_PALETTES.includes(file);
  const lineStarts = [0];
  for (let i = 0; i < text.length; i++) if (text[i] === "\n") lineStarts.push(i + 1);
  for (const m of text.matchAll(LITERAL)) {
    let line = lineStarts.findLastIndex((s) => s <= m.index);
    const lineText = text.slice(lineStarts[line], lineStarts[line + 1] ?? text.length);
    if (/tokens-check:\s*allow/.test(lineText)) continue;
    if (palette && inCustomProperty(text.slice(0, m.index))) continue;
    literals.push(`${file}:${line + 1} ${text.slice(m.index, m.index + 24).split(/[;\n"'`]/)[0]}`);
  }
}
check(`sources: no colour is written out outside ${TOKENS} (${FILES.length} files)`, literals.length === 0,
  literals.slice(0, 12).join(" · ") + (literals.length > 12 ? ` · and ${literals.length - 12} more` : ""));

/* --------------------------------------------------------- the token file */
/** The declarations of the block that opens at `open` (the index of its `{`): { name: value }, and repeats. */
function declarations(css, open) {
  let depth = 0, end = open;
  for (let i = open; i < css.length; i++) {
    if (css[i] === "{") depth++;
    else if (css[i] === "}" && --depth === 0) { end = i; break; }
  }
  const body = css.slice(open + 1, end).replace(/\/\*[\s\S]*?\*\//g, "");
  const map = {}, repeated = [];
  for (const m of body.matchAll(/(--[\w-]+)\s*:\s*([^;]+);/g)) {
    if (m[1] in map) repeated.push(m[1]);
    map[m[1]] = m[2].trim();
  }
  return { map, repeated };
}
const css = read(TOKENS);
const at = (pattern) => { const m = css.match(pattern); return m ? m.index + m[0].length - 1 : -1; };
const lightAt = at(/(?:^|\n):root\s*\{/);
const mediaAt = at(/@media\s*\(prefers-color-scheme:\s*dark\)\s*\{\s*:root:not\(\[data-theme="light"\]\)\s*\{/);
const darkAt = at(/(?:^|\n):root\[data-theme="dark"\]\s*\{/);
const blocksFound = lightAt >= 0 && mediaAt >= 0 && darkAt >= 0;
check("tokens.css: has its three blocks (light, dark by the system, dark by choice)", blocksFound,
  blocksFound ? "" : JSON.stringify({ light: lightAt >= 0, darkBySystem: mediaAt >= 0, darkByChoice: darkAt >= 0 }));
const light = lightAt >= 0 ? declarations(css, lightAt) : { map: {}, repeated: [] };
const media = mediaAt >= 0 ? declarations(css, mediaAt) : { map: {}, repeated: [] };
const dark = darkAt >= 0 ? declarations(css, darkAt) : { map: {}, repeated: [] };
const differ = [...new Set([...Object.keys(media.map), ...Object.keys(dark.map)])].filter((k) => media.map[k] !== dark.map[k]);
check(`tokens.css: the two dark blocks say the same (${Object.keys(dark.map).length} tokens)`, differ.length === 0, differ.join(", "));
const darkOnly = Object.keys(dark.map).filter((k) => !(k in light.map));
check("tokens.css: every dark token has a light value", darkOnly.length === 0, darkOnly.join(", "));
const repeated = [...light.repeated, ...media.repeated, ...dark.repeated];
check("tokens.css: no token is declared twice in a block", repeated.length === 0, repeated.join(", "));
check("tokens.css: nothing is fetched (no @import, no url())", !/@import|url\(/.test(css.replace(/\/\*[\s\S]*?\*\//g, "")));

// What every simulator shares (the plan's section 1.3): one accent, robot states, faults, edges, nodes, marks.
const SHARED = ["--canvas", "--surface", "--surface-solid", "--border", "--text", "--text-2", "--text-3", "--accent", "--accent-text", "--accent-weak", "--danger", "--shadow",
  "--s-idle", "--s-moving", "--s-held", "--s-done", "--f-crash", "--f-byzantine", "--f-omission", "--f-delay",
  "--e-neutral", "--e-safe", "--e-danger", "--e-suspect", "--e-active", "--n-hole", "--n-home", "--n-pebble", "--m-multiplicity", "--m-view", "--m-circle",
  ...Array.from({ length: 8 }, (_, i) => `--light-${i + 1}`)];
const missing = SHARED.filter((k) => !(k in light.map));
check(`tokens.css: the shared tokens are there (${SHARED.length})`, missing.length === 0, missing.join(", "));
const norm = (v) => String(v ?? "").replace(/\s+/g, "").toLowerCase();
check("tokens.css: the accent is the kit's blue (LCM's), light and dark", norm(light.map["--accent"]) === "#2f5bea" && norm(dark.map["--accent"]) === "#7090ff",
  `${light.map["--accent"]} / ${dark.map["--accent"]}`);

/* ----------------------------------------------- tokens used and declared */
// Declared: in tokens.css, as a custom property of any stylesheet or inline style, or set by a script.
const declared = new Set(Object.keys(light.map));
// Set per element by the kit's own markup in simulators that use that part (the model-notes card); CCM has none.
declared.add("--i");
const used = new Map(); // name → first place
for (const file of [TOKENS, ...FILES]) {
  const text = read(file);
  if (file !== TOKENS) {
    for (const m of text.matchAll(/(?:^|[;{\s"'`])(--[a-zA-Z][\w-]*)\s*:/g)) declared.add(m[1]);
    for (const m of text.matchAll(/setProperty\(\s*["'`](--[\w-]+)["'`]/g)) declared.add(m[1]);
  }
  const uses = [...text.matchAll(/var\(\s*(--[\w-]+)/g)];
  // A token a script reads by name; in Rust only a whole double-quoted string counts (a flag in a doc comment is not one).
  if (extname(file) === ".rs") uses.push(...text.matchAll(/"(--[a-z][\w-]*)"/g));
  else if (extname(file) !== ".css") uses.push(...text.matchAll(/["'`](--[a-z][\w-]*)["'`]/g));
  for (const m of uses) if (!used.has(m[1])) used.set(m[1], file);
}
const undeclared = [...used].filter(([name]) => !declared.has(name)).map(([name, file]) => `${name} (${file})`);
check(`sources: every token used is declared (${used.size} in use)`, undeclared.length === 0, undeclared.join(", "));

/* ---------------------------------------------------------------- the page */
function report() {
  let failed = 0;
  for (const r of results) { if (!r.ok) failed++; console.log(`${r.ok ? "ok  " : "FAIL"} ${r.name}${r.detail ? `  (${r.detail})` : ""}`); }
  console.log(`\n${results.length - failed} / ${results.length} checks passed`);
  process.exit(failed ? 1 : 0);
}
const haveChrome = Boolean(process.env.CHROME) || ["google-chrome", "chromium", "chromium-browser"].some((b) => {
  try { execSync(`command -v ${b}`, { stdio: "ignore" }); return true; } catch { return false; }
});
if (staticOnly) report();
if (!haveChrome) {
  // On CI the page must be checked; on a desk without Chrome the sources alone are still worth checking.
  if (process.env.CI) check("page: Chrome is there to check the computed tokens", false, "no google-chrome or chromium on PATH, and CHROME is not set");
  else console.log("note: no Chrome found (set CHROME=/path/to/chrome): the page's computed tokens were not checked\n");
  report();
}

/** A token's value as the page computes it in a theme: `var()` replaced by what it names. */
function resolved(name, theme, depth = 0) {
  const raw = (theme === "dark" ? dark.map[name] : undefined) ?? light.map[name] ?? "";
  if (depth > 8) return raw;
  return raw.replace(/var\(\s*(--[\w-]+)\s*\)/g, (_, inner) => resolved(inner, theme, depth + 1));
}
const names = Object.keys(light.map);
const { openBrowser } = await import("./lib/browser.mjs");
const OUT = args.find((a) => !a.startsWith("--")) ?? join(tmpdir(), "ccm-tokens");
const page = await openBrowser(OUT);
const { base, send, js, until, shot } = page;
await send("Page.enable");
await send("Runtime.enable");
await send("Emulation.setDeviceMetricsOverride", { width: 1280, height: 800, deviceScaleFactor: 1, mobile: false });
const system = (scheme) => send("Emulation.setEmulatedMedia", { features: [{ name: "prefers-color-scheme", value: scheme }] });
await system("light");
await send("Page.navigate", { url: `${base}/` });
await until("!!window.ccm", 15000);
await js("window.ccm.ready");
const computed = () => js(`(() => { const css = getComputedStyle(document.documentElement);
  return Object.fromEntries(${JSON.stringify(names)}.map((n) => [n, css.getPropertyValue(n).trim()])); })()`);
/** The nodes of the simulator are filled with the surface token, so that many pixels of the canvas have its colour in
 *  each theme: the Rust renderer reads the tokens again when the theme changes, so the picture must follow them. */
const paint = () => js(`(() => {
  const canvas = document.getElementById("canvas"), ctx = canvas.getContext("2d");
  const probe = document.createElement("canvas"); probe.width = probe.height = 1;
  const px = probe.getContext("2d"), name = getComputedStyle(document.documentElement).getPropertyValue("--surface-solid").trim();
  px.fillStyle = name; px.fillRect(0, 0, 1, 1);
  const [r, g, b] = px.getImageData(0, 0, 1, 1).data;
  const { data } = ctx.getImageData(0, 0, canvas.width, canvas.height);
  let n = 0;
  for (let i = 0; i < data.length; i += 4) if (Math.abs(data[i] - r) <= 2 && Math.abs(data[i + 1] - g) <= 2 && Math.abs(data[i + 2] - b) <= 2 && data[i + 3] > 250) n++;
  return { n, name };
})()`);
const same = (a, b) => a.every((v, i) => Math.abs(v - b[i]) <= 2);

for (const [label, set, theme] of [
  ["light", `document.documentElement.dataset.theme = "light"`, "light"],
  ["dark (chosen)", `document.documentElement.dataset.theme = "dark"`, "dark"],
]) {
  await js(`${set}; window.dispatchEvent(new Event("ccm-theme")); true`);
  await page.sleep(150);
  const got = await computed();
  const wrong = names.filter((n) => norm(got[n]) !== norm(resolved(n, theme)));
  check(`page, ${label}: every token computes to its value in tokens.css (${names.length})`, wrong.length === 0,
    wrong.slice(0, 6).map((n) => `${n}: ${got[n]} ≠ ${resolved(n, theme)}`).join(" · "));
  const p = await paint();
  check(`page, ${label}: the canvas draws with the tokens (nodes in ${p.name}, ${p.n} px)`, p.n > 80, JSON.stringify(p));
  await shot(`tokens-${theme}`);
}
// No choice made: the system's scheme decides.
await js(`delete document.documentElement.dataset.theme; true`);
for (const scheme of ["dark", "light"]) {
  await system(scheme);
  const got = await computed();
  const wrong = names.filter((n) => norm(got[n]) !== norm(resolved(n, scheme)));
  check(`page, no theme chosen, ${scheme} system: the ${scheme} values apply`, wrong.length === 0,
    wrong.slice(0, 6).map((n) => `${n}: ${got[n]} ≠ ${resolved(n, scheme)}`).join(" · "));
}
check("page: no console errors", page.consoleErrors.length === 0, page.consoleErrors.join(" | "));
// The flowchart and dashboard pages take the same tokens, in both themes.
for (const path of ["docs.html", "dashboard.html"]) {
  for (const theme of ["light", "dark"]) {
    await send("Page.navigate", { url: `${base}/${path}` });
    await until("document.readyState === 'complete'", 10000);
    await js(`document.documentElement.dataset.theme = ${JSON.stringify(theme)}; true`);
    const got = await computed();
    const wrong = names.filter((n) => norm(got[n]) !== norm(resolved(n, theme)));
    check(`${path}, ${theme}: every token computes to its value in tokens.css`, wrong.length === 0,
      wrong.slice(0, 4).map((n) => `${n}: ${got[n]} ≠ ${resolved(n, theme)}`).join(" · "));
  }
}
for (const r of results) page.check(r.name, r.ok, r.detail);
await page.finish();
