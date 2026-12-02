/* Mobility Matters shared visual kit: the settings panel, built from one list.
 *
 * A simulator describes its settings once, as a schema `{ SETTINGS, GROUPS, TABS }`; this file draws the
 * panel from it, keeps the values, and reports every edit. The config sent to the core, the shareable
 * link (kit/link-kit.js) and the embed parameters are read from the same list. Nothing here knows a
 * simulator: what one setting does to another is the page's business, through `hooks`.
 *
 * One entry per setting:
 *
 *   { key, group, label, kind, value,      // kind: range | log | switch | select | number | line | text | fixed
 *     min, max, step,                      // range, log, number
 *     options,                             // select: [[value, label, optgroup?]] or (values) => [...]
 *     hint,                                // tooltip on the dotted-underlined label
 *     note,                                // (values) => a line under the control
 *     showIf, enabledBy, more,             // hide / grey out / fold under "More options" (functions of the values)
 *     parent,                              // drawn nested under that setting (it exists because of it)
 *     local,                               // true: the page's own, not sent to the core (readConfig)
 *     dice, placeholder, dialog, status,   // number: a "random" button · line: placeholder · text: its editor window
 *                                          //   (`status(values)` → { text, summary?, error? }: the line in the window and in the panel)
 *     text }                               // fixed: the words shown instead of a control ("Not modelled here")
 *
 * `label` may be a function of the values. A `fixed` entry is an assumption the simulator does not model:
 * a row that cannot be changed, whose hint names the value it is fixed at, so the model stays visible.
 *
 * Groups are `{ id, label, open, tab, showIf, describe, summaryId, className, slot }`: `describe(values)`
 * returns a sentence shown under the group's settings (in `#<summaryId>`, by default `#<id>-summary`);
 * `slot: { id, className }` leaves an empty element for the page to fill. `TABS` is `[[id, label], …]`;
 * a group with no `tab` sits above the tab bar.
 */
import { icon, renderIcons } from "./icons.js";

const LOG_STEPS = 1000;
const toLog = (n, s) => Math.round((LOG_STEPS * Math.log(n / s.min)) / Math.log(s.max / s.min));
const fromLog = (v, s) => Math.round(s.min * Math.pow(s.max / s.min, v / LOG_STEPS));
const decimals = (s) => (String(s.step ?? 1).split(".")[1] ?? "").length;
const escapeHtml = (t) => String(t).replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c]);
const textKind = (s) => s.kind === "text" || s.kind === "line";

/** The settings' default values, by key. */
export function defaults(schema) {
  return Object.fromEntries(schema.SETTINGS.map((s) => [s.key, s.value]));
}

/** The values a core is given: every setting that is neither `local` nor `fixed`, by key. */
export function readConfig(schema, values) {
  const config = {};
  for (const s of schema.SETTINGS) if (!s.local && s.kind !== "fixed") config[s.key] = values[s.key];
  return config;
}

/**
 * Builds the panel into `root`. `onChange(key, values)` fires on every edit (`key` is null after `apply`
 * and `reset`, which change several settings at once).
 *
 * options:
 *   info     { explain(key) -> { title, paras: [html], tip? } | null, explained: Set of keys }: the ⓘ cards
 *   storage  prefix of the localStorage keys ("lcm" → lcm-settings-tab, lcm-info-auto)
 *   hooks    the simulator's own rules:
 *     coerce(key, value, values) -> value      before a value is stored (a count fixed from outside, …)
 *     cascade(key, values, before, show)       after it is stored: settings that follow from it
 *     derive(values, show)                     at the start of every refresh: values computed from others
 *     refreshed(values, fields)                at the end of every refresh
 *     freezing(locks, values, saved)           while `freeze` applies an algorithm's locks
 */
