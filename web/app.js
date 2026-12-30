/* The page of the CCM Network Lab: the panels, the settings, the keyboard, links and embedding.
 *
 * The Rust application (crates/ccm-web) owns the run, the playback and the canvas. This file owns everything
 * around it, and the two talk through a small contract:
 *   page → Rust   `on_setting(key, text)` for every setting; `ccm_play`, `ccm_pause`, `ccm_step`, `ccm_reset`,
 *                 `ccm_seek`, `ccm_select`, `ccm_command`, `ccm_csv`, `ccm_state`, `ccm_redraw`
 *   Rust → page   `window.ccmHooks.setting(key, text)` (Rust changed a setting), `.state(json)` (the run
 *                 changed), `.select(json | null)` (what the inspector shows)
 * A hook must not call back into Rust while it runs, so the hooks only touch the page.
 * The test handle is `window.ccm` (web/kit/README.md). */
import { renderIcons, icon } from "./kit/icons.js";
import { buildSettings } from "./kit/settings-kit.js";
import { createInspector, createShortcuts, createTheme, createTip, createToast, measurePanels, toggleClean as setClean } from "./kit/shell.js";
import { buildEmbedDialog, copyText, hostMessages, linkQuery, pageAddress, readLink, setUpEmbed, whenFirstSeen } from "./kit/link-kit.js";
import { ALGORITHMS, ALGORITHM_KEYS, ALGORITHM_NAMES, ALIASES, MODEL_ALGORITHMS, ROOTED_ONLY, SCHEMA, SETTINGS, TREE_TASKS } from "./settings.js";

const $ = (id) => document.getElementById(id);
const escapeHtml = (t) => String(t).replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c]);
const byKey = Object.fromEntries(SETTINGS.map((s) => [s.key, s]));
const LIVE = new Set(["showEdges", "showPorts", "showAgents", "showSettled", "showUnsettled", "showScout", "skipStill"]);

const link = readLink(location.search, SCHEMA, { aliases: ALIASES });
const embedded = link.embed;
if (embedded) setUpEmbed(link);
renderIcons();

const toast = createToast($("toast"));
const tip = createTip($("tip"));

/* ---------------------------------------------------------------- the handle */
let resolveReady;
const handle = {
  ready: new Promise((resolve) => { resolveReady = resolve; }),
  state: "loading",
  settings: null,
  renderer: { frame: 0, theme: "", options: {}, selected: null },
  stats: {},
  caseLink: () => `${pageAddress()}?${caseQuery()}`,
  host: null,
  /** What the page checks (scripts/ui-check.mjs) drive besides the buttons: the inspector, the timeline, the CSV. */
  select: (kind, index = 0) => wasm?.ccm_select(kind, index),
  seek: (frame) => wasm?.ccm_seek(frame),
  csv: () => wasm?.ccm_csv() ?? "",
};
window.ccm = handle;

/* --------------------------------------------------------------------- theme */
let wasm = null;
const theme = createTheme({
  key: "ccm-theme",
  button: $("theme"),
  onChange: ({ dark }) => {
    handle.renderer.theme = dark ? "dark" : "light";
    window.dispatchEvent(new Event("ccm-theme")); // the canvas reads the tokens again
  },
});
theme.apply(link.theme ?? theme.current, !link.theme);

/* ----------------------------------------------------------------- algorithm */
const algorithmSelect = $("algorithm");
algorithmSelect.innerHTML = ALGORITHMS.map(([group, list]) =>
  `<optgroup label="${group}">${list.map(([key, name]) => `<option value="${key}">${name}</option>`).join("")}</optgroup>`).join("");
let algorithm = ALGORITHM_KEYS.includes(link.algorithm) ? link.algorithm : "drop";
algorithmSelect.value = algorithm;

/* ------------------------------------------------------------------ settings */
/** What Rust last heard for each key, so a value goes across once. */
const sent = {};
let muted = false;      // true while a value comes from Rust: it must not be sent back
let dirty = false;      // the settings differ from the run on screen
let run = { state: "loading" };

