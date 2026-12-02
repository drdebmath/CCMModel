/* Mobility Matters shared visual kit: links, embedding and host control.
 *
 * A run is described by the page's address, so a link reproduces it:
 *
 *   ?algorithm=KEY&<setting>=<value>&…&speed=20        every setting that differs from its default, by key
 *   ?embed&controls=play,reset,step,speed&autoplay=0&loop=1&open=0&theme=dark&grid=0&origin=https://host
 *
 * `?embed` is the small version of the page for an <iframe> in another web page: the picture and the chosen
 * buttons only. It starts playing the first time it is seen (`autoplay=0`: not until the play button),
 * `loop=1` starts it again after it ends, `open=0` drops the "Open in simulator" link.
 *
 * The host page can drive an embedded simulator with window.postMessage (`hostMessages`):
 *
 *   host → frame   { type: "mm:play" | "mm:pause" | "mm:step" | "mm:reset" | "mm:set" | "mm:state", id?, …params }
 *                  { type: "mm:call", id, method, params }      the same methods through one message type
 *   frame → host   { type: "mm:ready", sim, methods, state }    once, when the simulator can be driven
 *                  { type: "mm:state", sim, state, event, id? } the answer to a command (event "reply", with
 *                                                                its id), and every change ("update", "end")
 *                  { type: "mm:result", id, ok, result | error } the answer to an mm:call
 *                  { type: "mm:error", sim, id?, error }        a command that failed
 *
 * With `origin=https://host` in the address, only that origin is listened to and answered.
 *
 * Nothing here knows a simulator: the schema (`{ SETTINGS }`, see kit/settings-kit.js) is an argument, and
 * a simulator's short names and special parameters come in through options (LCM's are in web/embed.js). */

export const CONTROLS = ["play", "reset", "step", "speed"];
export const DEFAULT_CONTROLS = ["play", "reset", "speed"];
/** Parameters that belong to the embedding, not to the case: dropped from the "Open in simulator" link. */
const EMBED_PARAMS = ["embed", "controls", "autoplay", "loop", "open", "origin"];
const invert = (map) => Object.fromEntries(Object.entries(map).map(([short, key]) => [key, short]));

/**
 * What the link asks for. Settings come back in the schema's order, which is the order they must be
 * applied in (a choice that resets the ones under it comes first).
 *   aliases   { short: key }: short names for settings (`robots` for `num_of_robots`)
 *   extra     (query, given) => void: the simulator's own parameters, written into `given` by setting key
 */
export function readLink(search, schema, { aliases = {}, extra = null } = {}) {
  const q = new URLSearchParams(search);
  const kindOf = Object.fromEntries(schema.SETTINGS.filter((s) => s.kind !== "fixed").map((s) => [s.key, s.kind]));
  const given = {};
  for (const [name, raw] of q) {
    const key = aliases[name] ?? name;
    if (!(key in kindOf)) continue;
    given[key] = kindOf[key] === "switch" ? !/^(0|false|no|off)$/i.test(raw) : raw;
  }
  extra?.(q, given);
  const settings = {};
  for (const s of schema.SETTINGS) if (s.key in given) settings[s.key] = given[s.key];

  const embed = q.has("embed") && q.get("embed") !== "0";
  const controls = (q.get("controls") ?? DEFAULT_CONTROLS.join(",")).split(",").map((c) => c.trim()).filter((c) => CONTROLS.includes(c));
  return {
    settings,
    algorithm: q.get("algorithm"),
    speed: q.get("speed"),
    theme: ["light", "dark"].includes(q.get("theme")) ? q.get("theme") : null,
    embed,
    controls: controls.length ? controls : DEFAULT_CONTROLS,
    autoplay: embed && q.get("autoplay") !== "0",
    loop: embed && q.get("loop") === "1",       // start again a moment after the run ends
    grid: q.get("grid") !== "0",
    open: q.get("open") !== "0",                // the "Open in simulator" link
    origin: q.get("origin"),                    // the only host allowed to drive the page (hostMessages)
    params: q,                                  // everything else the simulator reads for itself
  };
}

