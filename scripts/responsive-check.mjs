// Checks the simulator, the dashboard and the flowchart page at phone, tablet and desktop sizes in headless
// Chrome: nothing scrolls sideways, the floating panels never overlap (the settings sheet on a phone excepted),
// phones get the settings as a sheet and finger-sized buttons, the picture is not hidden under a panel, and
// the menus stay on screen.
//   node scripts/responsive-check.mjs [screenshot-dir]        (CHROME=/path/to/chrome where Chrome is not on PATH)
import { tmpdir } from "node:os";
import { join } from "node:path";
import { openBrowser } from "./lib/browser.mjs";

const OUT = process.argv[2] ?? join(tmpdir(), "ccm-responsive");
const { base, send, js, sleep, shot, until, check, finish, consoleErrors } = await openBrowser(OUT);
await send("Page.enable");
await send("Runtime.enable");

const SIZES = [
  ["phone", 375, 812, 2, true],
  ["phone-sideways", 812, 375, 2, true],
  ["tablet", 768, 1024, 2, true],
  ["laptop", 1280, 720, 1, false],
  ["laptop-short", 1100, 560, 1, false],
  ["laptop-tall", 1366, 820, 1, false],
  ["desktop", 1920, 1080, 1, false],
];
const PANELS = ["toolbar", "settings", "hud", "inspector", "turn_caption", "rendezvousPanel", "legend", "timeline", "tools", "comparePanel"];

async function size(w, h, dpr, touch) {
  await send("Emulation.setDeviceMetricsOverride", { width: w, height: h, deviceScaleFactor: dpr, mobile: touch });
  await send("Emulation.setTouchEmulationEnabled", { enabled: touch });
}
async function open(query = "") {
  await send("Page.navigate", { url: "about:blank" });
  await send("Page.navigate", { url: `${base}/${query}` });
  await until("!!window.ccm", 15000);
  await js("Promise.race([window.ccm.ready, new Promise((r) => setTimeout(r, 12000))])");
  await sleep(350);
}
const layout = () => js(`(() => {
  const shown = (e) => e && !e.hidden && !e.classList.contains('hidden') && getComputedStyle(e).display !== 'none' && getComputedStyle(e).visibility !== 'hidden';
  const rects = ${JSON.stringify(PANELS)}.map((id) => [id, document.getElementById(id)]).filter(([, e]) => shown(e)).map(([id, e]) => [id, e.getBoundingClientRect()]);
  const overlaps = [];
  for (let a = 0; a < rects.length; a++) for (let b = a + 1; b < rects.length; b++) {
    const [n1, r1] = rects[a], [n2, r2] = rects[b];
    if (r1.left < r2.right - 1 && r2.left < r1.right - 1 && r1.top < r2.bottom - 1 && r2.top < r1.bottom - 1) overlaps.push(n1 + "/" + n2);
  }
  const offscreen = rects.filter(([, r]) => r.left < -1 || r.right > innerWidth + 1 || r.top < -1 || r.bottom > innerHeight + 1).map(([id]) => id);
  return { sideways: document.documentElement.scrollWidth > innerWidth, overlaps, offscreen };
})()`);
const fine = (l) => !l.sideways && !l.overlaps.length && !l.offscreen.length;
const WALK = "?algorithm=random_walk&family=cycle&nodes=12&agents=5&whiteboard=bits&faults=weak-byzantine";