const asText = (value) => String(value);
function push(key, value, force = false) {
  const text = asText(value);
  if (!wasm || muted) return;
  if (!force && sent[key] === text) return;
  sent[key] = text;
  wasm.on_setting(key, text);
}
/** A round limit the user or a link chose is theirs: the engine raises only a default (see `prepare`). */
let roundLimitChosen = "roundLimit" in (link.settings ?? {});
function pushRoundLimitChosen(force = false) { push("roundLimitChosen", roundLimitChosen, force); }
function pushAll(force = false) {
  push("algorithm", algorithm, force);
  pushRoundLimitChosen(force);
  push("speed", $("playback").value, force);
  for (const s of SETTINGS) if (s.kind !== "fixed") push(s.key, settings.values[s.key], force);
}

/** What each algorithm fixes: the placement of the rooted ones, the agent count of the ones that decide it. */
function locksFor(a, values) {
  const locks = {};
  const name = ALGORITHM_NAMES[a];
  if (ROOTED_ONLY.includes(a)) locks.placement = { value: "rooted", reason: `${name} starts every agent at node 0.` };
  if (a === "fault_tolerant") {
    // Pattanayak et al. 2021: a static, undirected graph, face-to-face talk, unique IDs, crash faults.
    const why = "Crash-tolerant DFS dispersion is written for this model.";
    locks.dynamics = { value: "static", reason: why };
    locks.direction = { value: "undirected", reason: why };
    locks.comm = { value: "local", reason: why };
    locks.agentIds = { value: "unique", reason: why };
    locks.crowded = { value: false, reason: "It disperses at most one agent per node." };
  }
  if (a === "dynamic") {
    // Kshemkalyani et al. 2020: global communication and 1-neighbourhood knowledge (labelled nodes), no faults.
    const why = "Dynamic-graph dispersion is written for this model.";
    locks.comm = { value: "global", reason: "Impossible with only local communication for k \u2265 5." };
    locks.nodeIds = { value: "labelled", reason: "It needs 1-neighbourhood knowledge: impossible without it for k \u2265 3." };
    locks.direction = { value: "undirected", reason: why };
    locks.agentIds = { value: "unique", reason: why };
    locks.faults = { value: "none", reason: why };
    locks.crowded = { value: false, reason: "It disperses at most one agent per node." };
  }
  if (a === "leader_election") locks.agents = { value: values.nodes, reason: "Leader election puts one agent on every node." };
  if (a === "mis") locks.agents = { value: values.nodes, reason: "MIS starts all n agents on one node." };
  if (a === "mis_general") locks.agents = { value: values.nodes, reason: "MIS (general start) runs one agent per node, started anywhere." };
  if (TREE_TASKS.includes(a)) {
    locks.agents = { value: values.nodes, reason: "The BFS tree puts one agent on every node." };
    locks.placement = { value: "dispersed", reason: a === "bfs_tree" ? "One agent per node. ID 1 is the root." : "One agent per node. The agents elect the root." };
  }
  if (a === "rendezvous") {
    locks.agents = { value: 2, reason: "Rendezvous runs two agents." };
    locks.placement = { value: values.placement, reason: "Rendezvous starts its two agents on two seeded nodes." };
  }
  return locks;
}
function applyLocks() {
  settings.freeze(locksFor(algorithm, settings.values));
  pushAll();
}

function markDirty(on = true) {
  dirty = on && run.hasRun;
  $("dirty").hidden = !dirty;
}

function onSettingChange(key) {
  if (muted) return;
  if (key === "roundLimit") { roundLimitChosen = true; pushRoundLimitChosen(); }
  if (key === "nodes" || key === null || key === "placement") applyLocks();
  else push(key, settings.values[key]);
  if (!LIVE.has(key)) markDirty();
  syncAddress();
}

const settings = buildSettings($("settings_body"), SCHEMA, onSettingChange, { storage: "ccm" });
handle.settings = settings;
settings.setContext({ algorithm });

/** The setting `key` as text, back to the kind the panel holds. */
function fromText(key, text) {
  const kind = byKey[key]?.kind;
  if (kind === "switch") return text === "true";
  if (kind === "select" || kind === "line" || kind === "text") return text;
  return Number(text);
}

