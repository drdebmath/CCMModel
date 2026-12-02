// Checks the embedded simulator (`?embed`) and the `mm:*` messages in headless Chrome: a page that holds the
// simulator in an <iframe> sees only the picture and the chosen buttons, can start it when it is first seen,
// and can drive it with postMessage (play, pause, step, reset, set, state, call).
//
//   node scripts/embed-check.mjs [screenshot-dir]        (CHROME=/path/to/chrome where Chrome is not on PATH)
import { tmpdir } from "node:os";
import { join } from "node:path";
import { openBrowser } from "./lib/browser.mjs";

const { base, send, js, sleep, shot, key, until, check, finish, consoleErrors } = await openBrowser(process.argv[2] ?? join(tmpdir(), "ccm-embed"));
await send("Page.enable");
await send("Runtime.enable");
await send("Emulation.setDeviceMetricsOverride", { width: 1000, height: 700, deviceScaleFactor: 1, mobile: false });
await send("Emulation.setEmulatedMedia", { features: [{ name: "prefers-color-scheme", value: "light" }] });

const CASE = "algorithm=random_walk&family=path&nodes=8&agents=4&seed=7";
/** A page that embeds the simulator, as a reader's article would: an iframe, and a log of what it posts back. */
async function host(query, { height = 420, below = 0 } = {}) {
  await send("Page.navigate", { url: `${base}/__blank` });
  await until("document.readyState === 'complete'", 5000);
  await js(`(() => {
    window.__log = [];
    window.addEventListener("message", (e) => window.__log.push(e.data));
    document.body.innerHTML = ${JSON.stringify(below ? `<div style="height:${below}px"></div>` : "")} + '<iframe id="frame" width="640" height="${height}" style="border:0"></iframe>';
    document.getElementById("frame").src = ${JSON.stringify(`${base}/?embed&${query}`)};
  })()`);
  await until("window.__log.some((m) => m.type === 'mm:ready')", 15000);
}
const inFrame = (expr) => js(`document.getElementById("frame").contentWindow.eval(${JSON.stringify(expr)})`);
const post = (message) => js(`document.getElementById("frame").contentWindow.postMessage(${JSON.stringify(message)}, "*")`);
const log = () => js("window.__log");
const last = (type, filter = () => true) => js("window.__log").then((l) => [...l].reverse().find((m) => m.type === type && filter(m)));
const visible = (id) => inFrame(`(() => { const e = document.getElementById(${JSON.stringify(id)}); return !!e && !e.hidden && getComputedStyle(e).display !== "none" && e.getBoundingClientRect().width > 0; })()`);

/* ---------------------------------------------------------------- the frame */
await host(`${CASE}&autoplay=0`);
await inFrame("window.ccm.ready");
const ready = (await log()).find((m) => m.type === "mm:ready");
check("the frame says mm:ready once it can be driven, naming itself and its methods", ready?.sim === "ccm" && ["play", "pause", "step", "reset", "set", "state"].every((m) => ready.methods.includes(m)), JSON.stringify(ready?.methods));
check("embed mode: the page is body.embed", await inFrame("document.body.classList.contains('embed')"));
const hidden = [];
for (const id of ["settings", "hud", "inspector", "legend", "tools", "algorithm", "examples", "toggle_settings", "timeline"]) if (await visible(id)) hidden.push(id);
check("only the picture and the chosen buttons are shown (no panels, no algorithm menu)", hidden.length === 0, `visible: ${hidden.join(", ")}`);
const buttons = [];
for (const id of ["play", "reset", "playback", "step_event", "step_time"]) if (await visible(id)) buttons.push(id);
check("by default: play, reset and speed", buttons.join(",") === "play,reset,playback", buttons.join(","));
check("a link back to the full simulator, without the embed parameters", await inFrame(`(() => { const a = document.getElementById("embed_open"); return !!a && !/embed/.test(a.href) && /algorithm=random_walk/.test(a.href); })()`));
check("the case of the link is the case on screen (random walk, 4 agents)", await inFrame("ccm.stats.agents === 4 && ccm.stats.algorithm === 'random_walk'"));
check("autoplay=0: it waits for the play button", (await inFrame("ccm.state")) === "ready");
await shot("1-embed");

