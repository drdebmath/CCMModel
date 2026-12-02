/* Mobility Matters shared visual kit: the page shell.
 *
 * What every simulator page does the same way, whatever it simulates:
 *   readTokens      the design tokens (kit/tokens.css) as a renderer needs them
 *   createTheme     system → light → dark, kept under `<sim>-theme`
 *   createToast     the one-line message at the bottom
 *   createTip       the label that follows the pointer
 *   createShortcuts the keyboard handler and the `?` overlay, both made from one table
 *   createInspector the selection card, with its six row groups in the same order everywhere
 *   measurePanels   publishes --top-h, --hud-bottom and --tools-top, and returns the panels' boxes
 *   toggleClean     the clean view (H): only `.panel.keep` stays
 *
 * Nothing here knows a simulator: no settings, no canvas, no run state. Each page owns those and
 * hands this file its elements and callbacks. */
import { icon } from "./icons.js";

/** Token values by name: `readTokens({ bg: "--canvas", idle: "--s-idle" })` → `{ bg: <the canvas colour>, idle: <the idle colour> }`.
 *  Read again after a theme change (createTheme's `onChange`); a `var()` inside a token arrives resolved. */
export function readTokens(names, root = document.documentElement) {
  const css = getComputedStyle(root);
  return Object.fromEntries(Object.entries(names).map(([key, name]) => [key, css.getPropertyValue(name).trim()]));
}

/* ------------------------------------------------------------------ theme */
export const THEMES = ["system", "light", "dark"];

/** The theme cycle. `key` is the localStorage key (`lcm-theme`); `button` gets the sun or moon and a click
 *  handler; `onChange({ theme, dark, saved })` runs after every change, so a renderer can re-read its tokens.
 *  The page applies the stored theme before first paint with an inline script that sets `html[data-theme]`. */
export function createTheme({ key, button = null, onChange = null }) {
  const root = document.documentElement;
  const media = matchMedia("(prefers-color-scheme: dark)");
  const stored = () => {
    try { const t = localStorage.getItem(key); return THEMES.includes(t) ? t : "system"; } catch { return "system"; }
  };
  /** Shows theme `t`; `save: false` is for a theme asked for by a link, which must not replace the reader's own. */
  function apply(t, save = true) {
    if (!THEMES.includes(t)) t = "system";
    if (t === "system") delete root.dataset.theme;
    else root.dataset.theme = t;
    const dark = t === "dark" || (t === "system" && media.matches);
    root.dataset.resolvedTheme = dark ? "dark" : "light";
    if (save) try { localStorage.setItem(key, t); } catch {}
    if (button) {
      button.innerHTML = icon(dark ? "sun" : "moon");
      button.title = `Theme: ${t} (T)`;
    }
    onChange?.({ theme: t, dark, saved: save });
  }
  const cycle = () => apply(THEMES[(THEMES.indexOf(stored()) + 1) % THEMES.length]);
  button?.addEventListener("click", cycle);
  media.addEventListener("change", () => { if (stored() === "system") apply("system"); });
  return {
    apply, cycle,
    /** The reader's stored choice: "system", "light" or "dark". */
    get current() { return stored(); },
    get dark() { return root.dataset.resolvedTheme === "dark"; },
  };
}

/* ------------------------------------------------------- toast and tooltip */
/** `toast(message, error = false)`: shows the message in `el` (`#toast`) for 2.5 s, an error for 8 s. */
export function createToast(el) {
  let timer = 0;
  return function toast(message, error = false) {
    el.textContent = message;
    el.className = error ? "error" : "";
    el.hidden = false;
    clearTimeout(timer);
    timer = setTimeout(() => { el.hidden = true; }, error ? 8000 : 2500);
  };
}

/** The hover label (`#tip`): `show(html, clientX, clientY)` puts it beside the pointer, `hide()` removes it. */
export function createTip(el) {
  return {
    el,
    show(html, clientX, clientY) {
      if (el.innerHTML !== html) el.innerHTML = html;
      el.style.left = `${clientX + 14}px`;
      el.style.top = `${clientY + 14}px`;
      el.hidden = false;
    },
    hide() { el.hidden = true; },
  };
}

/* -------------------------------------------------------------- shortcuts */
const KEY_NAMES = { " ": "Space", ArrowRight: "→", ArrowLeft: "←", ArrowUp: "↑", ArrowDown: "↓", Escape: "Esc", "-": "−" };
const keyOf = (e) => (e.key.length === 1 ? e.key.toLowerCase() : e.key);
const nameOf = (b) => b.show ?? `${b.shift ? "Shift + " : ""}${KEY_NAMES[b.key] ?? (b.key.length === 1 ? b.key.toUpperCase() : b.key)}`;
const escapeHtml = (t) => String(t).replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c]);