/** Rust changed a setting (a clamped number, a placement an algorithm needs): show it. */
function settingFromRust(key, text) {
  sent[key] = text;
  if (key === "algorithm") {
    if (ALGORITHM_KEYS.includes(text)) selectAlgorithm(text, { fromRust: true });
    return;
  }
  if (key === "speed") { $("playback").value = text; return; }
  if (!byKey[key] || byKey[key].kind === "fixed") return;
  muted = true;
  try {
    if (settings.frozen[key]) settings.values[key] = fromText(key, text);
    else settings.set(key, fromText(key, text), false);
  } finally { muted = false; }
}

function selectAlgorithm(key, { fromRust = false } = {}) {
  algorithm = key;
  algorithmSelect.value = key;
  settings.setContext({ algorithm: key });
  if (fromRust) {
    muted = true;
    try { settings.freeze(locksFor(key, settings.values)); } finally { muted = false; }
  } else {
    applyLocks();
    markDirty();
    syncAddress();
  }
  $("legendTip")?.setAttribute("title", ALGORITHM_NAMES[key] ?? key);
}
algorithmSelect.addEventListener("change", () => {
  selectAlgorithm(algorithmSelect.value);
  push("algorithm", algorithm);
  markDirty();
});

$("defaults").addEventListener("click", () => { roundLimitChosen = false; settings.reset(); toast("Settings back to their defaults"); });

/* ---------------------------------------------------------------- the speed */
if (link.speed) {
  const value = link.speed === "Infinity" ? "max" : link.speed;
  if ([...$("playback").options].some((o) => o.value === value)) $("playback").value = value;
}
$("playback").addEventListener("change", () => { push("speed", $("playback").value); syncAddress(); });

/* ------------------------------------------------------------------ inspector */
const inspector = createInspector($("inspector"), {
  noun: "agent",
  onClose: () => wasm?.ccm_select("none", 0),
});
inspector.card.querySelector("[data-action=center]").hidden = true;  // the layout never pans
inspector.card.querySelector(".insp-inset-wrap").hidden = true;      // a node has no private frame to draw
const row = ([label, value, kind]) => [kind === "observer"
  ? `<span class="observer" title="Shown to you, the observer. The agents cannot see it.">${escapeHtml(label)}</span>` : escapeHtml(label), escapeHtml(value)];

function showSelection(json) {
  if (!json) { inspector.show(false); handle.renderer.selected = null; updateInsets(); return; }
  const data = JSON.parse(json);
  const chip = data.chip
    ? `<span class="chip"><i class="dot" style="background:var(${data.chip.token})"></i>${escapeHtml(data.chip.label)}</span>` : "";
  inspector.title(data.title, chip);
  for (const group of ["identity", "position", "view", "memory", "next"]) inspector.rows(group, (data[group] ?? []).map(row));
  inspector.why(data.why ? escapeHtml(data.why) : null, data.kind === "agent" ? "Its rule now" : "", "No rule applies to a node.");
  inspector.show(true);
  handle.renderer.selected = data.title;
  updateInsets();
}