/* ----------------------------------------------------------------- messages */
await post({ type: "mm:play" });
check("mm:play starts it, and the frame answers with its state", await until("window.__log.some((m) => m.type === 'mm:state' && m.state?.state === 'running')", 4000));
await sleep(700);
await post({ type: "mm:pause" });
check("mm:pause stops it", await until("window.__log.some((m) => m.type === 'mm:state' && m.state?.state === 'paused')", 4000));
await post({ type: "mm:reset", id: "r1" });
await until("window.__log.some((m) => m.id === 'r1')", 4000);
const reset = await last("mm:state", (m) => m.id === "r1");
check("mm:reset answers (event: reply, with the command's id) and goes back to the start", reset?.event === "reply" && reset.state.frame === 0, JSON.stringify(reset?.state?.frame));
await post({ type: "mm:step", unit: "time", count: 2, id: "s1" });
await until("window.__log.some((m) => m.id === 's1')", 6000);
const stepped = await last("mm:state", (m) => m.id === "s1");
check("mm:step advances by that many rounds and stays paused", stepped?.state?.round >= 2 && stepped.state.state === "paused", JSON.stringify({ round: stepped?.state?.round, state: stepped?.state?.state }));
await post({ type: "mm:set", key: "agents", value: 3, id: "k1" });
await until("window.__log.some((m) => m.id === 'k1')", 6000);
const set = await last("mm:state", (m) => m.id === "k1");
check("mm:set changes a setting and builds the new run (3 agents)", set?.state?.agents === 3 && set.state.settings.agents === 3, JSON.stringify({ agents: set?.state?.agents }));
await post({ type: "mm:set", settings: { family: "star", nodes: 6, comm: "global" }, id: "k2" });
await until("window.__log.some((m) => m.id === 'k2')", 6000);
const several = await last("mm:state", (m) => m.id === "k2");
check("mm:set takes several settings at once", several?.state?.settings?.family === "star" && several.state.settings.comm === "global", JSON.stringify(several?.state?.settings && { family: several.state.settings.family, comm: several.state.settings.comm }));
await post({ type: "mm:set", algorithm: "rooted", id: "k3" });
await until("window.__log.some((m) => m.id === 'k3')", 6000);
check("mm:set can choose the algorithm", (await last("mm:state", (m) => m.id === "k3"))?.state?.algorithm === "rooted");
await post({ type: "mm:set", key: "nonsense", value: 1, id: "e1" });
await until("window.__log.some((m) => m.type === 'mm:error' && m.id === 'e1')", 3000);
check("an unknown setting is refused with mm:error", !!(await last("mm:error", (m) => m.id === "e1")));
await post({ type: "mm:call", method: "state", id: "c1" });
await until("window.__log.some((m) => m.type === 'mm:result' && m.id === 'c1')", 3000);
const called = await last("mm:result", (m) => m.id === "c1");
check("mm:call runs a method and answers with mm:result", called?.ok === true && called.result?.algorithm === "rooted", JSON.stringify(called?.result?.algorithm));
await post({ type: "mm:call", method: "explode", id: "c2" });
await until("window.__log.some((m) => m.type === 'mm:result' && m.id === 'c2')", 3000);
check("mm:call of an unknown method fails cleanly", (await last("mm:result", (m) => m.id === "c2"))?.ok === false);
await post({ type: "mm:play" });
await until("window.__log.some((m) => m.type === 'mm:state' && m.event === 'end') || true", 1000);
await inFrame("(() => { const s = document.getElementById('playback'); s.value = 'max'; s.dispatchEvent(new Event('change')); })()");
await until("window.__log.some((m) => m.type === 'mm:state' && m.event === 'end')", 20000);
check("at the end of the run the frame tells its host (event: end)", !!(await last("mm:state", (m) => m.event === "end")));