export function buildSettings(root, schema, onChange, { info = null, storage = "sim", hooks = {} } = {}) {
  const { SETTINGS, GROUPS, TABS = [] } = schema;
  const byKey = Object.fromEntries(SETTINGS.map((s) => [s.key, s]));
  const values = defaults(schema);
  const fields = {};
  const dialogs = {};   // per `text` setting: its editor window
  const mores = [];     // per group: its "More options" box
  const groupBoxes = []; // per group: its <details>, for groups shown only sometimes
  const summaries = []; // per group with `describe`: [group, <p>]
  // Settings the chosen algorithm fixes: key -> { value, reason }. The user's own value is kept in `saved`
  // and put back when the algorithm no longer fixes it.
  let frozen = {};
  const saved = {};
  // Settings fixed by a whole model, with one reason: { values: {key: value}, min: {key: lowest}, reason }.
  let fixed = null;
  const optionsOf = (s) => (typeof s.options === "function" ? s.options(values) : s.options);
  const remember = (name, value) => { try { localStorage.setItem(`${storage}-${name}`, value); } catch {} };
  const recall = (name) => { try { return localStorage.getItem(`${storage}-${name}`); } catch { return null; } };

  // Tabs: a bar, one pane each; groups without a tab sit above them.
  const tabBar = document.createElement("div");
  tabBar.className = "tabs";
  tabBar.setAttribute("role", "tablist");
  tabBar.style.gridTemplateColumns = `repeat(${Math.max(1, TABS.length)}, 1fr)`;
  const panes = {};
  let tab = recall("settings-tab");
  if (!TABS.some(([id]) => id === tab)) tab = TABS[0]?.[0] ?? null;
  for (const [id, label] of TABS) {
    tabBar.insertAdjacentHTML("beforeend", `<button type="button" role="tab" class="tab" data-tab="${id}" id="tab-${id}" aria-controls="pane-${id}">${escapeHtml(label)}<span class="tab-lock" hidden></span></button>`);
    const pane = document.createElement("div");
    pane.className = "tab-pane";
    pane.id = `pane-${id}`;
    pane.dataset.tab = id;
    pane.setAttribute("role", "tabpanel");
    pane.setAttribute("aria-labelledby", `tab-${id}`);
    panes[id] = pane;
  }
  function selectTab(id) {
    if (!panes[id]) return;
    tab = id;
    for (const b of tabBar.querySelectorAll(".tab")) b.setAttribute("aria-selected", String(b.dataset.tab === id));
    for (const [pid, pane] of Object.entries(panes)) pane.hidden = pid !== id;
    remember("settings-tab", id);
  }
  tabBar.addEventListener("click", (e) => { const b = e.target.closest(".tab"); if (b) selectTab(b.dataset.tab); });
  tabBar.addEventListener("keydown", (e) => {
    const k = TABS.findIndex(([id]) => id === tab), d = e.key === "ArrowRight" ? 1 : e.key === "ArrowLeft" ? -1 : 0;
    if (!d) return;
    e.preventDefault();
    const next = TABS[(k + d + TABS.length) % TABS.length][0];
    selectTab(next);
    tabBar.querySelector(`[data-tab="${next}"]`).focus();
  });
  let tabsPlaced = !TABS.length;
  const placeTabs = () => { if (!tabsPlaced) { root.append(tabBar, ...Object.values(panes)); tabsPlaced = true; } };

  for (const g of GROUPS) {
    const own = SETTINGS.filter((x) => x.group === g.id);
    if (!own.length && !g.slot && !g.describe) continue; // an axis with nothing in this simulator is left out
    const details = document.createElement("details");
    details.className = g.className ? `group ${g.className}` : "group";
    details.open = g.open ?? true;
    details.dataset.group = g.id;
    details.innerHTML = `<summary><span class="chev" data-icon="chevron" data-size="14"></span>${escapeHtml(g.label)}</summary><div class="group-body"></div>`;
    groupBoxes.push({ group: g, details });
    const body = details.querySelector(".group-body");
    for (const s of own) {
      const field = document.createElement("div");
      field.className = s.parent ? "field sub-option" : "field";
      field.dataset.key = s.key;
      const id = `set-${s.key}`;
      // The help text shows on hovering the label (dotted underline).
      const text = typeof s.label === "function" ? s.label(values) : s.label;
      const label = (target) => `<label${target ? ` for="${target}"` : ""}${s.hint ? ` class="has-hint" title="${escapeHtml(s.hint)}"` : ""}>${text}</label>`;
      if (s.kind === "switch") {
        field.innerHTML = `<div class="field-top">${label(id)}<span class="switch"><input id="${id}" type="checkbox"><span></span></span></div>`;
      } else if (s.kind === "select") {
        field.innerHTML = `<div class="field-top">${label(id)}</div><select id="${id}"></select>`;
      } else if (s.kind === "number") {
        const dice = s.dice === true ? "Random value" : s.dice;
        field.innerHTML = `<div class="field-top">${label(id)}<input id="${id}" type="number" min="${s.min}" max="${s.max}" step="1">${dice ? `<button class="btn small outline" type="button" title="${escapeHtml(dice)}" aria-label="${escapeHtml(dice)}" data-icon="dice" data-size="15"></button>` : ""}</div>`;
      } else if (s.kind === "line") {
        field.innerHTML = `<div class="field-top">${label(id)}</div><input id="${id}" type="text" spellcheck="false" autocomplete="off" placeholder="${escapeHtml(s.placeholder ?? "")}">`;
      } else if (s.kind === "text") {
        // The editor opens in its own window; the panel shows a summary.
        field.innerHTML = `<div class="field-top">${label(`${id}-edit`)}<button id="${id}-edit" class="btn small outline" type="button">Edit…</button></div><div class="sub" id="${id}-summary"></div>`;
      } else if (s.kind === "fixed") {
        field.classList.add("fixed");
        field.innerHTML = `<div class="field-top">${label("")}<span class="fixed-value" id="${id}">${escapeHtml(s.text ?? "Not modelled here")}</span></div>`;
      } else {
        const range = s.kind === "log" ? `min="0" max="${LOG_STEPS}" step="1"` : `min="${s.min}" max="${s.max}" step="${s.step}"`;
        field.innerHTML = `<div class="field-top">${label(`${id}-n`)}<input id="${id}-n" type="number" min="${s.min}" max="${s.max}" step="${s.step ?? 1}"></div><input id="${id}" type="range" ${range} aria-label="${escapeHtml(text)}">`;
      }
      if (info?.explained.has(s.key)) {
        field.querySelector(".field-top label")?.insertAdjacentHTML("afterend",
          `<button type="button" class="info-btn" data-info="${s.key}" aria-label="What does this setting mean?" title="What does this setting mean?" aria-expanded="false">i</button>`);
      }
      if (s.note) field.insertAdjacentHTML("beforeend", `<div class="sub note"></div>`);
      body.append(field);
      fields[s.key] = field;
    }
    if (g.slot) {
      // Filled by the page (the algorithm's card, say).
      const slot = document.createElement("div");
      slot.className = g.slot.className ?? "";
      slot.id = g.slot.id;
      body.append(slot);
    }
    if (g.describe) {
      const summary = document.createElement("p");
      summary.className = "start-summary";
      summary.id = g.summaryId ?? `${g.id}-summary`;
      summary.setAttribute("aria-live", "polite");
      body.append(summary);
      summaries.push([g, summary]);
    }
    if (own.some((x) => x.more)) {
      const more = document.createElement("details");
      more.className = "more";
      more.dataset.more = g.id;
      more.innerHTML = `<summary><span class="chev" data-icon="chevron" data-size="12"></span>More options</summary><div class="more-body"></div>`;
      body.append(more);
      mores.push({ group: g.id, details: more, body: more.querySelector(".more-body"), main: body });
    }
    if (g.tab && panes[g.tab]) { placeTabs(); panes[g.tab].append(details); } else root.append(details);
  }
  placeTabs();
  if (tab) selectTab(tab);
  let built = false; // settings shown while the panel is built do not animate

  /** Marks the tabs holding a setting the chosen algorithm locks. */
  function markTabs() {
    for (const [id] of TABS) {
      const locked = Object.keys(frozen).some((key) => byKey[key] && GROUPS.find((g) => g.id === byKey[key].group)?.tab === id);
      const mark = tabBar.querySelector(`[data-tab="${id}"] .tab-lock`);
      mark.hidden = !locked;
      mark.title = locked ? "Some settings here are fixed by the algorithm" : "";
    }
  }
  for (const s of SETTINGS) if (s.kind === "text" && fields[s.key]) dialogs[s.key] = buildTextDialog(s, (text) => set(s.key, text));

  function clamp(s, v) {
    if (s.kind === "fixed") return s.value;
    if (s.kind === "switch") return Boolean(v);
    if (textKind(s)) return String(v);
    if (s.kind === "select") { const opts = optionsOf(s); return opts.some(([o]) => o === v) ? v : opts[0]?.[0] ?? s.value; }
    let n = Number(v);
    if (!Number.isFinite(n)) n = s.value;
    n = Math.min(s.max, Math.max(s.min, n));
    return s.kind === "log" || s.kind === "number" ? Math.round(n) : Number(n.toFixed(decimals(s)));
  }

  function show(key) {
    const s = byKey[key], f = fields[key], v = values[key], id = `set-${key}`;
    if (!f || s.kind === "fixed") return;
    if (s.kind === "switch") f.querySelector("input").checked = v;
    else if (s.kind === "select") {
      const sel = f.querySelector("select");
      let html = "", heading = null;
      for (const [o, t, g] of optionsOf(s)) {
        if (g !== heading) { html += `${heading ? "</optgroup>" : ""}${g ? `<optgroup label="${g}">` : ""}`; heading = g; }
        html += `<option value="${o}">${t}</option>`;
      }
      if (heading) html += "</optgroup>";
      if (sel.dataset.html !== html) { sel.innerHTML = html; sel.dataset.html = html; }
      sel.value = v;
    } else if (s.kind === "number") f.querySelector(`#${id}`).value = v;
    else if (s.kind === "text") { const t = dialogs[key].text; if (t.value !== v) t.value = v; }
    else if (s.kind === "line") { const input = f.querySelector("input"); if (input.value !== v) input.value = v; }
    else {
      f.querySelector(`#${id}`).value = s.kind === "log" ? toLog(v, s) : v;
      f.querySelector(`#${id}-n`).value = v;
    }
  }

  /** Re-derive everything that depends on other settings. */
  function refresh() {
    // Choices that stopped being valid fall back to the first valid one (in the list's order, so a
    // choice that depends on another is settled after it).
    for (const s of SETTINGS) {
      if (s.kind !== "select" || typeof s.options !== "function" || !fields[s.key]) continue;
      const opts = optionsOf(s);
      if (!opts.some(([o]) => o === values[s.key])) values[s.key] = opts[0]?.[0] ?? s.value;
      show(s.key);
    }
    hooks.derive?.(values, show);
    for (const s of SETTINGS) {
      if (s.kind !== "text" || !s.status || !fields[s.key]) continue;
      const st = s.status(values);
      if (!st) continue;
      const d = dialogs[s.key], summary = fields[s.key].querySelector(".sub");
      d.status.className = summary.className = st.error ? "sub error" : "sub";
      d.status.textContent = st.text ?? "";
      summary.textContent = st.summary ?? st.text ?? "";
    }
    // Main settings stay in the group; the rest go under "More options",
    // which is hidden when nothing in it applies.
    for (const m of mores) {
      let any = false;
      for (const s of SETTINGS.filter((x) => x.group === m.group)) {
        const more = typeof s.more === "function" ? s.more(values) : Boolean(s.more);
        (more ? m.body : m.main).append(fields[s.key]);
        if (more && (!s.showIf || s.showIf(values))) any = true;
      }
      for (const [, summary] of summaries) if (m.main.contains(summary)) m.main.append(summary);
      m.main.append(m.details);
      m.details.hidden = !any;
    }
    for (const s of SETTINGS) {
      const f = fields[s.key];
      if (!f) continue;
      if (typeof s.label === "function") f.querySelector("label").textContent = s.label(values);
      if (s.note) f.querySelector(".note").textContent = s.note(values);
      if (s.showIf) {
        const hide = !s.showIf(values);
        if (f.hidden && !hide && built) { // it appears because of a choice just made: let it fade in
          f.classList.remove("appear");
          void f.offsetWidth;
          f.classList.add("appear");
        }
        f.hidden = hide;
      }
      if (s.key === cardKey && f.hidden) closeInfo();
      // A setting the model fixes (`fix`) cannot be changed.
      const isFixed = Boolean(fixed && s.key in fixed.values);
      const wasFixed = f.classList.contains("locked");
      f.classList.toggle("locked", isFixed);
      f.title = isFixed ? fixed.reason : "";
      if (s.enabledBy || isFixed || wasFixed) {
        const on = (s.enabledBy ? s.enabledBy(values) : true) && !isFixed;
        f.classList.toggle("disabled", !on);
        for (const el of f.querySelectorAll("input, select, textarea")) el.disabled = !on;
      }
    }
    // Frozen settings: shown, locked, with the reason.
    for (const s of SETTINGS) {
      const f = fields[s.key], lock = frozen[s.key];
      if (!f) continue;
      f.classList.toggle("frozen", Boolean(lock));
      let note = f.querySelector(".lock-note");
      if (lock) {
        for (const el of f.querySelectorAll("input, select, textarea, button")) el.disabled = true;
        if (!note) { note = document.createElement("div"); note.className = "sub lock-note"; f.append(note); }
        note.innerHTML = `<span class="lock">${icon("lock", 12)}</span><span>${escapeHtml(lock.reason)}</span>`;
      } else note?.remove();
    }
    for (const { group, details } of groupBoxes) if (group.showIf) details.hidden = !group.showIf(values);
    for (const [g, summary] of summaries) summary.textContent = g.describe(values);
    hooks.refreshed?.(values, fields);
  }

  // Info cards: one at a time, inside the field it explains (so it moves with it into and out of
  // "More options"). Changing a setting opens its card unless the reader turned that off; ⓘ always does.
  let cardKey = null, cardTimer = 0;
  let autoCards = recall("info-auto") !== "0";
  function closeInfo() {
    const card = cardKey && fields[cardKey]?.querySelector(".info-card");
    if (cardKey) fields[cardKey]?.querySelector(".info-btn")?.setAttribute("aria-expanded", "false");
    if (card) {
      card.classList.add("leaving");
      const done = () => card.remove();
      card.addEventListener("animationend", done, { once: true });
      setTimeout(done, 400); // reduced motion: no animation to wait for
    }
    cardKey = null;
  }
  function showInfo(key, { focus = false } = {}) {
    const card = info?.explain(key);
    if (!card || !fields[key] || fields[key].hidden) { if (cardKey === key) closeInfo(); return; }
    const html = `<div class="info-head"><span class="info-mark" aria-hidden="true">i</span><span class="info-title">${escapeHtml(card.title)}</span>`
      + `<button type="button" class="info-close" aria-label="Close this explanation" title="Close">×</button></div>`
      + card.paras.map((x) => `<p>${x}</p>`).join("")
      + (card.tip ? `<p class="info-tip">${card.tip}</p>` : "")
      + `<label class="info-auto"><input type="checkbox"${autoCards ? " checked" : ""}> Explain a setting whenever I change it</label>`;
    let el = cardKey === key ? fields[key].querySelector(".info-card:not(.leaving)") : null;
    if (!el) {
      closeInfo();
      el = document.createElement("div");
      el.className = "info-card";
      el.setAttribute("role", "note");
      fields[key].append(el);
    }
    el.innerHTML = html; // same setting: the text follows the value without animating again
    cardKey = key;
    fields[key].querySelector(".info-btn")?.setAttribute("aria-expanded", "true");
    el.querySelector(".info-close").addEventListener("click", () => { closeInfo(); fields[key]?.querySelector(".info-btn")?.focus(); });
    el.querySelector(".info-auto input").addEventListener("change", (e) => {
      autoCards = e.target.checked;
      remember("info-auto", autoCards ? "1" : "0");
    });
    if (focus) el.querySelector(".info-close").focus({ preventScroll: true });
    el.scrollIntoView({ block: "nearest", behavior: matchMedia("(prefers-reduced-motion: reduce)").matches ? "auto" : "smooth" });
  }

  function set(key, v, notify = true) {
    const s = byKey[key];
    if (!s || s.kind === "fixed") return;
    if (frozen[key]) { show(key); return; } // locked by the algorithm
    const before = { ...values };
    // The model of the chosen algorithm wins: a fixed setting keeps its value, a bounded one its bound.
    if (fixed && key in fixed.values) v = fixed.values[key];
    if (fixed && key in fixed.min) v = Math.max(fixed.min[key], Number(v));
    if (hooks.coerce) v = hooks.coerce(key, v, values);
    values[key] = clamp(s, v);
    hooks.cascade?.(key, values, before, show);
    show(key);
    refresh();
    if (notify) onChange(key, values);
    // A slider fires on every step: explain once it settles.
    if (notify && autoCards && info?.explained.has(key)) {
      clearTimeout(cardTimer);
      cardTimer = setTimeout(() => showInfo(key), s.kind === "range" || s.kind === "log" ? 350 : 0);
    } else if (notify && cardKey === key) showInfo(key);
  }

  // ⓘ opens (or closes) the card of its setting.
  root.addEventListener("click", (e) => {
    const btn = e.target.closest(".info-btn");
    if (!btn) return;
    e.preventDefault();
    if (cardKey === btn.dataset.info) closeInfo(); else showInfo(btn.dataset.info, { focus: true });
  });

  for (const s of SETTINGS) {
    const f = fields[s.key], id = `set-${s.key}`;
    if (!f || s.kind === "fixed") continue;
    if (s.kind === "switch") f.querySelector("input").addEventListener("change", (e) => set(s.key, e.target.checked));
    else if (s.kind === "select") f.querySelector("select").addEventListener("change", (e) => set(s.key, e.target.value));
    else if (s.kind === "text") f.querySelector("button").addEventListener("click", () => dialogs[s.key].open(values[s.key]));
    else if (s.kind === "line") f.querySelector("input").addEventListener("change", (e) => set(s.key, e.target.value));
    else if (s.kind === "number") {
      f.querySelector(`#${id}`).addEventListener("change", (e) => set(s.key, e.target.value));
      f.querySelector("button")?.addEventListener("click", () => set(s.key, Math.floor(Math.random() * Math.min(s.max ?? 1e9, 1e9))));
    } else {
      f.querySelector(`#${id}`).addEventListener("input", (e) => set(s.key, s.kind === "log" ? fromLog(+e.target.value, s) : e.target.value));
      f.querySelector(`#${id}-n`).addEventListener("change", (e) => set(s.key, e.target.value));
    }
  }
  refresh();
  for (const s of SETTINGS) show(s.key);
  refresh();
  renderIcons(root);
  built = true;

  return {
    values,
    fields,
    set,
    /** The editor windows of the `text` settings, by key: { text, status, isOpen, open(value), close() }. */
    dialogs,
    /** Opens the info card of `key`, or closes the open one. */
    showInfo,
    closeInfo,
    /** Sets several settings at once (in the order given) and reports one change. */
    apply(entries) { for (const [key, value] of Object.entries(entries)) set(key, value, false); onChange(null, values); },
    reset() {
      for (const s of SETTINGS) values[s.key] = s.value;
      for (const [key, lock] of Object.entries(frozen)) values[key] = lock.value;
      refresh(); for (const s of SETTINGS) show(s.key); refresh(); onChange(null, values);
    },
    /** Lock settings for the chosen algorithm (`{ key: { value, reason } }`); earlier locks not named here are
     *  lifted and the user's own values come back. Each locked setting shows a lock and the reason. Reports no change. */
    freeze(locks) {
      for (const key of Object.keys(frozen)) {
        if (!(key in locks) && key in saved) { values[key] = saved[key]; delete saved[key]; }
      }
      for (const [key, lock] of Object.entries(locks)) {
        if (!(key in frozen)) saved[key] = values[key];
        values[key] = lock.value;
      }
      hooks.freezing?.(locks, values, saved);
      frozen = locks;
      for (const s of SETTINGS) show(s.key);
      refresh();
      markTabs();
    },
    /** Fix settings to the model an algorithm is defined in, and grey them out (null: free them again).
     *  `lock` is { values: { key: value }, min: { key: lowest value }, reason }. */
    fix(lock) {
      fixed = lock ? { values: lock.values ?? {}, min: lock.min ?? {}, reason: lock.reason ?? "" } : null;
      if (fixed) {
        for (const [key, v] of Object.entries(fixed.values)) { values[key] = clamp(byKey[key], v); show(key); }
        for (const [key, m] of Object.entries(fixed.min)) if (values[key] < m) { values[key] = clamp(byKey[key], m); show(key); }
      }
      refresh();
    },
    /** Shows a tab of the panel, by id. */
    selectTab,
    get frozen() { return frozen; },
    /** Extra values the panel's conditions read (the algorithm's family, say), then re-draw. */
    setContext(extra) { Object.assign(values, extra); refresh(); },
    refresh,
  };
}