/* --------------------------------------------------------------------- the HUD */
function showState(json) {
  run = JSON.parse(json);
  const was = handle.state;
  // A run loaded and not yet played is "ready", as in the other simulators.
  handle.state = run.state === "paused" && run.frame === 0 ? "ready" : run.state;
  const playing = run.playing;
  const play = $("play");
  play.innerHTML = `${icon(playing ? "pause" : "play")}<span class="label">${playing ? "Pause" : "Play"}</span>`;
  play.title = `${playing ? "Pause" : "Play"} (Space)`;
  play.setAttribute("aria-label", playing ? "Pause" : "Play");
  for (const id of ["step_event", "step_time", "reset"]) $(id).disabled = run.busy;
  $("step_back").disabled = run.busy || run.frame <= 0;
  const frames = Math.max(1, run.frames - 1);
  $("hud_bar").style.width = `${run.frames > 1 ? Math.round((100 * run.frame) / frames) : 0}%`;
  $("hud_agents").textContent = run.hasRun ? `${run.counts.settled} / ${run.agents}` : "—";
  $("count_settled").textContent = run.counts.settled;
  $("count_waiting").textContent = run.counts.waiting;
  $("count_unsettled").textContent = run.counts.unsettled;
  $("count_crashed").textContent = run.counts.crashed;
  $("count_byzantine").textContent = run.counts.byzantine;
  const walk = MODEL_ALGORITHMS.includes(algorithm);
  const faults = walk && settings.values.faults;
  $("legend_crash").hidden = !(run.counts.crashed > 0 || faults === "crash");
  $("legend_byzantine").hidden = !(run.counts.byzantine > 0 || (faults && faults.includes("byzantine")));
  $("hud_agents").title = "Settled agents out of all agents, in the frame on screen";
  if (!run.hasRun) markDirty(false);
  handle.renderer.frame = run.frame;
  handle.stats = {
    state: run.state, frame: run.frame, frames: run.frames, round: run.round, rounds: run.rounds,
    agents: run.agents, settled: run.counts.settled, unsettled: run.counts.unsettled, waiting: run.counts.waiting,
    crashed: run.counts.crashed, byzantine: run.counts.byzantine, algorithm: run.algorithm, family: run.family,
  };
  $("export").disabled = !run.hasRun;
  if (run.hasRun && !run.busy) resolveReady();
  if (handle.state !== was && handle.host) handle.host.update(handle.state === "ended" ? "end" : "update");
  if (handle.state === "ended" && link.loop) setTimeout(() => { if (handle.state === "ended") wasm?.ccm_reset(true); }, 1200);
}

window.ccmHooks = {
  setting: settingFromRust,
  state: showState,
  select: showSelection,
};

/* ------------------------------------------------------------------ transport */
function play() {
  if (!wasm) return;
  if (run.playing) { wasm.ccm_pause(); return; }
  if (dirty) { markDirty(false); wasm.ccm_reset(true); return; }
  wasm.ccm_play();
}
function newRun(autoplay = false) {
  if (!wasm) return false;
  markDirty(false);
  wasm.ccm_reset(autoplay);
  return true;
}
function step(unit, back = false) {
  if (!wasm) return;
  if (!run.hasRun || dirty) { newRun(false); toast("Started a run from these settings: step again"); return; }
  wasm.ccm_step(unit, back);
}
$("play").addEventListener("click", play);
$("reset").addEventListener("click", () => newRun(false));
$("step_event").addEventListener("click", () => step("event"));
$("step_time").addEventListener("click", () => step("time"));
$("step_back").addEventListener("click", () => step("event", true));
$("cancel").addEventListener("click", () => wasm?.ccm_command("cancel"));
$("close_compare").addEventListener("click", () => $("comparePanel").classList.add("hidden"));

/** The next slower (-1) or faster (+1) entry of the playback menu. */
function stepSpeed(by) {
  const select = $("playback"), options = [...select.options];
  const to = Math.max(0, Math.min(options.length - 1, select.selectedIndex + by));
  if (to === select.selectedIndex) return;
  select.selectedIndex = to;
  select.dispatchEvent(new Event("change", { bubbles: true }));
  toast(`Speed: ${options[to].text}`);
}

/* ---------------------------------------------------------- settings panel */
function toggleSettings(on = $("settings").hidden) {
  $("settings").hidden = !on;
  $("toggle_settings").setAttribute("aria-pressed", String(on));
  updateInsets();
}
$("toggle_settings").addEventListener("click", () => toggleSettings());
$("close_settings").addEventListener("click", () => toggleSettings(false));
if (matchMedia("(max-width: 1219px)").matches || embedded) toggleSettings(false);

/* ----------------------------------------------------------------- the layout */
/** Keeps the picture out from under the panels: the stage shrinks to the free area, and the Rust canvas, which
 *  watches the stage, fits the graph into it. */
