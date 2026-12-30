// End-to-end check of the simulator page (index.html) in headless Chrome, driven through the DevTools
// protocol: real clicks, keys and screenshots. It covers the shell (regions, shortcuts, theme cycle), the
// declarative settings panel, the transport and timeline, the four beats of a turn, the inspector, the marks
// of the assumption axes on the canvas, the export menu and links.
//
//   node scripts/ui-check.mjs [screenshot-dir]        (CHROME=/path/to/chrome where Chrome is not on PATH)
//
// Exits 1 if any check fails (see scripts/lib/browser.mjs for requirements).
import { readFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { openBrowser } from "./lib/browser.mjs";

const ROOT = fileURLToPath(new URL("..", import.meta.url));
const { base, send, js, sleep, shot, key, clickAt, click, until, check, finish, consoleErrors } =
  await openBrowser(process.argv[2] ?? join(tmpdir(), "ccm-ui"));

await send("Page.enable");
await send("Runtime.enable");
await send("Emulation.setDeviceMetricsOverride", { width: 1440, height: 900, deviceScaleFactor: 1, mobile: false });
await send("Emulation.setEmulatedMedia", { features: [{ name: "prefers-color-scheme", value: "light" }] });

/** Opens the simulator (a query makes a case) and waits for its first run. */
async function go(query = "") {
  await send("Page.navigate", { url: "about:blank" });
  await send("Page.navigate", { url: `${base}/${query}` });
  await until("!!window.ccm", 15000);
  await js("Promise.race([window.ccm.ready, new Promise((r) => setTimeout(r, 12000))])");
  if (process.env.VERBOSE) console.error("opened", query);
}
const state = () => js("ccm.state");
const stats = () => js("ccm.stats");
const rect = (sel) => js(`(() => { const r = document.querySelector(${JSON.stringify(sel)}).getBoundingClientRect(); return { x: r.x + r.width / 2, y: r.y + r.height / 2 }; })()`);
const press = async (sel) => { const p = await rect(sel); await clickAt(p.x, p.y); };
/** Runs to the end at once (max speed) and waits for the last frame. */
async function runToEnd() {
  await js("(() => { const s = document.getElementById('playback'); s.value = 'max'; s.dispatchEvent(new Event('change')); })()");
  await js("document.getElementById('play').click()");
  await until("ccm.state === 'ended'", 20000);
}
/** How many pixels of the canvas have the colour of design token `name` (each theme's own value, ±3 per channel). */
const pixels = (name) => js(`(() => {
  const canvas = document.getElementById("canvas"), ctx = canvas.getContext("2d");
  const probe = document.createElement("canvas"); probe.width = probe.height = 1;
  const px = probe.getContext("2d"); px.fillStyle = getComputedStyle(document.documentElement).getPropertyValue(${JSON.stringify(name)}).trim(); px.fillRect(0, 0, 1, 1);
  const [r, g, b] = px.getImageData(0, 0, 1, 1).data;
  const { data } = ctx.getImageData(0, 0, canvas.width, canvas.height);
  let n = 0;
  for (let i = 0; i < data.length; i += 4) if (Math.abs(data[i] - r) <= 3 && Math.abs(data[i + 1] - g) <= 3 && Math.abs(data[i + 2] - b) <= 3 && data[i + 3] > 250) n++;
  return n;
})()`);
const canvasHash = () => js(`(() => { const c = document.getElementById("canvas"); const d = c.getContext("2d").getImageData(0, 0, c.width, c.height).data; let h = 0; for (let i = 0; i < d.length; i += 4) h = (h * 31 + d[i] + d[i + 1] * 3 + d[i + 2] * 7) | 0; return h; })()`);

/* ============================================================== the page */
const t0 = Date.now();
await go();
check("page loads and shows the first run", true, `${Date.now() - t0} ms to first frame`);
check("starts in the ready state, with a run to play", (await state()) === "ready" && (await stats()).frames > 1, JSON.stringify(await stats()));
const handle = await js("Object.keys(window.ccm).sort().join(',')");
check("the test handle has the fields the kit names", ["caseLink", "host", "ready", "renderer", "settings", "state", "stats"].every((k) => handle.split(",").includes(k)), handle);
await sleep(300);
await shot("1-ready-light");

const REGIONS = ["stage", "canvas", "toolbar", "settings", "settings_body", "hud", "inspector", "legend", "tools", "timeline", "turn_caption",
  "shortcuts", "toast", "tip", "algorithm", "play", "step_event", "step_time", "reset", "playback", "toggle_settings", "docs_link", "scrub"];
const missing = await js(`${JSON.stringify(REGIONS)}.filter((id) => !document.getElementById(id))`);
check("the kit's regions and the toolbar's controls are all there, under the kit's ids", missing.length === 0, missing.join(", "));
const unnamed = await js(`[...document.querySelectorAll("button, a.btn")].filter((b) => !(b.getAttribute("aria-label") || b.textContent.trim() || b.title)).map((b) => b.id || b.className)`);
check("every button has a name for a screen reader", unnamed.length === 0, unnamed.join(", "));
const glyphs = await js(`[...document.querySelectorAll("button, .brand, [data-icon]")].map((e) => e.textContent.trim()).filter((t) => t.length === 1).join("").match(/[◈☀☾☰×▶‹›◌⏵⏸]/g) ?? []`);
check("no glyph stands in for an icon: they are inline SVG", glyphs.length === 0 && (await js("document.querySelectorAll('#toolbar svg').length")) >= 6, glyphs.join(""));
check("the toolbar holds the algorithm menu, the transport, speed and the docs link", await js(`["algorithm", "play", "step_event", "step_time", "reset", "playback", "docs_link"].every((id) => document.getElementById(id).closest("#toolbar"))`));

/* ============================================================= shortcuts */
await key("?", "Slash", 191, true);
check("? opens the keyboard overlay", await until("!document.getElementById('shortcuts').hidden", 2000));
const rows = await js(`[...document.querySelectorAll("#shortcuts .keys .combo")].map((c) => c.textContent.trim())`);
const wanted = await js("ccm.shortcuts.rows.filter((r) => !r.hidden).length");
check("the overlay is one table, written from the rows the key handler reads", rows.length === wanted && wanted >= 12, `${rows.length} lines for ${wanted} rows`);
check("it names the shared keys: Space, →, R, S, H, T, ?, Esc", ["Space", "→", "R", "S", "H", "T", "?", "Esc"].every((k) => rows.some((r) => r.split(" / ").includes(k))), rows.join(" | "));
await key("Escape", "Escape", 27);
check("Esc closes it", await js("document.getElementById('shortcuts').hidden"));

/* ================================================================== theme */
await js("localStorage.removeItem('ccm-theme'); true");
await go();
check("without a stored choice the system decides (no data-theme)", await js("!document.documentElement.dataset.theme"));
const seen = [];
for (let i = 0; i < 3; i++) {
  await key("t", "KeyT", 84);
  await sleep(120);
  seen.push(await js("document.documentElement.dataset.theme ?? 'system'"));
}
check("T cycles system → light → dark → system", seen.join(",") === "light,dark,system", seen.join(","));
await key("t", "KeyT", 84); // light
await key("t", "KeyT", 84); // dark
await sleep(150);
check("the choice is kept under ccm-theme and the page paints it before first paint", (await js("localStorage.getItem('ccm-theme')")) === "dark");
const darkNodes = await pixels("--surface-solid");
await key("t", "KeyT", 84); // system → the light scheme emulated here
await sleep(150);
const lightNodes = await pixels("--surface-solid");
check("the canvas repaints with the tokens when the theme changes (nodes take the surface token of each theme)", darkNodes > 80 && lightNodes > 80, `${darkNodes} px dark, ${lightNodes} px light`);
await go("?theme=dark");
check("?theme=dark shows dark without replacing the reader's own choice", (await js("document.documentElement.dataset.theme")) === "dark" && (await js("localStorage.getItem('ccm-theme')")) !== "dark");
await shot("2-dark");
await js("localStorage.removeItem('ccm-theme'); true");
await go();

/* ============================================================== settings */
const groups = () => js(`[...document.querySelectorAll("#settings_body details.group")].filter((g) => !g.hidden && g.offsetParent).map((g) => g.querySelector("summary").textContent.trim())`);
await js("ccm.settings.selectTab('model')");
const classic = await groups();
check("Drop and Freeze: the model tab shows Timing and its fixed assumptions", classic.includes("Timing") && classic.includes("Model assumptions") && !classic.includes("Dynamics & direction"), classic.join(" | "));
const fixedRows = await js(`document.querySelectorAll("#settings_body .field.fixed").length`);
check("an axis the algorithm does not vary is a fixed row, so the assumption stays visible", fixedRows >= 6, `${fixedRows} fixed rows`);
await js("(() => { const s = document.getElementById('algorithm'); s.value = 'random_walk'; s.dispatchEvent(new Event('change')); })()");
await sleep(200);
const walk = await groups();
check("Random walk dispersion: the survey axes appear, grouped by axis", ["Dynamics & direction", "Communication & node memory", "Agents, IDs & faults", "Timing"].every((g) => walk.includes(g)) && !walk.includes("Model assumptions"), walk.join(" | "));
const ids = await js(`["set-family", "set-nodes", "set-nodes-n", "set-agents", "set-seed", "set-dynamics", "set-direction", "set-comm", "set-whiteboard", "set-nodeIds", "set-agentIds", "set-faults", "set-crowded"].filter((id) => !document.getElementById(id))`);
check("every control has the id set-<key>", ids.length === 0, ids.join(", "));
await js("ccm.settings.selectTab('setup')");
const tabs = await js(`[...document.querySelectorAll("#settings_body .tab")].map((t) => t.textContent.trim())`);
check("the panel has tabs: Setup, Model, View", tabs.join(",") === "Setup,Model,View", tabs.join(","));

// Locks: what an algorithm fixes is shown, with the reason, and cannot be changed.
await js("(() => { const s = document.getElementById('algorithm'); s.value = 'rooted'; s.dispatchEvent(new Event('change')); })()");
await sleep(150);
const rootedLock = await js(`({ value: ccm.settings.values.placement, disabled: document.getElementById("set-placement").disabled, note: document.querySelector('[data-key="placement"] .lock-note')?.textContent ?? "" })`);
check("RootedDisp fixes the placement at node 0 and says why", rootedLock.value === "rooted" && rootedLock.disabled && /node 0/.test(rootedLock.note), JSON.stringify(rootedLock));
await js("(() => { const s = document.getElementById('algorithm'); s.value = 'leader_election'; s.dispatchEvent(new Event('change')); })()");
await sleep(150);
const election = await js(`({ agents: ccm.settings.values.agents, nodes: ccm.settings.values.nodes, disabled: document.getElementById("set-agents-n").disabled })`);
check("Leader election puts one agent on every node: the agent count follows the nodes", election.agents === election.nodes && election.disabled, JSON.stringify(election));
await js("(() => { const s = document.getElementById('algorithm'); s.value = 'rendezvous'; s.dispatchEvent(new Event('change')); })()");
await sleep(150);
const rendezvous = await js(`({ agents: ccm.settings.values.agents, labels: !document.querySelector('[data-key="labels"]').hidden, families: [...document.getElementById("set-family").options].map((o) => o.value).join(",") })`);
check("Rendezvous: two agents, the labels box, trees only", rendezvous.agents === 2 && rendezvous.labels && !/complete|grid|cycle/.test(rendezvous.families), JSON.stringify(rendezvous));
await js("(() => { const s = document.getElementById('algorithm'); s.value = 'mis'; s.dispatchEvent(new Event('change')); })()");
await sleep(150);
const misLock = await js(`({ agents: ccm.settings.values.agents, nodes: ccm.settings.values.nodes, agentsDisabled: document.getElementById("set-agents-n").disabled, placement: ccm.settings.values.placement, placementDisabled: document.getElementById("set-placement").disabled })`);
check("MIS by agents: one agent per node, the placement fixed at node 0", misLock.agents === misLock.nodes && misLock.agentsDisabled && misLock.placement === "rooted" && misLock.placementDisabled, JSON.stringify(misLock));
await js("(() => { const s = document.getElementById('algorithm'); s.value = 'mis_general'; s.dispatchEvent(new Event('change')); })()");
await sleep(150);
const generalLock = await js(`({ agents: ccm.settings.values.agents, nodes: ccm.settings.values.nodes, agentsDisabled: document.getElementById("set-agents-n").disabled, placementDisabled: document.getElementById("set-placement").disabled })`);
check("MIS by agents (general start): one agent per node, the placement left free", generalLock.agents === generalLock.nodes && generalLock.agentsDisabled && !generalLock.placementDisabled, JSON.stringify(generalLock));
await js("(() => { const s = document.getElementById('algorithm'); s.value = 'bfs_tree'; s.dispatchEvent(new Event('change')); })()");
await sleep(150);
const tree = await js(`({ agents: ccm.settings.values.agents, nodes: ccm.settings.values.nodes, placement: ccm.settings.values.placement, agentsLocked: document.getElementById("set-agents-n").disabled, placementLocked: document.getElementById("set-placement").disabled })`);
check("BFS tree: one agent on every node, the agent count follows the nodes and the placement is fixed", tree.agents === tree.nodes && tree.placement === "dispersed" && tree.agentsLocked && tree.placementLocked, JSON.stringify(tree));
await js("(() => { const s = document.getElementById('algorithm'); s.value = 'drop'; s.dispatchEvent(new Event('change')); })()");
await sleep(150);
check("choosing another algorithm lifts the locks and gives the reader's values back", await js(`!document.getElementById("set-placement").disabled && !document.getElementById("set-agents-n").disabled && ccm.settings.values.agents !== 2`));

// A change reaches the core, and the page says the run on screen is old.
await go();
check("no 'Reset to apply' badge while nothing has changed", await js("document.getElementById('dirty').hidden"));
await js("ccm.settings.set('agents', 3)");
check("changing a setting says 'Reset to apply'", await js("!document.getElementById('dirty').hidden"));
await click("#reset");
await until("ccm.state === 'ready' && ccm.stats.agents === 3", 6000);
check("Reset starts a new run from the new settings (3 agents), and clears the badge", (await stats()).agents === 3 && (await js("document.getElementById('dirty').hidden")), JSON.stringify(await stats()));
await js("document.getElementById('defaults').click()");
await click("#reset");
await until("ccm.stats.agents === 5", 6000);
check("Defaults put every setting back", (await stats()).agents === 5);

/* =============================================================== transport */
await go();
await press("#play");
check("Play starts the run (running)", await until("ccm.state === 'running'", 3000));
check("the button now says Pause", await js("document.getElementById('play').getAttribute('aria-label') === 'Pause'"));
await sleep(500);
await press("#play");
check("Pause stops it (paused, past frame 0)", (await state()) === "paused" && (await stats()).frame > 0, JSON.stringify(await stats()));
await js("document.activeElement.blur()");
await key(" ", "Space", 32);
check("Space plays", await until("ccm.state === 'running'", 3000));
await key(" ", "Space", 32);
check("Space pauses", await until("ccm.state === 'paused'", 3000));
await click("#reset");
await until("ccm.stats.frame === 0 && ccm.state === 'ready'", 4000);
const f0 = (await stats()).frame;
await click("#step_event");
await until("ccm.stats.frame > 0", 3000);
const f1 = (await stats()).frame;
check("Step one frame moves forward and stays paused", f0 === 0 && f1 > 0 && (await state()) === "paused", `${f0} → ${f1}`);
const r1 = (await stats()).round;
await click("#step_time");
await until(`ccm.stats.round > ${r1}`, 3000);
check("Step one round advances the round counter", (await stats()).round > r1, `${r1} → ${(await stats()).round}`);
await click("#step_back");
await until(`ccm.stats.round <= ${r1}`, 3000);
check("Back one frame goes back", (await stats()).round <= r1);
const total = (await stats()).frames;
await js(`(() => { const s = document.getElementById("scrub"); s.value = ${Math.floor(total / 2)}; s.dispatchEvent(new Event("input", { bubbles: true })); })()`);
await until(`ccm.stats.frame === ${Math.floor(total / 2)}`, 3000);
check("the timeline scrubber moves to any frame", (await stats()).frame === Math.floor(total / 2), JSON.stringify(await stats()));
check("the timeline says where it is", /Round \d+ \/ \d+/.test(await js("document.getElementById('frameLabel').textContent")), await js("document.getElementById('frameLabel').textContent"));
await key("ArrowRight", "ArrowRight", 39);
await until(`ccm.stats.frame > ${Math.floor(total / 2)}`, 3000);
check("→ steps one frame", (await stats()).frame > Math.floor(total / 2));
await runToEnd();
check("at max speed the run reaches its end", (await state()) === "ended", JSON.stringify(await stats()));
check("the HUD shows the result: all agents settled", (await stats()).settled === (await stats()).agents, JSON.stringify(await stats()));
await shot("3-ended");

/* ============================================ the four beats of a turn */
await go("?algorithm=random_walk&family=path&nodes=8&agents=4&comm=h-hop&hops=2&speed=turn:1000");
const heads = new Set();
const looks = new Set();
await click("#play");
for (let i = 0; i < 120 && heads.size < 4; i++) {
  const t = await js("document.getElementById('turnHead').textContent");
  const m = t.match(/\d (Who|Look|Decide|Move)/);
  if (m) heads.add(m[1]);
  if (m?.[1] === "Look") looks.add(await js("document.getElementById('probeInfo').textContent"));
  await sleep(40);
}
check("played a turn at a time, the caption names the four beats: Who, Look, Decide, Move", heads.size === 4, [...heads].join(","));
check("the caption is shown while a turn plays", await js("!document.getElementById('turn_caption').classList.contains('hidden')"));
check("the Look beat says what the communication axis lets an agent see", [...looks].some((t) => /within 2 hops/.test(t)), [...looks].join(" | "));
await shot("4-beat");
await click("#play");
await until("ccm.state === 'paused'", 3000);
for (const [comm, text] of [["none", /see nobody/], ["global", /every agent/], ["local", /own node/]]) {
  await go(`?algorithm=random_walk&family=path&nodes=8&agents=4&comm=${comm}&whiteboard=bits&speed=turn:1000`);
  let said = "";
  await click("#play");
  for (let i = 0; i < 100 && !text.test(said); i++) {
    if (/Look/.test(await js("document.getElementById('turnHead').textContent"))) said = await js("document.getElementById('probeInfo').textContent");
    await sleep(40);
  }
  check(`communication "${comm}": the Look beat describes it`, text.test(said), said.slice(0, 80));
}

// No communication and no whiteboard still runs: agents sense whether another agent shares their node.
await go("?algorithm=random_walk&family=path&nodes=8&agents=4&comm=none&whiteboard=none");
await sleep(600);
check("silent agents without a whiteboard still run (they sense occupancy)", /Completed/.test(await js("document.getElementById('message').textContent")), await js("document.getElementById('message').textContent"));
// A model the algorithm cannot run in is refused, with the reason on screen.
await go("?algorithm=random_walk&family=path&nodes=4&agents=9&comm=none&whiteboard=none&crowded=true");
await sleep(600);
check("a model the algorithm cannot run in is refused with its reason (crowded, silent, no whiteboard)", /communication or a whiteboard to count/.test(await js("document.getElementById('message').textContent")), await js("document.getElementById('message').textContent"));

// The topology families match the CLI's: a perfect balanced tree, a configurable bipartite split.
await go("?family=balanced_tree&nodes=14&agents=3&placement=rooted");
await sleep(600);
await click("#play");
await sleep(400);
check("a perfect balanced tree refuses an imperfect size, naming the sizes", /perfect balanced tree.*1, 3, 7, 15/i.test(await js("document.getElementById('message').textContent")), await js("document.getElementById('message').textContent"));
await go("?family=balanced_tree&nodes=15&agents=3&placement=rooted");
await click("#play");
await until("ccm.state !== 'loading'", 5000);
check("and builds at a perfect size", !/perfect balanced tree/i.test(await js("document.getElementById('message').textContent")), await js("document.getElementById('message').textContent"));
await go("?family=bipartite&nodes=10&agents=3&placement=rooted&bipartiteLeft=3");
await click("#play");
await until("ccm.state !== 'loading'", 5000);
check("a bipartite graph takes its left side from the panel", (await js("document.getElementById('set-bipartiteLeft') ? document.getElementById('set-bipartiteLeft').value : 'missing'")) === "3" && !/needs at least/.test(await js("document.getElementById('message').textContent")), await js("document.getElementById('message').textContent"));
await go("?family=bipartite&nodes=10&agents=3&placement=rooted&bipartiteLeft=10");
await click("#play");
await sleep(500);
check("a left side that leaves no right side is refused", /left side of a bipartite graph/.test(await js("document.getElementById('message').textContent")), await js("document.getElementById('message').textContent"));

// A round limit the link chose is honoured, not raised to the walk's default.
await go("?algorithm=random_walk&family=path&nodes=12&agents=6&placement=rooted&rounds=3");
await click("#play");
await until("ccm.state !== 'loading'", 5000);
const chosen = await js("document.getElementById('set-roundLimit-n') ? document.getElementById('set-roundLimit-n').value : document.getElementById('set-roundLimit').value");
check("an explicit round limit is kept for the random walk", String(chosen) === "3", String(chosen));
await go("?algorithm=random_walk&family=path&nodes=12&agents=6&placement=rooted");
await click("#play");
await until("ccm.state !== 'loading'", 5000);
const raised = await js("document.getElementById('set-roundLimit-n') ? document.getElementById('set-roundLimit-n').value : document.getElementById('set-roundLimit').value");
check("an unset round limit is raised to fit the walk", Number(raised) > 500, String(raised));

/* =============================================================== inspector */
await go("?algorithm=random_walk&family=cycle&nodes=10&agents=5&whiteboard=bits&agentIds=unique&nodeIds=labelled");
check("the inspector starts closed", await js("document.getElementById('inspector').hidden"));
await js("ccm.select('agent', 1)");
await until("!document.getElementById('inspector').hidden", 2000);
const insp = await js(`({ order: [...document.querySelectorAll("#inspector [data-group]")].map((g) => g.dataset.group), title: document.querySelector("#inspector [data-field=title]").textContent,
  rows: [...document.querySelectorAll("#inspector dt")].map((d) => d.textContent).join("|") })`);
check("the inspector has the kit's six groups in order", insp.order.join(",") === "identity,position,view,memory,next,why", insp.order.join(","));
check("it names the agent and shows identity, position, view and memory rows", insp.title === "Agent 1" && /Node/.test(insp.rows) && /State/.test(insp.rows), `${insp.title}: ${insp.rows}`);
await click("#step_event");
await click("#step_event");
await click("#step_event");
await sleep(200);
const why = await js("document.querySelector('#inspector [data-field=why]').textContent");
check("it explains, in plain English, why the agent acts as it does", why.length > 20, why);
const next = await js(`[...document.querySelectorAll('#inspector [data-group="next"] dt')].map((d) => d.textContent).join("|")`);
check("it shows the next move (node and port) once the run has one", /Next/.test(next) || /Via port/.test(next), next);
await js("ccm.select('node', 3)");
await sleep(150);
const nodeInfo = await js(`({ title: document.querySelector("#inspector [data-field=title]").textContent, rows: [...document.querySelectorAll("#inspector dt")].map((d) => d.textContent).join("|") })`);
check("a node can be inspected too (degree, label, ports, whiteboard)", nodeInfo.title === "Node 3" && /Degree/.test(nodeInfo.rows) && /Label/.test(nodeInfo.rows), JSON.stringify(nodeInfo));
await key("Escape", "Escape", 27);
check("Esc closes the inspector", await until("document.getElementById('inspector').hidden", 2000));
// A real click: the agents of the first frame stand on node 0, painted in the idle colour.
await click("#reset");
await until("ccm.state === 'ready'", 4000);
const spot = await js(`(() => {
  const c = document.getElementById("canvas"), ctx = c.getContext("2d"), probe = document.createElement("canvas"); probe.width = probe.height = 1;
  const px = probe.getContext("2d"); px.fillStyle = getComputedStyle(document.documentElement).getPropertyValue("--s-idle").trim(); px.fillRect(0, 0, 1, 1);
  const [r, g, b] = px.getImageData(0, 0, 1, 1).data, { data } = ctx.getImageData(0, 0, c.width, c.height); let sx = 0, sy = 0, n = 0;
  for (let i = 0; i < data.length; i += 4) if (Math.abs(data[i] - r) <= 3 && Math.abs(data[i + 1] - g) <= 3 && Math.abs(data[i + 2] - b) <= 3) { const p = i / 4; sx += p % c.width; sy += Math.floor(p / c.width); n++; }
  const box = c.getBoundingClientRect(); return n ? { x: box.left + sx / n, y: box.top + sy / n, n } : null; })()`);
check("agents are painted in the idle token's colour", !!spot, JSON.stringify(spot));
if (spot) {
  await clickAt(spot.x, spot.y);
  check("clicking an agent on the canvas inspects it", await until("!document.getElementById('inspector').hidden", 2000));
  await shot("5-inspector");
}
await key("Escape", "Escape", 27);

// The identifiers an agent shows: unique, anonymous.
await go("?algorithm=random_walk&family=cycle&nodes=8&agents=4&agentIds=anonymous");
await js("ccm.select('agent', 0)");
await sleep(150);
check("anonymous agents: the inspector says no ID is shown, and keeps the observer's index apart", /none: anonymous/.test(await js("document.getElementById('inspector').textContent")) && (await js("!!document.querySelector('#inspector .observer')")));
await go("?algorithm=random_walk&family=cycle&nodes=8&agents=4&agentIds=unique");
await js("ccm.select('agent', 2)");
await sleep(150);
check("unique agents: the inspector shows the ID others see", /ID shown to others/.test(await js("document.getElementById('inspector').textContent")));

/* ================================================== marks on the canvas */
// Each mark is drawn in the colour of its design token, so counting pixels of that colour tells it is there.
async function endOf(query) {
  await go(query);
  await runToEnd();
  await sleep(150);
}
await endOf("?algorithm=random_walk&family=complete&nodes=8&agents=6&whiteboard=none");
const boardOff = await pixels("--surface-solid");
await endOf("?algorithm=random_walk&family=complete&nodes=8&agents=6&whiteboard=bits&whiteboardBits=1");
const boardOn = await pixels("--surface-solid");
// A badge is an 11 px square that partly covers its node, so each adds roughly 50-80 surface pixels; how many
// nodes hold a record at the end depends on the walk, so require one badge's worth, not several.
check("a whiteboard is a badge on its node, filled with the surface token", boardOn > boardOff + 50, `${boardOff} → ${boardOn} pixels`);

// MIS by agents: a black node is filled with --n-mis-black and a grey one with --n-mis-grey, and the page names the result.
await endOf("?algorithm=mis&family=path&nodes=8");
const misBlack = await pixels("--n-mis-black");
const misGrey = await pixels("--n-mis-grey");
const misMessage = await js("document.getElementById('message').textContent");
check("MIS by agents: the run ends with black and grey nodes drawn in their tokens, and the summary says so", (await state()) === "ended" && misBlack > 80 && misGrey > 80 && /\d+ black and \d+ grey/.test(misMessage), `${misBlack} black px, ${misGrey} grey px, ${misMessage}`);
await shot("6-whiteboard");
await endOf("?algorithm=random_walk&family=complete&nodes=8&agents=6&faults=none");
const byzOff = await pixels("--f-byzantine");
await endOf("?algorithm=random_walk&family=complete&nodes=8&agents=6&whiteboard=bits&faults=weak-byzantine&faultCount=1");
const byzOn = await pixels("--f-byzantine");
check("a Byzantine agent has a double outline (token --f-byzantine), not a colour alone", byzOn > byzOff + 20, `${byzOff} → ${byzOn} pixels`);
check("the legend names it with the same mark", await js("!document.getElementById('legend_byzantine').hidden && !!document.querySelector('#legend_byzantine .dot-byzantine')"));
await shot("7-byzantine");
await endOf("?algorithm=random_walk&family=complete&nodes=8&agents=6&faults=none");
const crashOff = await pixels("--f-crash");
await endOf("?algorithm=random_walk&family=complete&nodes=8&agents=6&faults=crash&faultCount=2");
const crashOn = await pixels("--f-crash");
check("a crashed agent is crossed out (token --f-crash)", crashOn > crashOff + 10, `${crashOff} → ${crashOn} pixels`);
check("the legend crosses its dot the same way", await js("!document.getElementById('legend_crash').hidden && !!document.querySelector('#legend_crash .dot-crash')"));
await shot("8-crash");

/* ================================== the two literature algorithms (Pattanayak et al. 2021, Kshemkalyani et al. 2020) */
await endOf("?algorithm=fault_tolerant&family=grid&nodes=16&gridColumns=4&agents=10&placement=rooted&faults=crash&faultCount=3");
const tolerant = await stats();
check("crash-tolerant DFS dispersion: three agents crash and the seven survivors settle", tolerant.algorithm === "fault_tolerant" && tolerant.crashed === 3 && tolerant.settled === 7, JSON.stringify(tolerant));
check("it locks the model it is written for (static, face to face) and offers no Byzantine fault", (await js("ccm.settings.values.dynamics")) === "static" && (await js("ccm.settings.values.comm")) === "local" && !(await js("[...document.querySelectorAll('#settings_body select option')].some((o) => o.value === 'weak-byzantine')")));
await shot("9-fault-tolerant");
await endOf("?algorithm=dynamic&family=cycle&nodes=12&agents=12&placement=rooted&dynamics=1-interval");
const dynamicRun = await stats();
check("dynamic-graph dispersion on a rewired ring: all 12 settle in k - 1 = 11 rounds", dynamicRun.algorithm === "dynamic" && dynamicRun.settled === 12 && dynamicRun.rounds === 11, JSON.stringify(dynamicRun));
check("it locks global communication and labelled nodes (1-neighbourhood knowledge)", (await js("ccm.settings.values.comm")) === "global" && (await js("ccm.settings.values.nodeIds")) === "labelled");
await shot("10-dynamic");
await go("?algorithm=random_walk&family=cycle&nodes=10&agents=4&direction=undirected");
await js("ccm.seek(4)");
await sleep(150);
const undirected = await canvasHash();
await go("?algorithm=random_walk&family=cycle&nodes=10&agents=4&direction=directed");
await js("ccm.seek(4)");
await sleep(150);
const directed = await canvasHash();
check("a directed cycle is drawn with arrowheads (the picture differs from the undirected one)", undirected !== directed);
await shot("9-directed");
await go("?algorithm=random_walk&family=cycle&nodes=10&agents=4&dynamics=1-interval");
await runToEnd();
await shot("10-temporal");
check("an edge absent in a round is in the legend", await js("document.getElementById('legend').textContent.includes('edge absent')"));
await go("?algorithm=random_walk&family=cycle&nodes=10&agents=4&nodeIds=labelled");
const labelled = await canvasHash();
await go("?algorithm=random_walk&family=cycle&nodes=10&agents=4&nodeIds=anonymous");
const anonymous = await canvasHash();
check("labelled nodes show their names; anonymous ones do not", labelled !== anonymous);

/* ================================================================== export */
await go("?algorithm=random_walk&family=grid&nodes=12&gridColumns=4&agents=5");
await press("#export");
check("the export tool opens a menu", await until("!document.getElementById('export_menu').hidden", 2000));
const items = await js(`[...document.querySelectorAll("#export_menu [data-export]")].map((b) => b.dataset.export).join(",")`);
check("it offers PNG, CSV, link, embed snippet, JSON, and opening a saved run", items === "png,csv,link,embed,json,open", items);
await key("Escape", "Escape", 27);
check("Esc closes the menu", await js("document.getElementById('export_menu').hidden"));
const csv = await js("ccm.csv()");
const lines = csv.trim().split("\n");
check("the CSV has one row per frame", lines[0].startsWith("frame,round,phase,settled") && lines.length - 1 === (await stats()).frames, `${lines.length - 1} rows for ${(await stats()).frames} frames`);
const png = await js(`new Promise((r) => document.getElementById("canvas").toBlob((b) => r(b ? b.size : 0)))`);
check("the PNG of the view is a real image", png > 2000, `${png} bytes`);
const link = await js("ccm.caseLink()");
check("the link to the case names the algorithm and what differs from the defaults", /algorithm=random_walk/.test(link) && /(family|graph)=grid/.test(link) && /gridColumns=4/.test(link) && !/seed=/.test(link), link);
await press("#export");
await click('[data-export="embed"]');
await until("!document.getElementById('embed_dialog').hidden", 2000);
const embed = await js("document.getElementById('embed_code').value");
check("the embed snippet is an iframe of this case with ?embed", /<iframe/.test(embed) && /\?embed/.test(embed) && /algorithm=random_walk/.test(embed), embed.slice(0, 160));
await key("Escape", "Escape", 27);
check("Esc closes the embed window first", await js("document.getElementById('embed_dialog').hidden"));
await go(link.replace(/^[^?]*/, ""));
const again = await js("({ family: ccm.settings.values.family, cols: ccm.settings.values.gridColumns, nodes: ccm.settings.values.nodes, agents: ccm.settings.values.agents, algorithm: document.getElementById('algorithm').value })");
check("opening the link rebuilds the same case", again.family === "grid" && again.cols === 4 && again.nodes === 12 && again.agents === 5 && again.algorithm === "random_walk", JSON.stringify(again));

/* ======================================================= examples, compare */
await go();
await press("#examples");
check("the Examples menu opens, under the toolbar", await until("!document.getElementById('examples_menu').hidden", 2000));
const exampleTitles = await js(`[...document.querySelectorAll("#examples_menu .title")].map((t) => t.textContent)`);
check("it lists survey-model setups and the comparisons", exampleTitles.length >= 10 && exampleTitles.includes("Dynamic ring") && exampleTitles.some((t) => /Compare/.test(t)), exampleTitles.join(", "));
await click('#examples_menu [data-example="1"]');
await until("ccm.stats.algorithm === 'random_walk' && ccm.stats.family === 'cycle'", 6000);
check("an example sets the axes and starts its run (a one-way ring)", (await js("ccm.settings.values.direction")) === "directed" && (await stats()).algorithm === "random_walk", JSON.stringify(await stats()));
await press("#examples");
await click('#examples_menu [data-command="compare"]');
check("Compare opens the comparison panel with a row for each algorithm", await until("!document.getElementById('comparePanel').classList.contains('hidden') && document.querySelectorAll('#compareTable tbody tr').length >= 6", 20000));
await shot("11-compare");
await key("Escape", "Escape", 27);
check("Esc closes the panel", await js("document.getElementById('comparePanel').classList.contains('hidden')"));

/* =================================== MIS by agents from an arbitrary start */
await go("?algorithm=mis_general&family=path&nodes=8&placement=uniform");
// The run has thousands of frames, so go to the last one with the scrubber.
await click("#reset");
await until("ccm.state === 'ready' && ccm.stats.frames > 1", 10000);
await js(`(() => { const s = document.getElementById("scrub"); s.value = s.max; s.dispatchEvent(new Event("input", { bubbles: true })); })()`);
await until("ccm.stats.frame === ccm.stats.frames - 1", 6000);
await sleep(300);
const black = await pixels("--n-mis-black");
const grey = await pixels("--n-mis-grey");
check("MIS by agents (general start): black and grey nodes are drawn after a run", black > 80 && grey > 80, `${black} px black, ${grey} px grey`);
await shot("12-mis-general");

/* ====================================================== the kit's example */
// The kit's README builds its example schema; build it here, so that the example stays true.
const readme = readFileSync(join(ROOT, "web/kit/README.md"), "utf8");
const example = readme.match(/<!-- example-schema -->\s*```js\n([\s\S]*?)```\s*<!-- \/example-schema -->/)?.[1];
check("the kit README carries its example schema", !!example);
if (example) {
  await send("Page.navigate", { url: `${base}/__blank` });
  await until("document.readyState === 'complete'", 5000);
  const built = await js(`(async () => {
    document.head.insertAdjacentHTML("beforeend", '<link rel="stylesheet" href="/web/kit/tokens.css"><link rel="stylesheet" href="/web/kit/chrome.css">');
    document.body.innerHTML = '<div id="settings_body"></div>';
    const { buildSettings, readConfig } = await import("/web/kit/settings-kit.js");
    ${example}
    const changes = [];
    const panel = buildSettings(document.getElementById("settings_body"), schema, (k) => changes.push(k), { storage: "uicheck" });
    panel.set("agents", 12);
    const ids = ["set-agents", "set-agents-n", "set-nodes", "set-shape", "set-seed", "set-rigid", "set-delta", "set-memory", "set-scheduler"].filter((id) => !document.getElementById(id));
    return { ids, agents: readConfig(schema, panel.values).agents, local: "label" in readConfig(schema, panel.values), changes };
  })()`);
  check("the example schema builds, with set-<key> ids, readConfig and onChange", built.ids.length === 0 && built.agents === 12 && !built.local && built.changes.includes("agents"), JSON.stringify(built));
}

check("no errors in the console", consoleErrors.length === 0, consoleErrors.slice(0, 3).join(" / "));
await finish();