/**
 * The link's query for a run: the algorithm, every setting that differs from its default, and the playback
 * speed. Read back by `readLink`.
 *   aliases       { short: key }, as for readLink
 *   omit          (setting, values) => true to leave a setting out (it is not in use, or written another way)
 *   force         (setting, values) => true to write it even at its default
 *   extra         (parts, values) => void: pushes the simulator's own [name, value] pairs
 *   defaultSpeed  the playback value that is not written ("10")
 */
export function linkQuery({ values, algorithm, playback }, schema, { aliases = {}, omit = null, force = null, extra = null, defaultSpeed = "10" } = {}) {
  const short = invert(aliases);
  const parts = algorithm ? [["algorithm", algorithm]] : [];
  for (const s of schema.SETTINGS) {
    if (s.kind === "fixed") continue;
    const v = values[s.key];
    if (omit?.(s, values)) continue;
    if (v === s.value && !force?.(s, values)) continue;
    parts.push([short[s.key] ?? s.key, s.kind === "switch" ? (v ? "1" : "0") : String(v)]);
  }
  extra?.(parts, values);
  if (playback && playback !== defaultSpeed) parts.push(["speed", playback === "Infinity" ? "max" : playback]);
  // Commas, semicolons and colons are left as they are, so the link stays readable.
  return parts.map(([k, v]) => `${k}=${encodeURIComponent(v).replace(/%2C/g, ",").replace(/%3B/g, ";").replace(/%3A/g, ":")}`).join("&");
}

/** The page's own address, without any query: where links to a case point. */
export const pageAddress = () => `${location.origin}${location.pathname}`;

/** Embed mode: hide everything but the picture and the chosen buttons (`body.embed`, `body.embed-<control>`
 *  in kit/chrome.css), and link to the full page. */
export function setUpEmbed(link, { toolbar = "toolbar" } = {}) {
  document.body.classList.add("embed");
  for (const c of CONTROLS) document.body.classList.toggle(`embed-${c}`, link.controls.includes(c));
  if (!link.open) return;
  const full = new URL(location.href);
  for (const k of EMBED_PARAMS) full.searchParams.delete(k);
  const a = document.createElement("a");
  a.id = "embed_open";
  a.className = "panel";
  a.href = full.href;
  a.target = "_blank";
  a.rel = "noopener";
  a.title = "Open this case in the full simulator";
  a.innerHTML = `<span class="long">Open in simulator </span>↗`;
  document.body.append(a);
  // In a narrow frame with many buttons the link shrinks to its arrow rather than sit under the toolbar,
  // and in a very narrow one it goes (the demo itself still works).
  const bar = document.getElementById(toolbar);
  if (!bar) return;
  const clash = () => bar.getBoundingClientRect().right + 8 > a.getBoundingClientRect().left;
  const fit = () => {
    a.classList.remove("short", "gone");
    if (clash()) a.classList.add("short");
    if (clash()) a.classList.add("gone");
  };
  new ResizeObserver(fit).observe(bar);
  new ResizeObserver(fit).observe(document.body);
}

/** Calls `start` once, the first time at least half of the page is on screen. Inside an iframe the
 * browser measures this against the reader's window, so a demo further down an article waits until
 * it is scrolled to. */
export function whenFirstSeen(start) {
  if (!("IntersectionObserver" in window)) { start(); return; }
  const seen = new IntersectionObserver((entries) => {
    if (!entries.some((e) => e.isIntersecting)) return;
    seen.disconnect();
    start();
  }, { threshold: 0.5 });
  seen.observe(document.body);
}

/** Copies `text`; falls back to selecting it in `field` (a textarea) when the clipboard is not allowed. */
export async function copyText(text, field) {
  try { await navigator.clipboard.writeText(text); return true; } catch {}
  if (!field) return false;
  field.focus();
  field.select();
  try { return document.execCommand("copy"); } catch { return false; }
}