function updateInsets() {
  const boxes = measurePanels(["settings", "legend", "turn_caption", "timeline", "inspector", "rendezvousPanel", "comparePanel"]);
  const stage = $("stage");
  const wide = innerWidth > 760;
  const left = wide && boxes.settings ? boxes.settings.right + 12 : 0;
  const rightEdge = [boxes.hud, boxes.inspector].filter(Boolean).map((b) => b.left);
  const right = innerWidth > 1219 && rightEdge.length ? innerWidth - Math.min(...rightEdge) + 12 : 0;
  const top = boxes.toolbar ? boxes.toolbar.bottom + 8 : 0;
  const lows = [boxes.timeline, boxes.turn_caption, boxes.legend].filter(Boolean).map((b) => b.top);
  const bottom = innerWidth > 760 && lows.length ? Math.max(0, innerHeight - Math.min(...lows) + 8) : 0;
  stage.style.left = `${embedded ? 0 : left}px`;
  stage.style.right = `${embedded ? 0 : right}px`;
  stage.style.top = `${embedded ? 0 : top}px`;
  stage.style.bottom = `${embedded ? 0 : bottom}px`;
  handle.renderer.insets = { left, right, top, bottom };
}
let insetTimer = 0;
const scheduleInsets = () => { cancelAnimationFrame(insetTimer); insetTimer = requestAnimationFrame(updateInsets); };
addEventListener("resize", scheduleInsets);
new ResizeObserver(scheduleInsets).observe($("toolbar"));
new ResizeObserver(scheduleInsets).observe($("hud"));
new ResizeObserver(scheduleInsets).observe($("turn_caption"));
new ResizeObserver(scheduleInsets).observe($("legend"));
new MutationObserver(scheduleInsets).observe($("turn_caption"), { attributes: true, attributeFilter: ["class", "hidden"] });
updateInsets();

function toggleClean() { setClean(); updateInsets(); }

/* -------------------------------------------------------------------- export */
const caseQuery = (speed = $("playback").value) => linkQuery({ values: settings.values, algorithm, playback: speed }, SCHEMA, {
  aliases: ALIASES,
  omit: (s, values) => (s.showIf && !s.showIf(values)) || s.local,
});
const embedDialog = buildEmbedDialog({
  query: caseQuery,
  speeds: () => [...$("playback").options].map((o) => [o.value, o.text]),
  speed: () => $("playback").value,
}, toast, { frameTitle: "Mobile-agent dispersion simulation" });
renderIcons($("embed_dialog"));
handle.embedDialog = embedDialog;

let addressTimer = 0;
function syncAddress() {
  if (embedded) return;
  clearTimeout(addressTimer);
  addressTimer = setTimeout(() => {
    const query = caseQuery();
    const plain = query === "algorithm=drop";
    const url = plain || query.length > 8000 ? pageAddress() : `${pageAddress()}?${query}`;
    try { history.replaceState(null, "", url + location.hash); } catch { /* a sandboxed frame */ }
  }, 250);
}

function download(name, type, data) {
  const url = URL.createObjectURL(new Blob([data], { type }));
  const a = document.createElement("a");
  a.href = url;
  a.download = name;
  document.body.append(a);
  a.click();
  a.remove();
  setTimeout(() => URL.revokeObjectURL(url), 2000);
}
const stamp = () => `ccm-${algorithm}-${settings.values.family}-n${settings.values.nodes}-s${settings.values.seed}`;
const exportPng = () => {
  const canvas = $("canvas");
  canvas.toBlob((blob) => {
    if (!blob) { toast("The browser could not make the image", true); return; }
    download(`${stamp()}.png`, "image/png", blob);
    toast("Image saved");
  });
};
const exportCsv = () => {
  if (!wasm || !run.hasRun) { toast("Run a simulation first", true); return; }
  download(`${stamp()}.csv`, "text/csv", wasm.ccm_csv());
  toast("CSV saved: one row per frame");
};
async function copyCaseLink() {
  if (await copyText(handle.caseLink())) toast("Link copied: it opens the simulator with these settings");
  else toast("Could not copy: the browser did not allow it", true);
}
const EXPORTS = {
  png: exportPng, csv: exportCsv, link: copyCaseLink, embed: () => embedDialog.open(),
  json: () => { if (run.hasRun) wasm.ccm_command("export-json"); else toast("Run a simulation first", true); },
  open: () => $("import").click(),
};
function closeMenus() {
  $("export_menu").hidden = true;
  $("examples_menu").hidden = true;
  $("export").setAttribute("aria-expanded", "false");
  $("examples").setAttribute("aria-expanded", "false");
}
$("export").addEventListener("click", (e) => {
  e.stopPropagation();
  const open = $("export_menu").hidden;
  closeMenus();
  $("export_menu").hidden = !open;
  $("export").setAttribute("aria-expanded", String(open));
});
for (const b of document.querySelectorAll("[data-export]")) b.addEventListener("click", () => EXPORTS[b.dataset.export]());
document.addEventListener("click", closeMenus);

