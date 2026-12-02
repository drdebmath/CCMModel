# Mobility Matters visual kit

The part of a simulator page that is the same in every simulator: the colours, the floating panels, the
icons, the settings panel, links and embedding, and the page shell (theme, shortcuts, toast, inspector).
It has no dependencies, fetches nothing, and knows no simulator.

The kit lives here, in LCMmodel `web/kit/`. The other simulators (CCM, MobileAutomata, SILBOT,
BlackHoleSearch) carry a copy. A copy is never edited: change the kit here, then copy it again.

| File | What it gives |
|---|---|
| `tokens.css` | Design tokens: surface tokens for the chrome and semantic tokens for the picture (`--s-*` state, `--f-*` fault, `--e-*` edge, `--n-*` node, `--m-*` marks, `--x-*` matter, `--light-1..8`), in three theme blocks (light, dark by the system, dark by choice). One accent for every simulator. |
| `chrome.css` | `.panel`, `.btn`, `.group`, `.field`, `.switch`, `.badge`, `.menu`, `.overlay`, `.dialog`, `.keys`, `#toast`, `#tip`, the positions of the shell's regions, the breakpoints, `body.clean`, `body.embed`. Needs `tokens.css` first. |
| `icons.js` | Inline SVG icons: `icon(name, size)`, `renderIcons(root)` for `<span data-icon="play">`, `registerIcons({ logo: "<path …/>" })` for a simulator's own. |
| `settings-kit.js` | `buildSettings(root, schema, onChange, options)`: the settings panel from one list. `readConfig(schema, values)`, `defaults(schema)`. |
| `link-kit.js` | `readLink`, `linkQuery` (a run as a link), `setUpEmbed`, `whenFirstSeen`, `buildEmbedDialog` (`?embed`), `hostMessages` (the `mm:*` messages). |
| `shell.js` | `readTokens`, `createTheme`, `createToast`, `createTip`, `createShortcuts`, `createInspector`, `measurePanels`, `toggleClean`. |
| `kit.json` | The kit's version and a SHA-256 of every other file here. |

## Copying the kit into a simulator

From the simulator's repository, with LCMmodel checked out beside it:

```sh
node scripts/kit-check.mjs --sync ../LCMmodel/web/kit    # copy the kit and its manifest (--dir site/kit if not web/kit)
node scripts/kit-check.mjs                               # every file matches kit.json: run this in CI
```

`scripts/kit-check.mjs` is copied once, by hand, with `scripts/tokens-check.mjs` and `scripts/lib/browser.mjs`.
After a change to the kit in LCMmodel: `node scripts/kit-check.mjs --write` (add `--version 1.1.0` when
the change is one the copies must follow: a new token, a changed function, a changed message).

## The page

Two stylesheets, then the simulator's own; the stored theme is applied before the first paint:

```html
<script>try { const t = localStorage.getItem("lcm-theme"); if (t === "light" || t === "dark") document.documentElement.dataset.theme = t; } catch {}</script>
<link rel="stylesheet" href="web/kit/tokens.css">
<link rel="stylesheet" href="web/kit/chrome.css">
<link rel="stylesheet" href="web/styles.css">   <!-- only what this simulator adds -->
```

Every simulator uses these elements, so the stylesheet, the checks and a reader's habits carry over:

| Region | Element | Content |
|---|---|---|
| Stage | `#stage > canvas#canvas` | The simulation. |
| Toolbar | `#toolbar.panel.keep` | Brand, algorithm `<select id="algorithm">`, examples, `#play`, `#step_event`, `#step_time`, `#reset`, speed `<select id="playback">`, `#toggle_settings`, the "How it works" link. |
| Settings | `section#settings.panel` with `#settings_body` | Head (title, `#dirty` "Reset to apply" badge), the panel built by `buildSettings`, foot (`#defaults`). |
| HUD | `section#hud.panel` | One large number, a status line, a progress bar, key/value rows. |
| Inspector | `section#inspector.panel` (empty, hidden) | Filled by `createInspector`: six row groups in a fixed order. |
| Legend | `#legend.panel` | Colour dot, label and live count per state in use. |
| View tools | `#tools.panel` | Zoom, follow, fit, grid, measure, overlays, export, full screen, `#theme`, `#help`. |
| Overview | `#overview.panel` | Mini-map with the view rectangle (wide screens). |
| Caption | `#turn_caption.panel` | Whose turn it is, and what it does. |
| Timeline | `#timeline.panel` | Back-step, scrubber and frame label, for runs that can be replayed. |
| Overlays | `.overlay > .panel.dialog` | `#shortcuts` (filled by `createShortcuts`), the embed dialog, editors. |
| Transient | `#tip`, `#toast` | The hover label; the one-line message. |

The page publishes `--top-h`, `--hud-bottom` and `--tools-top` (`measurePanels`) whenever the window, the
toolbar or the HUD changes size, and gives the boxes to its renderer so the fitted picture never sits
under a panel.

### The test handle