/* ----------------------------------------------------------------- controls */
await host(`${CASE}&autoplay=0&controls=play,step&open=0`);
const picked = [];
for (const id of ["play", "reset", "playback", "step_event", "step_time"]) if (await visible(id)) picked.push(id);
check("controls=play,step shows exactly those", picked.join(",") === "play,step_event,step_time", picked.join(","));
check("open=0 drops the link back to the simulator", await inFrame("!document.getElementById('embed_open')"));
await host(`${CASE}&autoplay=0&theme=dark&grid=0`);
check("theme=dark and grid=0 set the look", (await inFrame("document.documentElement.dataset.theme")) === "dark" && (await inFrame("document.body.classList.contains('no-grid')")));

/* ----------------------------------------------------------------- autoplay */
await host(CASE, { height: 420 });
check("by default an embedded demo plays by itself when first seen", await until(`document.getElementById("frame").contentWindow.ccm.state === "running" || document.getElementById("frame").contentWindow.ccm.state === "ended"`, 8000));
await host(CASE, { height: 420, below: 1600 });
await sleep(1200);
check("below the fold it waits until it is scrolled to", (await inFrame("ccm.state")) === "ready");
await js("window.scrollTo(0, 1500); true");
check("scrolled into view, it starts", await until(`document.getElementById("frame").contentWindow.ccm.state !== "ready"`, 8000));
await host(`${CASE}&loop=1&speed=max`);
await until(`document.getElementById("frame").contentWindow.ccm.state === "ended"`, 15000);
check("loop=1 starts again after the end", await until(`document.getElementById("frame").contentWindow.ccm.state === "running" || document.getElementById("frame").contentWindow.ccm.stats.frame < 2`, 6000));

/* ------------------------------------------------------------------- keys */
await host(`${CASE}&autoplay=0`);
await inFrame("document.getElementById('frame')?.focus(); true").catch(() => {});
await js(`document.getElementById("frame").contentWindow.focus(); true`);
await js(`document.getElementById("frame").contentWindow.document.body.dispatchEvent(new KeyboardEvent("keydown", { key: "s", bubbles: true })); true`);
check("in a frame the other keys are left to the page (S does not open settings)", await inFrame("document.getElementById('settings').hidden"));
await js(`document.getElementById("frame").contentWindow.document.body.dispatchEvent(new KeyboardEvent("keydown", { key: " ", bubbles: true })); true`);
check("Space plays and pauses it", await until(`document.getElementById("frame").contentWindow.ccm.state === "running"`, 4000));

/* ------------------------------------------------------------------ origin */
await host(`${CASE}&autoplay=0&origin=https://example.org`);
await post({ type: "mm:play", id: "o1" });
await sleep(700);
check("origin=… listens only to that origin: this host is ignored", (await inFrame("ccm.state")) === "ready" && !(await log()).some((m) => m.id === "o1"));

/* ------------------------------------------- the snippet the page offers */
await send("Page.navigate", { url: `${base}/?${CASE}` });
await until("!!window.ccm", 15000);
await js("window.ccm.ready");
await js("document.getElementById('export').click(); document.querySelector('[data-export=embed]').click(); true");
await until("!document.getElementById('embed_dialog').hidden", 3000);
const src = await js("ccm.embedDialog.src");
check("the embed dialog's address is an embedded copy of this case", /\?embed&/.test(src) && /algorithm=random_walk/.test(src), src);
await host(src.slice(src.indexOf("?embed&") + 7));
check("and it opens as an embedded simulator", await inFrame("ccm.stats.agents === 4 && document.body.classList.contains('embed')"));

check("no errors in the console", consoleErrors.length === 0, consoleErrors.slice(0, 3).join(" / "));
await finish();