/* ------------------------------------------------------------------- examples */
const WALK_EXAMPLES = [
  ["Dynamic ring", "1-interval connectivity: an adversary removes edges each round", "random_walk",
    { family: "cycle", nodes: 12, agents: 4, placement: "rooted", dynamics: "1-interval" }],
  ["One-way ring", "A directed cycle: edges cross one way, arrowheads show which", "random_walk",
    { family: "cycle", nodes: 10, agents: 5, placement: "rooted", direction: "directed" }],
  ["Whiteboards", "Settled agents write a claim on their node", "random_walk",
    { family: "grid", nodes: 20, gridColumns: 5, agents: 8, placement: "rooted", whiteboard: "bits", whiteboardBits: 1 }],
  ["Long-range sight", "Agents see everyone within two hops", "random_walk",
    { family: "path", nodes: 14, agents: 5, placement: "rooted", comm: "h-hop", hops: 2 }],
  ["A Byzantine agent", "One agent forges claims on every node it passes", "random_walk",
    { family: "complete", nodes: 8, agents: 6, placement: "rooted", whiteboard: "bits", whiteboardBits: 1, faults: "weak-byzantine", faultCount: 1 }],
  ["Crash fault", "One agent halts for good where it stands", "random_walk",
    { family: "grid", nodes: 16, gridColumns: 4, agents: 6, placement: "rooted", faults: "crash", faultCount: 1 }],
  ["Anonymous agents", "Agents carry no identifiers; nodes show only ports", "random_walk",
    { family: "tree", nodes: 15, agents: 6, placement: "rooted", agentIds: "anonymous", nodeIds: "anonymous" }],
];
WALK_EXAMPLES.push(
  ["Crash-tolerant DFS", "Pattanayak et al. 2021: three agents crash, the search restarts and the survivors disperse", "fault_tolerant",
    { family: "grid", nodes: 16, gridColumns: 4, agents: 10, placement: "rooted", faults: "crash", faultCount: 3 }],
  ["Dynamic graph, global view", "Kshemkalyani et al. 2020: an adversary rewires a ring every round, one node fills per round", "dynamic",
    { family: "cycle", nodes: 12, agents: 12, placement: "rooted", dynamics: "1-interval", comm: "global", nodeIds: "labelled" }],
);
const COMMANDS = [
  ["Compare algorithms on these inputs", "RootedDisp, RootedAsync, Drop and Freeze, Help by Scouts, P1Tree and GeneralDisp", "compare"],
  ["Star preset", "The 9-node star of the RootedDisp worked example, compared", "compare-preset"],
  ["Compare schedules", "RootedAsync: synchronous against three seeded asynchronous orders", "compare-schedules", () => algorithm === "rooted_async"],
  ["Two groups", "GeneralDisp: two groups that meet, merge and chase", "two-groups"],
  ["Three groups", "GeneralDisp: three groups on a cycle", "three-groups"],
];
function buildExamples() {
  const menu = $("examples_menu");
  const items = [`<div class="menu-note">Survey model</div>`];
  WALK_EXAMPLES.forEach(([title, note], i) => items.push(
    `<button class="btn menu-item" role="menuitem" data-example="${i}"><span class="text"><span class="title">${title}</span><span class="note">${note}</span></span></button>`));
  items.push(`<div class="menu-note">Compare and presets</div>`);
  COMMANDS.forEach(([title, note, name, when]) => {
    if (when && !when()) return;
    items.push(`<button class="btn menu-item" role="menuitem" data-command="${name}"><span class="text"><span class="title">${title}</span><span class="note">${note}</span></span></button>`);
  });
  items.push(`<div class="menu-note">Saved runs</div>`);
  items.push(`<button class="btn menu-item" role="menuitem" data-command="open"><span class="text"><span class="title">Open a saved run…</span><span class="note">A JSON file from Save the run</span></span></button>`);
  menu.innerHTML = items.join("");
}
$("examples").addEventListener("click", (e) => {
  e.stopPropagation();
  const open = $("examples_menu").hidden;
  closeMenus();
  if (open) { buildExamples(); $("examples_menu").hidden = false; }
  $("examples").setAttribute("aria-expanded", String(open));
});
$("examples_menu").addEventListener("click", (e) => {
  const item = e.target.closest("[data-example], [data-command]");
  if (!item) return;
  closeMenus();
  if (item.dataset.example !== undefined) {
    const [title, , algo, values] = WALK_EXAMPLES[Number(item.dataset.example)];
    selectAlgorithm(algo);
    push("algorithm", algo);
    settings.reset();
    settings.apply(values);
    applyLocks();
    syncAddress();
    newRun(true);
    toast(`${title}: Reset restores your settings`);
  } else if (item.dataset.command === "open") {
    $("import").click();
  } else {
    wasm.ccm_command(item.dataset.command);
  }
});