/**
 * The keyboard, from one table. Each row is one line of the `?` overlay and the keys that do it:
 *
 *   { label: "Play / pause", keys: [{ key: " ", run: play }] }
 *   { label: "Zoom in / out", keys: [{ key: "+", run: zoomIn }, { key: "=", run: zoomIn, hidden: true }, { key: "-", run: zoomOut }] }
 *   { label: "Fit the view", keys: [{ key: "f", shift: false, run: fit }] }       // Shift + F is another row
 *   { label: "Pan · click to inspect", show: "Drag" }                              // a line with no key
 *
 * `key` is `KeyboardEvent.key`, letters in lower case. `shift: true` needs Shift, `false` refuses it, absent
 * takes either. `show` replaces the name drawn on the key cap; `hidden` keeps a key out of the overlay;
 * `always` runs it even while the reader types in a field or `guard` says no (Esc). The overlay is written
 * from the same rows the handler reads, so the two cannot disagree.
 *
 * `overlay` is the `.overlay` element (`#shortcuts`), filled here; `button` opens it; `guard(e)` returns true
 * when the page wants the key for itself (an open dialog, an editor) or has already handled it.
 */
export function createShortcuts({ overlay, rows, button = null, guard = null, title = "Keyboard shortcuts" }) {
  const bindings = rows.flatMap((row) => row.keys ?? []);
  const titleId = `${overlay.id || "shortcuts"}_title`;
  overlay.innerHTML = `<div class="panel dialog" role="dialog" aria-modal="true" aria-labelledby="${titleId}">`
    + `<button class="btn small close" data-action="close" aria-label="Close">${icon("close", 15)}</button>`
    + `<h2 id="${titleId}">${escapeHtml(title)}</h2><div class="keys">`
    + rows.filter((row) => !row.hidden).map((row) => {
      const caps = row.show ? [row.show] : (row.keys ?? []).filter((b) => !b.hidden).map(nameOf);
      return `<span class="combo">${caps.map((c) => `<kbd>${escapeHtml(c)}</kbd>`).join(" / ")}</span><span>${row.label}</span>`;
    }).join("")
    + `</div></div>`;

  function open(on = true) {
    overlay.hidden = !on;
    if (on) overlay.querySelector("button").focus();
  }
  button?.addEventListener("click", () => open(true));
  overlay.addEventListener("click", (e) => { if (e.target === overlay || e.target.closest("[data-action=close]")) open(false); });

  const find = (e, always) => {
    const k = keyOf(e);
    return bindings.find((b) => b.key === k && Boolean(b.always) === always && (b.shift === undefined || b.shift === e.shiftKey));
  };
  window.addEventListener("keydown", (e) => {
    if (e.key === "Escape" && !overlay.hidden) { open(false); return; }
    const first = find(e, true);
    if (first) { first.run(e); return; }
    if (guard?.(e)) return;
    if (e.ctrlKey || e.metaKey || e.altKey || e.target.closest?.("input, select, textarea")) return;
    // Space or Enter on a focused button already clicks it; don't act twice.
    if ((e.key === " " || e.key === "Enter") && e.target.closest?.("button, a, summary")) return;
    const hit = find(e, false);
    if (hit) { e.preventDefault(); hit.run(e); }
  });
  return { open, get isOpen() { return !overlay.hidden; }, rows };
}

/* -------------------------------------------------------------- inspector */
/** The row groups of the inspector, in the order every simulator shows them (the plan's section 1.6 C):
 *  who it is, where it is, what it perceives, what it remembers, what it does next, and why. */
export const INSPECTOR_GROUPS = [
  ["identity", "Identity"],
  ["position", "Position"],
  ["view", "Local view"],
  ["memory", "Memory, light and state"],
  ["next", "Next move"],
  ["why", "Why"],
];

/**
 * Builds the selection card into `card` (`#inspector`) and returns its parts. The card always has the six
 * groups, in order; a simulator fills them and never adds or reorders one:
 *
 *   const insp = createInspector($("inspector"), { noun: "robot", onClose, onCenter });
 *   insp.title("Robot 4", chipHtml);                       // identity: the header, with the state chip
 *   insp.rows("identity", [["Algorithm", "Gathering"]]);   // rows of a group: [label, value] (value is HTML)
 *   insp.rows("position", [["Position", "12.00, −3.50"]]);
 *   insp.rows("view", [["Sees", "7 of 9 others"]]);
 *   draw(insp.inset);                                      // the local view, drawn in the entity's own frame
 *   insp.caption("Its own frame: its north is up");
 *   insp.why("It moves to the centre of the smallest circle around the robots it sees.", "If it looked now");
 *
 * An empty row list shows one "—" row, and `why(null, …, reason)` says in muted text why there is none, so
 * the card keeps its shape. `onCenter` is the Center button (in the Position group), `onClose` the close button.
 */