// The frame's own border in the code handed to the reader: it is pasted into a host page, which has none of
// the kit's tokens, so this one colour is written out.
const FRAME_STYLE = "border: 1px solid #ccc; border-radius: 8px"; // tokens-check: allow (leaves the page)

/** The "Embed in a web page" window: the iframe code for the current run, with the buttons, speed and
 * size to give it (the rest, such as the theme, can be added to the link by hand). `run` describes the current run:
 * `query(speed)` (its link query at that playback speed), `speeds()` ([[value, label], …] of the
 * playback menu) and `speed()` (the current one). `say(message, error)` reports a copy. */
export function buildEmbedDialog(run, say, { frameTitle = "Robot simulation" } = {}) {
  const overlay = document.createElement("div");
  overlay.id = "embed_dialog";
  overlay.className = "overlay";
  overlay.hidden = true;
  const box = (name, label, on) => `<label class="check"><input type="checkbox" data-control="${name}"${on ? " checked" : ""}> ${label}</label>`;
  overlay.innerHTML = `<div class="panel dialog wide" role="dialog" aria-modal="true" aria-labelledby="embed_title">
    <button class="btn small close" data-action="close" aria-label="Close"><span data-icon="close" data-size="15"></span></button>
    <h2 id="embed_title">Embed in a web page</h2>
    <p class="sub">Paste this into a web page to show this case there, with the current settings. It starts playing when a reader scrolls to it; after that the play button is theirs.</p>
    <div class="embed-options">
      <span class="k">Buttons</span>
      <span class="checks"><label class="check"><input type="checkbox" checked disabled> Play / pause</label>${box("reset", "Reset", true)}${box("speed", "Speed", true)}${box("step", "Step", false)}</span>
      <label class="k" for="embed_speed">Speed</label><span><select id="embed_speed"></select></span>
      <span class="k">Size</span>
      <span class="size"><label>Width <input id="embed_w" type="text" value="100%" size="5" spellcheck="false"></label><label>Height <input id="embed_h" type="text" value="420" size="5" spellcheck="false"></label>
        <span class="presets">${[["100%", "420"], ["500", "500"], ["640", "360"]].map(([w, h]) => `<button class="btn small outline" type="button" data-size="${w}x${h}">${w === "100%" ? "Full width" : `${w} × ${h}`}</button>`).join("")}</span></span>
    </div>
    <textarea id="embed_code" rows="6" readonly spellcheck="false" aria-label="Embed code"></textarea>
    <div class="dialog-foot"><a class="sub" id="embed_try" target="_blank" rel="noopener">Try it on its own ↗</a>
      <span class="buttons"><button class="btn outline" type="button" data-action="copy-link">Copy link</button><button class="btn primary" type="button" data-action="copy-code">Copy code</button></span></div>
  </div>`;
  document.body.append(overlay);
  const $ = (sel) => overlay.querySelector(sel);
  const size = (v, fallback) => (/^\d+(\.\d+)?(px|%)?$/.test(v.trim()) ? v.trim().replace(/px$/, "") : fallback);
  let src = "";
  const update = () => {
    const controls = ["play", ...[...overlay.querySelectorAll("[data-control]")].filter((c) => c.checked).map((c) => c.dataset.control)];
    const standard = controls.join(",") === DEFAULT_CONTROLS.join(",");
    src = `${pageAddress()}?embed${standard ? "" : `&controls=${controls.join(",")}`}&${run.query($("#embed_speed").value)}`;
    const w = size($("#embed_w").value, "100%"), h = size($("#embed_h").value, "420");
    $("#embed_code").value = `<iframe src="${src.replace(/&/g, "&amp;")}"\n  width="${w}" height="${h}" loading="lazy" title="${frameTitle}" style="${FRAME_STYLE}"></iframe>`;
    $("#embed_try").href = src;
  };
  const close = () => { overlay.hidden = true; };
  overlay.addEventListener("input", update);
  overlay.addEventListener("change", update);
  overlay.addEventListener("click", async (e) => {
    const preset = e.target.closest("[data-size]");
    if (preset) { [$("#embed_w").value, $("#embed_h").value] = preset.dataset.size.split("x"); update(); }
    else if (e.target === overlay || e.target.closest("[data-action=close]")) close();
    else if (e.target.closest("[data-action=copy-code]")) {
      if (await copyText($("#embed_code").value, $("#embed_code"))) say("Embed code copied: paste it into your page");
      else { $("#embed_code").select(); say("The browser did not allow copying: the code is selected, press Ctrl+C", true); }
    } else if (e.target.closest("[data-action=copy-link]")) {
      if (await copyText(src)) say("Link to the embedded demo copied");
      else say("The browser did not allow copying", true);
    }
  });
  overlay.addEventListener("keydown", (e) => { if (e.key === "Escape") { e.stopPropagation(); close(); } });
  return {
    open() {
      // The speed list and choice follow the page: per-turn speeds appear where the page offers them.
      $("#embed_speed").innerHTML = run.speeds().map(([v, label]) => `<option value="${v}">${label}</option>`).join("");
      $("#embed_speed").value = run.speed();
      update();
      overlay.hidden = false;
      $("[data-action=copy-code]").focus();
    },
    get code() { return $("#embed_code").value; },
    get src() { return src; },
  };
}