Each page sets `window.<sim>` (`window.lcm`, `window.ccm`, `window.dma`, `window.cew`, `window.silbot`,
`window.bhs`). The page checks (`scripts/*-check.mjs`) read the page through it and through nothing else:

| Field | Meaning |
|---|---|
| `ready` | A promise resolved when the first frame is on screen. |
| `state` | `"loading"`, `"ready"`, `"running"`, `"paused"` or `"ended"`. |
| `settings` | What `buildSettings` returned (`values`, `set`, `apply`, `reset`, …). |
| `renderer` | The renderer: `frame`, `theme`, `options`, `selected`. |
| `stats` | The HUD's numbers (`time`, `events`, `robots`, …). |
| `caseLink()` | The link to the run on screen. |
| `host` | What `hostMessages` returned (`active` is false outside a frame). |

## Colours

A page writes no colour. Stylesheets use `var(--token)`; a canvas renderer reads the tokens when it
starts and after every theme change:

```js
import { createTheme, readTokens } from "./kit/shell.js";
let theme = {};
const readTheme = () => { theme = readTokens({ bg: "--canvas", idle: "--s-idle", crash: "--f-crash" }); draw(); };
createTheme({ key: "lcm-theme", button: document.getElementById("theme"), onChange: readTheme }).apply("system", false);
```

A fault is never told by colour alone: a crashed robot has a cross through its disc, a Byzantine one a
double outline, and the legend shows the same marks (`.dot.dot-crash`, `.dot.dot-byzantine`).
`scripts/tokens-check.mjs` fails on a colour written outside `tokens.css`.

## Settings

One list describes the panel, the config sent to the core, the link and the embed parameters. Groups
follow the axes of the Mobility Matters survey (`start`, `topology`, `movement`, `frames`, `visibility`,
`memory`, `faults`, `scheduler`); a group with no setting in a simulator is left out, and an axis the
simulator does not vary is shown as a `fixed` row, so the assumption stays visible.

<!-- example-schema -->
```js
const schema = {
  TABS: [["setup", "Setup"], ["model", "Model"]],
  GROUPS: [
    { id: "start", label: "Start & seed", tab: "setup", describe: (v) => `${v.agents} agents on a ${v.shape} of ${v.nodes} nodes.` },
    { id: "movement", label: "Movement", tab: "model" },
    { id: "memory", label: "Memory & lights", tab: "model" },
    { id: "scheduler", label: "Scheduler", tab: "model", open: false },
  ],
  SETTINGS: [
    { key: "agents", group: "start", label: "Agents", kind: "range", min: 1, max: 64, step: 1, value: 8,
      hint: "How many agents start on the graph." },
    { key: "nodes", group: "start", label: "Nodes", kind: "log", min: 4, max: 4096, value: 64 },
    { key: "shape", group: "start", label: "Graph", kind: "select", value: "ring",
      options: [["ring", "Ring"], ["grid", "Grid"], ["tree", "Random tree"]] },
    { key: "seed", group: "start", label: "Random seed", kind: "number", min: 0, max: 999999, step: 1, value: 7,
      dice: "Random seed", showIf: (v) => v.shape === "tree" },
    { key: "label", group: "start", label: "Run label", kind: "line", value: "", placeholder: "empty: none",
      local: true, more: true },
    { key: "rigid", group: "movement", label: "Rigid moves", kind: "switch", value: true,
      note: (v) => (v.rigid ? "An agent always reaches the node it chose." : "The adversary may stop it on the way.") },
    { key: "delta", group: "movement", parent: "rigid", label: "Least progress", kind: "range", min: 0.1, max: 1, step: 0.1, value: 0.5,
      enabledBy: (v) => !v.rigid },
    { key: "memory", group: "memory", label: "Memory", kind: "fixed", value: "log n bits", local: true,
      text: "Not modelled here", hint: "Fixed: every agent has O(log n) bits." },
    { key: "scheduler", group: "scheduler", label: "Scheduler", kind: "select", value: "fsync",
      options: [["fsync", "Fully synchronous"], ["ssync", "Semi-synchronous"], ["async", "Asynchronous"]] },
    { key: "script", group: "scheduler", label: "Activation script", kind: "text", value: "# one round per line\n0 1 2",
      showIf: (v) => v.scheduler === "ssync",
      dialog: { id: "script_editor", title: "Activation script", label: "Rounds", help: "The agents active in each round." },
      status: (v) => ({ text: `${v.script.split("\n").filter((l) => l && !l.startsWith("#")).length} rounds` }) },
  ],
};
```
<!-- /example-schema -->

```js
import { buildSettings, readConfig } from "./kit/settings-kit.js";
const settings = buildSettings(document.getElementById("settings_body"), schema, (key, values) => restart(readConfig(schema, values)),
  { storage: "sim" });
```