export function createInspector(card, { noun = "robot", onClose = null, onCenter = null } = {}) {
  const group = ([key, label]) => {
    if (key === "identity") {
      return `<div class="insp-group" data-group="identity"><h3><span data-field="title"></span><span data-field="status"></span><span class="spacer"></span>`
        + `<button class="btn small" data-action="close" title="Close (Esc)" aria-label="Close">${icon("close", 15)}</button></h3><dl></dl></div>`;
    }
    const head = `<h4 class="insp-group-head"><span>${label}</span>${key === "position"
      ? `<span class="spacer"></span><button class="btn small" data-action="center" title="Center view on this ${noun}" aria-label="Center view">${icon("target", 15)}</button>` : ""}</h4>`;
    const body = key === "why" ? `<p class="why" data-field="why"></p>`
      : key === "view" ? `<dl></dl><figure class="insp-inset-wrap"><canvas class="insp-inset" aria-label="What it perceives, in its own frame"></canvas><figcaption class="insp-inset-caption"></figcaption></figure>`
      : `<dl></dl>`;
    return `<div class="insp-group" data-group="${key}">${head}${body}</div>`;
  };
  card.innerHTML = INSPECTOR_GROUPS.map(group).join("");
  const part = (key) => card.querySelector(`[data-group="${key}"]`);
  card.querySelector("[data-action=close]").addEventListener("click", () => onClose?.());
  card.querySelector("[data-action=center]").addEventListener("click", () => onCenter?.());
  const whyEl = card.querySelector("[data-field=why]");
  return {
    card,
    /** The canvas of the local view (CSS size from kit/chrome.css; the simulator sets its pixel size and draws). */
    inset: card.querySelector(".insp-inset"),
    get open() { return !card.hidden; },
    show(on = true) { card.hidden = !on; },
    /** The header: the entity's name and its state chip (HTML: a `.chip` with the colour dot). */
    title(text, chipHtml = "") {
      card.querySelector("[data-field=title]").textContent = text;
      card.querySelector("[data-field=status]").innerHTML = chipHtml;
    },
    /** The rows of one group: `[[label, value], …]`. */
    rows(key, rows) {
      const list = rows.length ? rows : [["", "—"]];
      part(key).querySelector("dl").innerHTML = list.map(([k, v]) => `<dt>${k}</dt><dd>${v}</dd>`).join("");
    },
    /** One line under the local view: whose frame it is drawn in. */
    caption(text) { part("view").querySelector(".insp-inset-caption").textContent = text; },
    /** The explanation, in the core's words (`html`), under a small heading; or `none`, why there is none. */
    why(html, head = "", none = "No explanation for this one.") {
      whyEl.classList.toggle("none", !html);
      whyEl.innerHTML = html ? `${head ? `<span class="why-head">${escapeHtml(head)}</span>` : ""}${html}` : escapeHtml(none);
    },
  };
}

/* ----------------------------------------------------------------- layout */
/** The boxes of the panels now on screen (`null` for a hidden one), by element id. Also publishes the three
 *  lengths kit/chrome.css stacks panels with: --top-h (the toolbar's bottom edge), --hud-bottom and
 *  --tools-top. Call it when the window, the toolbar or the HUD changes size; hand the result to the
 *  renderer's `setInsets`, so the fitted picture never sits under a panel. */
export function measurePanels(ids, { toolbar = "toolbar", hud = "hud", tools = "tools" } = {}) {
  const box = (id) => {
    const el = document.getElementById(id);
    return el && !el.hidden && getComputedStyle(el).display !== "none" ? el.getBoundingClientRect() : null;
  };
  // In this order: the HUD sits under the toolbar on narrow screens, and other panels under the HUD,
  // so each length is published before the panels that are placed with it are measured.
  const root = document.documentElement.style;
  const boxes = {};
  boxes[toolbar] = box(toolbar);
  root.setProperty("--top-h", `${Math.round(boxes[toolbar]?.bottom ?? 0)}px`);
  boxes[hud] = box(hud);
  root.setProperty("--hud-bottom", `${Math.round(boxes[hud]?.bottom ?? 0)}px`);
  boxes[tools] = box(tools);
  root.setProperty("--tools-top", `${Math.round(boxes[tools]?.top ?? innerHeight)}px`);
  for (const id of ids) boxes[id] ??= box(id);
  return boxes;
}

/** The clean view: hides every panel but `.panel.keep` (the toolbar). Returns whether it is now on. */
export function toggleClean(on = !document.body.classList.contains("clean")) {
  document.body.classList.toggle("clean", on);
  return on;
}