/* ------------------------------------------------------------------ shortcuts */
function toggleFullscreen() {
  if (document.fullscreenElement) document.exitFullscreen();
  else document.documentElement.requestFullscreen?.().catch(() => toast("Full screen was refused by the browser", true));
}
document.addEventListener("fullscreenchange", () => {
  const on = Boolean(document.fullscreenElement);
  $("fullscreen").setAttribute("aria-pressed", String(on));
  $("fullscreen").innerHTML = icon(on ? "exitFullscreen" : "fullscreen");
});
$("fullscreen").addEventListener("click", toggleFullscreen);

function onEscape() {
  if (!$("export_menu").hidden || !$("examples_menu").hidden) { closeMenus(); return; }
  if (!$("embed_dialog").hidden) { $("embed_dialog").hidden = true; return; }
  if (inspector.open) { wasm?.ccm_select("none", 0); return; }
  if (!$("comparePanel").classList.contains("hidden")) { $("comparePanel").classList.add("hidden"); return; }
  if (document.body.classList.contains("clean")) toggleClean();
}

const shortcuts = createShortcuts({
  overlay: $("shortcuts"), button: $("help"),
  rows: [
    { label: "Play / pause", keys: [{ key: " ", run: play }] },
    { label: "Step one frame", keys: [{ key: "ArrowRight", shift: false, run: () => step("event") }] },
    { label: "Step one round", keys: [{ key: "ArrowRight", shift: true, run: () => step("time") }] },
    { label: "Back one frame", keys: [{ key: "ArrowLeft", run: () => step("event", true) }] },
    { label: "Reset with the current settings", keys: [{ key: "r", run: () => newRun(false) }] },
    { label: "Slower / faster playback", keys: [{ key: ",", run: () => stepSpeed(-1) }, { key: ".", run: () => stepSpeed(1) }] },
    { label: "Show / hide settings", keys: [{ key: "s", run: () => toggleSettings() }] },
    { label: "Hide panels (clean view)", keys: [{ key: "h", run: toggleClean }] },
    { label: "Full screen on / off", keys: [{ key: "f", shift: true, run: toggleFullscreen }] },
    { label: "Export PNG / CSV", keys: [{ key: "e", shift: false, run: exportPng }, { key: "e", shift: true, run: exportCsv }] },
    { label: "Theme: system → light → dark", keys: [{ key: "t", run: theme.cycle }] },
    { label: "Inspect · click an agent or a node", show: "Click" },
    { label: "Deselect / close", keys: [{ key: "Escape", always: true, run: onEscape }] },
    { label: "This help", keys: [{ key: "?", run: () => shortcuts.open(true) }] },
  ],
  guard: (e) => {
    if (embedded && e.key !== " ") return true;
    return !$("embed_dialog").hidden;
  },
});
handle.shortcuts = shortcuts;

/* --------------------------------------------------------------------- saved runs */
// Opening a saved run is handled by the application (it listens to #import); the page only tells the reader.
$("import").addEventListener("change", () => toast("Opening the saved run…"));