/* ------------------------------------------------------------ host control */
/**
 * Lets the page that embeds this one drive it (the message table is at the top of this file).
 *   sim      the simulator's key: "lcm", "ccm", "dma", "cew", "silbot", "bhs"
 *   methods  { play, pause, step, reset, set, … }: each takes the message's params and may return a value or
 *            a promise; "state" is always there and answers with `state()`
 *   state    () => a plain object describing the run now (it is cloned across the frame boundary)
 *   origin   the only origin listened to and answered (the link's `origin=`); absent: any
 * Returns { active, ready(), update(event) }: call `ready()` once the simulator can be driven, and
 * `update("update" | "end")` when the run changes on its own. Outside a frame it does nothing.
 */
export function hostMessages({ sim, methods, state, origin = null }) {
  const host = window.parent;
  const active = host !== window;
  const target = origin || "*";
  const all = { ...methods, state: () => state() };
  const post = (message) => { if (active) host.postMessage(message, target); };
  const snapshot = () => { try { return state(); } catch { return null; } };

  if (active) {
    window.addEventListener("message", async (e) => {
      const m = e.data;
      if (e.source !== host || !m || typeof m !== "object" || typeof m.type !== "string" || !m.type.startsWith("mm:")) return;
      if (origin && e.origin !== origin) return;
      const call = m.type === "mm:call";
      const name = call ? m.method : m.type.slice(3);
      if (!call && !(name in all)) return; // our own kind of message coming back, or one for another version
      try {
        if (!(name in all)) throw new Error(`unknown method ${name} (${Object.keys(all).join(", ")})`);
        const { type, id, method, params, ...rest } = m;
        const result = await all[name](call ? params ?? {} : { ...rest, ...(params ?? {}) });
        if (call) post({ type: "mm:result", id, ok: true, result: result ?? snapshot() });
        else post({ type: "mm:state", sim, id, event: "reply", state: snapshot() });
      } catch (err) {
        const error = String(err?.message ?? err);
        if (call) post({ type: "mm:result", id: m.id, ok: false, error });
        else post({ type: "mm:error", sim, id: m.id, error });
      }
    });
  }
  return {
    active,
    methods: Object.keys(all),
    ready() { post({ type: "mm:ready", sim, methods: Object.keys(all), state: snapshot() }); },
    update(event = "update") { post({ type: "mm:state", sim, event, state: snapshot() }); },
  };
}