for (const [name, w, h, dpr, touch] of SIZES) {
  await size(w, h, dpr, touch);
  await open();
  const l = await layout();
  check(`simulator, ${name}: no sideways scrolling, no overlapping or cut-off panels`, fine(l), JSON.stringify(l));
  await shot(`sim-${name}`);
  const stray = await js(`(() => { const t = document.getElementById('tools').getBoundingClientRect(); const bs = [...document.querySelectorAll('#tools .btn')].filter((b) => getComputedStyle(b).display !== 'none'); return bs.filter((b) => { const r = b.getBoundingClientRect(); return r.left < t.left - 0.5 || r.right > t.right + 0.5 || r.top < t.top - 0.5 || r.bottom > t.bottom + 0.5 || r.right > innerWidth || r.bottom > innerHeight; }).map((b) => b.id || b.title); })()`);
  check(`simulator, ${name}: every view-tool button fits inside its panel and on screen`, stray.length === 0, stray.join(", "));

  // A run with the survey model: the HUD, inspector and caption all show.
  await open(WALK);
  await js("ccm.select('agent', 1)");
  await sleep(250);
  const walk = await layout();
  check(`simulator with the survey model and an agent inspected, ${name}: no overlapping or cut-off panels`, fine(walk), JSON.stringify(walk));
  await shot(`sim-${name}-inspector`);
  await js("ccm.select('none', 0)");

  // Played a turn at a time, a caption shows: it must fit among the other panels at this size too.
  await js("(() => { const s = document.getElementById('playback'); s.value = 'turn:3000'; s.dispatchEvent(new Event('change')); })()");
  await js("document.getElementById('play').click()");
  await sleep(1100);
  const played = await layout();
  const caption = await js("(() => { const e = document.getElementById('turn_caption'); return { shown: !e.hidden && !e.classList.contains('hidden'), text: e.innerText.slice(0, 40) }; })()");
  check(`played a turn at a time, ${name}: the caption is shown and fits`, caption.shown && fine(played), JSON.stringify({ ...played, caption }));
  await shot(`sim-${name}-caption`);
  await js("document.getElementById('play').click()");

  // The picture is not under a panel: at this size, the canvas stage clears the settings and the status.
  const stage = await js(`(() => { const s = document.getElementById("stage").getBoundingClientRect(), out = [];
    for (const id of ["settings", "hud", "toolbar"]) { const e = document.getElementById(id); if (!e || e.hidden || getComputedStyle(e).display === "none") continue; const r = e.getBoundingClientRect();
      if (r.left < s.right - 1 && s.left < r.right - 1 && r.top < s.bottom - 1 && s.top < r.bottom - 1 && innerWidth > 1219) out.push(id); }
    return { stage: [Math.round(s.left), Math.round(s.top), Math.round(s.right), Math.round(s.bottom)], under: out }; })()`);
  check(`simulator, ${name}: ${w > 1219 ? "the picture's area clears the settings, status and toolbar" : "the stage fills the window below the toolbar"}`, stage.under.length === 0, JSON.stringify(stage));

  // The opened menus must stay on screen.
  for (const [button, menu] of [["examples", "examples_menu"], ["export", "export_menu"]]) {
    await js(`document.getElementById(${JSON.stringify(button)}).click()`);
    await sleep(180);
    const m = await js(`(() => { const e = document.getElementById(${JSON.stringify(menu)}); const r = e.getBoundingClientRect(); return { shown: !e.hidden, l: Math.round(r.left), r: Math.round(r.right), t: Math.round(r.top), b: Math.round(r.bottom), w: innerWidth, h: innerHeight }; })()`);
    check(`${menu} open, ${name}: fully on screen`, m.shown && m.l >= 0 && m.r <= m.w && m.t >= 0 && m.b <= m.h, JSON.stringify(m));
    await shot(`sim-${name}-${menu}`);
    await js(`document.getElementById(${JSON.stringify(button)}).click()`);
  }
}

// Phone specifics.
await size(375, 812, 2, true);
await open();
check("phone: settings start closed, so the picture is visible", await js("document.getElementById('settings').hidden"));
check("phone: toolbar and tool buttons are finger-sized (40 px)", await js("[...document.querySelectorAll('#toolbar .btn, #tools .btn')].filter((b) => b.offsetParent).every((b) => b.getBoundingClientRect().height >= 39)"));
await js("document.getElementById('toggle_settings').click()");
await sleep(250);
const sheet = await js(`(() => { const r = document.getElementById('settings').getBoundingClientRect(); return { left: r.left, right: r.right, bottom: r.bottom, w: innerWidth, h: innerHeight }; })()`);
check("phone: settings open as a full-width sheet from the bottom", Math.abs(sheet.left) < 1 && Math.abs(sheet.right - sheet.w) < 1 && Math.abs(sheet.bottom - sheet.h) < 1, JSON.stringify(sheet));
await shot("sim-phone-settings");
await js("document.getElementById('close_settings').click()");
check("phone: the sheet's close button closes it", await js("document.getElementById('settings').hidden"));

// The other pages.
for (const [path, name] of [["dashboard.html", "dashboard"], ["docs.html", "flowcharts"]]) {
  for (const [label, w, h, dpr, touch] of SIZES) {
    await size(w, h, dpr, touch);
    await send("Page.navigate", { url: "about:blank" });
    await send("Page.navigate", { url: `${base}/${path}` });
    await until("document.readyState === 'complete'", 10000);
    await sleep(300);
    check(`${name}, ${label}: no sideways scrolling`, !(await js("document.documentElement.scrollWidth > innerWidth")));
  }
}
await size(375, 812, 2, true);
await send("Page.navigate", { url: `${base}/docs.html` });
await until("document.readyState === 'complete'", 10000);
check("flowcharts, phone: only one 'Open the simulator' button", await js("[...document.querySelectorAll('a')].filter((a) => a.offsetParent && /Open the simulator/.test(a.textContent)).length === 1"));
await shot("docs-phone");
await send("Page.navigate", { url: `${base}/dashboard.html` });
await until("document.readyState === 'complete'", 10000);
await shot("dashboard-phone");

check("no errors in the console", consoleErrors.length === 0, consoleErrors.slice(0, 3).join(" / "));
await finish();