/* ---------------------------------------------------------------- host and embed */
const SETTING_KINDS = Object.fromEntries(SETTINGS.filter((s) => s.kind !== "fixed").map((s) => [s.key, s.kind]));
/** Resolves when a run that starts now has arrived: the application goes busy, then holds a run again. */
const waiters = [];
const nextRun = () => new Promise((resolve) => {
  const w = { busy: false, check() { if (run.busy) this.busy = true; else if (this.busy && run.hasRun) done(); } };
  const timer = setTimeout(done, 15000);
  function done() {
    clearTimeout(timer);
    const i = waiters.indexOf(w);
    if (i >= 0) waiters.splice(i, 1);
    resolve();
  }
  waiters.push(w);
});
const baseShowState = showState;
window.ccmHooks.state = (json) => { baseShowState(json); for (const w of [...waiters]) w.check(); };

function hostState() {
  return {
    state: handle.state, algorithm, speed: $("playback").value, frame: run.frame ?? 0, frames: run.frames ?? 0,
    round: run.round ?? 0, rounds: run.rounds ?? 0, agents: run.agents ?? 0, counts: run.counts ?? null,
    settings: { ...settings.values },
  };
}
async function hostSet({ key, value, settings: many, algorithm: algo, speed } = {}) {
  const asked = { ...(many ?? {}) };
  if (key !== undefined) asked[key] = value;
  const entries = {};
  for (const [name, raw] of Object.entries(asked)) {
    const k = ALIASES[name] ?? name;
    if (!(k in SETTING_KINDS)) throw new Error(`unknown setting ${name}`);
    entries[k] = SETTING_KINDS[k] === "switch" && typeof raw === "string" ? !/^(0|false|no|off)$/i.test(raw) : raw;
  }
  if (algo !== undefined) {
    if (!ALGORITHM_KEYS.includes(algo)) throw new Error(`unknown algorithm ${algo}`);
    selectAlgorithm(algo);
    push("algorithm", algo);
  }
  if (speed !== undefined) {
    const v = String(speed);
    if (![...$("playback").options].some((o) => o.value === v)) throw new Error(`unknown speed ${speed}`);
    $("playback").value = v;
    push("speed", v);
  }
  if (Object.keys(entries).length) {
    settings.apply(Object.fromEntries(SETTINGS.filter((s) => s.key in entries).map((s) => [s.key, entries[s.key]])));
    applyLocks();
  }
  if (algo !== undefined || Object.keys(entries).length) {
    const arrived = nextRun();
    newRun(false);
    await arrived;
  }
}
handle.host = hostMessages({
  sim: "ccm",
  origin: link.origin,
  state: hostState,
  methods: {
    play() { if (!run.playing) play(); },
    pause() { if (run.playing) wasm.ccm_pause(); },
    async step({ unit = "event", count = 1 } = {}) {
      if (!["event", "time"].includes(unit)) throw new Error(`unknown unit ${unit} (event, time)`);
      if (!run.hasRun || dirty) { const arrived = nextRun(); newRun(false); await arrived; }
      for (let i = 0; i < Math.max(1, Math.min(10000, Math.round(Number(count)) || 1)); i++) wasm.ccm_step(unit, false);
    },
    async reset() { const arrived = nextRun(); newRun(false); await arrived; },
    set: hostSet,
  },
});
handle.ready.then(() => handle.host.ready());

if (link.autoplay) handle.ready.then(() => whenFirstSeen(() => { if (handle.state === "ready") play(); }));
if (embedded && !link.grid) document.body.classList.add("no-grid");

/* ------------------------------------------------------------------ the engine */
/** main.js hands over the loaded module: every setting goes across, then the application starts. */
globalThis.ccmPage = {
  async attach(module) {
    wasm = module;
    pushAll(true);
    $("loading").hidden = true;
  },
  started() {
    $("loading").hidden = true;
    // The first run, paused at its start: the case a link describes, or the defaults.
    newRun(false);
  },
};
globalThis.ccmFailed = (error) => {
  document.body.classList.add("failed");
  $("loading").hidden = true;
  toast(`The simulator could not start: ${error?.message ?? error}`, true);
  resolveReady();
};
updateInsets();

// The case a link describes goes in last: everything it touches (the address, the locks, the panels) exists now.
settings.apply(link.settings);
applyLocks();