`buildSettings` returns `{ values, fields, set, apply, reset, freeze, fix, selectTab, frozen, refresh,
dialogs, showInfo, closeInfo, setContext }`. What one setting does to another is the page's, through
`options.hooks` (`coerce`, `cascade`, `derive`, `refreshed`, `freezing`); `freeze({ key: { value, reason } })`
locks the settings an algorithm fixes and shows the reason. Every control has the id `set-<key>` (a range
also has `set-<key>-n`, its number box; a `text` setting's `set-<key>` is the textarea of its window).
`scripts/ui-check.mjs` builds the schema above on the page, so this example stays true.

## Shell

```js
import { createInspector, createShortcuts, createTip, createToast, measurePanels, toggleClean } from "./kit/shell.js";
const toast = createToast(document.getElementById("toast"));
createShortcuts({ overlay: document.getElementById("shortcuts"), button: document.getElementById("help"), rows: [
  { label: "Play / pause", keys: [{ key: " ", run: play }] },
  { label: "Step", keys: [{ key: "ArrowRight", run: () => step("event") }] },
  { label: "Clean view", keys: [{ key: "h", run: () => toggleClean() }] },
  { label: "Theme", keys: [{ key: "t", run: theme.cycle }] },
  { label: "Pan · click to inspect", show: "Drag" },
] });
```

The `?` overlay is written from the same rows the keyboard handler reads, so the two cannot disagree.
Shared keys: `Space` play or pause, `→` step, `R` reset, `F` fit, `G` grid, `S` settings, `H` clean view,
`T` theme, `?` this list, `Esc` close.

### Inspector

`createInspector(card, { noun, onClose, onCenter })` builds the selection card with six groups, always in
this order (`INSPECTOR_GROUPS`), each `[data-group="…"]`:

| Group | Holds | Filled with |
|---|---|---|
| `identity` | Index or id, colour dot, state chip. | `title(text, chipHtml)`, `rows("identity", …)` |
| `position` | Coordinates, node or cell; the Center button. | `rows("position", …)` |
| `view` | What it perceives now, in its own frame; drawn in the small canvas. | `rows("view", …)`, `inset`, `caption(text)` |
| `memory` | Persistent memory, light, role, counters. | `rows("memory", …)` |
| `next` | Target and distance, or port. | `rows("next", …)` |
| `why` | The rule that fired, in the core's words. | `why(html, head, none)` |

The explanation comes from the core (`explain()` / `notes()`), not from the page. When there is none,
`why(null, "", "…")` says so in one plain line, so the card keeps its shape.

## Links and embedding

```js
import { hostMessages, linkQuery, readLink, setUpEmbed, whenFirstSeen } from "./kit/link-kit.js";
const link = readLink(location.search, schema, { aliases: { n: "agents" } });   // ?algorithm=…&n=12&speed=20
if (link.embed) setUpEmbed(link);                                               // ?embed&controls=play,reset
settings.apply(link.settings);
const query = linkQuery({ values: settings.values, algorithm, playback }, schema, { aliases: { n: "agents" } });
```

`?embed` shows the picture and the chosen buttons only (`controls=play,reset,step,speed`), starts when it
is first scrolled into view (`autoplay=0`: not until played), `loop=1` starts again after the end,
`open=0` drops the "Open in simulator" link, `theme=dark` and `grid=0` set the look.

The page that embeds a simulator can drive it with `window.postMessage`:

| Host sends | Parameters | The frame does |
|---|---|---|
| `mm:play`, `mm:pause` | | Plays, pauses. |
| `mm:step` | `unit`, `count` | Advances by that many steps, and stays paused. |
| `mm:reset` | | Starts the run again from the beginning. |
| `mm:set` | `key` and `value`, or `settings: { … }`; `algorithm`; `speed` | Changes settings and builds the new run. |
| `mm:state` | | Nothing; it answers. |
| `mm:call` | `method`, `params` | The same methods through one message type. |

| Frame sends | When |
|---|---|
| `{ type: "mm:ready", sim, methods, state }` | Once, when it can be driven. |
| `{ type: "mm:state", sim, state, event, id }` | After each command (`event: "reply"`, with the command's `id`), on every change (`"update"`) and at the end of the run (`"end"`). |
| `{ type: "mm:result", id, ok, result \| error }` | The answer to an `mm:call`. |
| `{ type: "mm:error", sim, id, error }` | A command that failed (an unknown setting, say). |

```js
const host = hostMessages({ sim: "lcm", origin: link.origin, state: () => ({ state, time, robots }),
  methods: { play, pause, step: ({ unit, count }) => step(unit, count), reset, set: ({ key, value }) => settings.set(key, value) } });
ready.then(() => host.ready());       // then host.update("update" | "end") when the run changes by itself
```

With `origin=https://example.org` in the frame's address, only that origin is listened to and answered.

## Checks

| Script | Fails when |
|---|---|
| `scripts/kit-check.mjs` | A file here differs from `kit.json`, is missing from it, or imports something outside the kit. |
| `scripts/tokens-check.mjs` | A colour is written outside `tokens.css`, a token is used but not declared, the dark blocks differ, or the page's computed tokens differ from the file. |
| `scripts/ui-check.mjs`, `embed-check.mjs`, `responsive-check.mjs` | The page stops behaving as this file says (shortcuts, inspector groups, the example schema, `mm:*` messages, layouts). |