/** The window for typing or pasting a `text` setting; `onInput(text)` fires on every edit.
 *  `s.dialog` is { id, title, help (html), label }: the ids `set-<key>` (the textarea) and
 *  `set-<key>-status` are fixed, so a page check can find them. */
function buildTextDialog(s, onInput) {
  const d = s.dialog ?? {};
  const id = d.id ?? `set-${s.key}-dialog`;
  const title = d.title ?? (typeof s.label === "string" ? s.label : s.key);
  const overlay = document.createElement("div");
  overlay.id = id;
  overlay.className = "overlay";
  overlay.hidden = true;
  overlay.innerHTML = `<div class="panel dialog wide" role="dialog" aria-modal="true" aria-labelledby="${id}_title">
    <button class="btn small close" data-action="close" aria-label="Close"><span data-icon="close" data-size="15"></span></button>
    <h2 id="${id}_title">${escapeHtml(title)}</h2>
    ${d.help ? `<p class="sub">${d.help}</p>` : ""}
    <textarea id="set-${s.key}" rows="14" spellcheck="false" autocomplete="off" aria-label="${escapeHtml(d.label ?? title)}"></textarea>
    <div class="dialog-foot"><span class="sub" id="set-${s.key}-status" aria-live="polite"></span><button class="btn primary" type="button" data-action="close">Done</button></div>
  </div>`;
  document.body.append(overlay);
  renderIcons(overlay);
  const text = overlay.querySelector("textarea");
  const close = () => { overlay.hidden = true; document.getElementById(`set-${s.key}-edit`)?.focus(); };
  text.addEventListener("input", () => onInput(text.value));
  overlay.addEventListener("click", (e) => { if (e.target === overlay || e.target.closest("[data-action=close]")) close(); });
  overlay.addEventListener("keydown", (e) => { if (e.key === "Escape") { e.stopPropagation(); close(); } });
  return {
    text,
    status: overlay.querySelector(`#set-${s.key}-status`),
    get isOpen() { return !overlay.hidden; },
    open(value) { if (text.value !== value) text.value = value; overlay.hidden = false; text.focus(); },
    close,
  };
}
