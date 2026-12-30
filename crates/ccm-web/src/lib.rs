//! Main-thread browser application for CCM Network Lab.
//!
//! The worker remains deliberately small: this crate owns controls, graph
//! input generation, trace decoding, playback, JSON interchange, and Canvas
//! rendering.  Simulation transitions are provided only by `ccm-wasm`.

mod bfs_view;
mod dashboard;
mod docs;
mod general;
mod mis_general_view;
mod rendezvous_view;
mod scene;

use rendezvous_view::RendezvousData;

use js_sys::{Array, Int32Array, Object, Reflect, Uint32Array, Uint8Array};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::{cell::RefCell, rc::Rc};
use wasm_bindgen::{closure::Closure, prelude::wasm_bindgen, JsCast, JsValue};
use web_sys::{
    Blob, CanvasRenderingContext2d, Document, Element, Event, FileReader, HtmlAnchorElement,
    HtmlCanvasElement, HtmlElement, HtmlInputElement, HtmlSelectElement, MessageEvent, MouseEvent,
    ResizeObserver, Worker,
};

/// Shown when the engine and this page come from different deployments.
const STALE_PAGE: &str = "This site was updated after the page was opened, so playback would be incomplete. Reload the page (Ctrl+F5) and run again.";

const MAX_IMPORT_EDGES: usize = 200_000;
const MAX_IMPORT_AGENTS: usize = 10_000;
const MAX_IMPORT_FRAMES: usize = 1_000_002;
const MAX_PORT_LABEL_EDGES: usize = 180;
const MAX_PORT_LABEL_DEGREE: usize = 12;
const PORT_FONT: &str = "10px ui-monospace, SFMono-Regular, Menlo, monospace";
const PORT_CHIP_HEIGHT: f64 = 14.0;
const PORT_CHIP_PADDING: f64 = 4.5;
/// Room left outside a ring layout for the port chips and agent markers drawn
/// around each node.
const RING_LABEL_INSET: f64 = 14.0;

/// How far the two axes of a force-directed fit may diverge. Chosen so a
/// typical 16:9 canvas is filled while edge lengths stay readable as distance.
const STRETCH_LIMIT: f64 = 1.45;

/// Centre-seeking pull applied to the shorter axis of a force-directed layout.
const GRAVITY: f64 = 0.025;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Graph {
    pub family: String,
    #[serde(rename = "nodeCount")]
    pub node_count: usize,
    pub edges: Vec<u32>,
    #[serde(rename = "gridColumns")]
    pub grid_columns: usize,
    /// Defaulted so executions exported before trees were configurable still
    /// import cleanly under the same schema version.
    #[serde(rename = "treeBranching", default = "default_tree_branching")]
    pub tree_branching: usize,
}

const fn default_tree_branching() -> usize {
    2
}

#[allow(clippy::trivially_copy_pass_by_ref)]
const fn is_zero(value: &usize) -> bool {
    *value == 0
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Config {
    pub algorithm: String,
    pub family: String,
    pub placement: String,
    #[serde(rename = "nodeCount")]
    pub node_count: usize,
    #[serde(rename = "agentCount")]
    pub agent_count: usize,
    pub seed: u32,
    #[serde(rename = "roundLimit")]
    pub round_limit: u64,
    #[serde(rename = "gridColumns")]
    pub grid_columns: usize,
    /// Defaulted so executions exported before trees were configurable still
    /// import cleanly under the same schema version.
    #[serde(rename = "treeBranching", default = "default_tree_branching")]
    pub tree_branching: usize,
    /// Nodes on the left side of the complete bipartite graph; `0` splits the
    /// nodes as evenly as possible, as the CLI's plain `bipartite` does.
    /// Defaulted so exports from before the split was configurable import.
    #[serde(rename = "bipartiteLeft", default, skip_serializing_if = "is_zero")]
    pub bipartite_left: usize,
    #[serde(rename = "traceMode")]
    pub trace_mode: String,
    #[serde(rename = "maxTraceRecords")]
    pub max_trace_records: usize,
    #[serde(rename = "sampleEvery")]
    pub sample_every: usize,
    /// How many nodes the agents start grouped on under the `groups`
    /// placement. Defaulted so older exports still import.
    #[serde(default = "default_groups")]
    pub groups: usize,
    /// Rendezvous's two agent labels. Empty for other algorithms, and in
    /// exports from before rendezvous existed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub labels: Vec<u32>,
    /// The assumption axes beyond the classic model (`random_walk` only).
    /// Defaulted so older exports import as the classic model.
    #[serde(default, skip_serializing_if = "ModelConfig::is_classic")]
    pub model: ModelConfig,
}

const fn default_groups() -> usize {
    3
}

/// The Mobility Matters assumption axes of a run, as the page names them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ModelConfig {
    /// `static`, `1-interval` or `periodic`.
    pub dynamics: String,
    pub period: u32,
    /// `undirected` or `directed`.
    pub direction: String,
    /// `none`, `crash`, `weak-byzantine` or `strong-byzantine`.
    pub faults: String,
    #[serde(rename = "faultCount")]
    pub fault_count: u32,
    /// `none`, `local`, `h-hop` or `global`.
    pub comm: String,
    pub hops: u32,
    /// Whiteboard bits per node; 0 for none.
    pub whiteboard: u32,
    /// `unique`, `homonymous` or `anonymous`.
    #[serde(rename = "agentIds")]
    pub agent_ids: String,
    /// `anonymous` or `labelled`.
    #[serde(rename = "nodeIds")]
    pub node_ids: String,
    /// More agents than nodes allowed.
    pub crowded: bool,
}

impl Default for ModelConfig {
    fn default() -> Self {
        Self {
            dynamics: "static".into(),
            period: 3,
            direction: "undirected".into(),
            faults: "none".into(),
            fault_count: 1,
            comm: "local".into(),
            hops: 2,
            whiteboard: 0,
            agent_ids: "unique".into(),
            node_ids: "anonymous".into(),
            crowded: false,
        }
    }
}

impl ModelConfig {
    fn is_classic(&self) -> bool {
        *self == Self::default()
    }

    fn directed(&self) -> bool {
        self.direction == "directed"
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Frame {
    pub step: u64,
    pub positions: Vec<u32>,
    pub statuses: Vec<u8>,
    pub homes: Vec<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<u8>,
    /// For each agent on an edge, the node it left (`-1` otherwise);
    /// `positions` then holds the node it is heading for. Empty for
    /// algorithms whose agents move atomically.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub transit: Vec<i32>,
    /// Probes the head concluded since the previous frame (`RootedAsync`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub probes: Vec<ProbeNote>,
    /// The phase code (`ccm-wasm`'s `phase_code`) of the step this frame
    /// belongs to. Defaulted so executions exported before phases were kept
    /// still import cleanly under the same schema version.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phase: Option<u8>,
    /// Leader election: each agent's smallest ID seen, as an agent index.
    /// Empty until one changes, which means every agent still holds its own.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub minimums: Vec<i32>,
    /// Leader election: the `(visitor, host)` pairs that exchanged messages in
    /// this frame's round.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub meetings: Vec<(u32, u32)>,
    /// Leader election: each agent's decided leader, as an agent index. Empty
    /// until the agents decide, in the last round.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub leaders: Vec<i32>,
    /// `random_walk`: each agent's role, `0` honest, `1` crashed, `2`
    /// Byzantine. Empty means every agent is honest.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub roles: Vec<u8>,
    /// `random_walk` with whiteboards: per node, `0` nothing written, `1` a
    /// claim by a settled agent, `2` a claim bit nobody settled for (forged).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub boards: Vec<u8>,
    /// `random_walk` with changing edges: per drawn edge, bit 0 the edge's
    /// first arc is present, bit 1 its reverse arc. Empty means all present.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub present: Vec<u8>,
    /// MIS: each agent's colour, `1` black, `0` grey, `-1` not yet decided.
    /// Empty until the first one is decided.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub colours: Vec<i8>,
    /// MIS: the walk's tree so far, one `(parent node, child node)` pair for
    /// each node the group settled on.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tree_edges: Vec<(u32, u32)>,
    /// MIS: the settler scanning its neighbours in this frame, and the port it
    /// is scanning through.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scan: Option<(u32, u16)>,
    /// BFS tree: each agent's depth, `-1` before it has one. Empty until the
    /// first adoption, which means only the root, agent 0, has a depth.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub depths: Vec<i32>,
    /// BFS tree: the node each agent's parent stands on, `-1` for none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parents: Vec<i32>,
    /// BFS tree: the `(parent, child)` adoptions of this frame's round.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub adoptions: Vec<(u32, u32)>,
}

/// One probe the head concluded: the port, the rule that decided it, and the
/// agent found to own the neighbour (`-1` for an empty one).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProbeNote {
    pub head: u32,
    pub port: u16,
    pub rule: u8,
    pub owner: i32,
}

/// The rule codes `RootedAsync` records, in the order of
/// `ProbeRule::code`.
const PROBE_RULES: [&str; 7] = [
    "R1",
    "R3a-i",
    "R3a-ii",
    "R3b",
    "R3c-i",
    "R3c-ii(\u{3b1})",
    "R3c-ii(\u{3b2})",
];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ResultData {
    pub positions: Vec<u32>,
    pub statuses: Vec<u8>,
    pub homes: Vec<i32>,
    #[serde(rename = "terminationCode")]
    pub termination_code: u8,
    pub rounds: u64,
    pub moves: u64,
    pub probes: u64,
    #[serde(rename = "renderRecordCount")]
    pub render_record_count: u32,
    #[serde(rename = "renderTruncated")]
    pub render_truncated: bool,
    #[serde(rename = "renderBytes", default, skip_serializing)]
    pub render_bytes: Vec<u8>,
    #[serde(rename = "groupBytes", default, skip_serializing)]
    pub group_bytes: Vec<u8>,
    /// Leader election: each agent's leader, as an agent index. MIS: each
    /// agent's colour, `1` black, `0` grey, `-1` undecided. Empty for the
    /// dispersion algorithms and for a run stopped early.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub outputs: Vec<i32>,
    /// Rendezvous only: the meeting, the block length, the round limit and
    /// the memory per agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rendezvous: Option<RendezvousData>,
    /// `random_walk`: the ID each agent shows to the others, `-1` for none.
    #[serde(default, rename = "visibleIds", skip_serializing_if = "Vec::is_empty")]
    pub visible_ids: Vec<i32>,
    /// `random_walk`: the frames the engine reported, which replace a trace.
    #[serde(skip)]
    pub walk_frames: Vec<Frame>,
}

#[derive(Clone, Debug, Serialize)]
struct ExportPayload<'a> {
    schema: &'static str,
    #[serde(rename = "exportedAt")]
    exported_at: String,
    config: &'a Config,
    graph: &'a Graph,
    starts: &'a [u32],
    result: ExportResult<'a>,
    frames: &'a [Frame],
}

#[derive(Clone, Debug, Serialize)]
struct ExportResult<'a> {
    positions: &'a [u32],
    statuses: &'a [u8],
    homes: &'a [i32],
    #[serde(rename = "terminationCode")]
    termination_code: u8,
    rounds: u64,
    moves: u64,
    probes: u64,
    #[serde(rename = "renderRecordCount")]
    render_record_count: u32,
    #[serde(rename = "renderTruncated")]
    render_truncated: bool,
    #[serde(skip_serializing_if = "<[i32]>::is_empty")]
    outputs: &'a [i32],
    #[serde(rename = "visibleIds", skip_serializing_if = "<[i32]>::is_empty")]
    visible_ids: &'a [i32],
}

#[derive(Clone, Debug, Deserialize)]
struct ImportPayload {
    schema: String,
    config: Config,
    graph: Graph,
    #[serde(default)]
    starts: Vec<u32>,
    result: ResultData,
    frames: Vec<Frame>,
}

struct AppState {
    document: Document,
    canvas: HtmlCanvasElement,
    worker: Option<Worker>,
    observer: Option<ResizeObserver>,
    busy: bool,
    graph: Option<Graph>,
    starts: Vec<u32>,
    config: Option<Config>,
    result: Option<ResultData>,
    frames: Vec<Frame>,
    /// GeneralDisp roles, groups and merge events of the loaded result.
    groups: Option<general::Groups>,
    /// One line per frame from [`frame_notes`], shown under the playback bar.
    notes: Vec<String>,
    /// The last comparison's rows, and which of them is loaded for playback.
    comparison: Vec<ComparisonRow>,
    compare_selected: Option<usize>,
    frame: usize,
    timer: Option<i32>,
    /// The move being animated from frame `from` to the current frame.
    glide: Option<Glide>,
    layout: Vec<(f64, f64)>,
    /// CSS size the cached layout was computed for, so a resize event that does
    /// not actually change the box does not rebuild it.
    layout_size: (f64, f64),
    /// The seed of the schedule comparison in flight, if one is.
    compare_seed: Option<u32>,
    /// The agent or node the inspector shows.
    selected: Option<Selection>,
    /// The beat of the turn being played, in per-turn speed: `0` who acts,
    /// `1` look, `2` decide, `3` move. `None` outside that mode.
    beat: Option<u8>,
    /// Plays as soon as the run in flight arrives.
    autoplay: bool,
}

/// What the inspector shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Selection {
    Agent(usize),
    Node(usize),
}

thread_local! {
    /// The running page, for the functions the page's own script calls.
    static APP: RefCell<Option<Rc<RefCell<AppState>>>> = const { RefCell::new(None) };
    /// The design tokens as the page computes them; cleared on a theme change.
    static THEME: RefCell<Option<Rc<Theme>>> = const { RefCell::new(None) };
}

/// The design tokens (`web/kit/tokens.css`) the canvas draws with.
#[derive(Clone, Debug)]
struct Theme {
    canvas: String,
    surface: String,
    border: String,
    border_strong: String,
    text: String,
    text_2: String,
    text_3: String,
    accent: String,
    accent_weak: String,
    outline: String,
    idle: String,
    moving: String,
    held: String,
    done: String,
    crash: String,
    byzantine: String,
    edge: String,
    safe: String,
    home: String,
    multiplicity: String,
    /// MIS: the fill of a node whose agent is black, and of one that is grey.
    mis_black: String,
    mis_grey: String,
    lights: Vec<String>,
}

impl Theme {
    fn read(document: &Document) -> Self {
        let styles = document
            .document_element()
            .and_then(|root| web_sys::window()?.get_computed_style(&root).ok().flatten());
        let get = |name: &str| -> String {
            styles
                .as_ref()
                .and_then(|s| s.get_property_value(name).ok())
                .map(|v| v.trim().to_owned())
                .filter(|v| !v.is_empty())
                .unwrap_or_else(|| "gray".to_owned())
        };
        Self {
            canvas: get("--canvas"),
            surface: get("--surface-solid"),
            border: get("--border-strong"),
            border_strong: get("--e-neutral"),
            text: get("--text"),
            text_2: get("--text-2"),
            text_3: get("--text-3"),
            accent: get("--accent"),
            accent_weak: get("--accent-weak"),
            outline: get("--c-outline"),
            idle: get("--s-idle"),
            moving: get("--s-moving"),
            held: get("--s-held"),
            done: get("--s-done"),
            crash: get("--f-crash"),
            byzantine: get("--f-byzantine"),
            edge: get("--e-neutral"),
            safe: get("--e-safe"),
            home: get("--n-home"),
            multiplicity: get("--m-multiplicity"),
            mis_black: get("--n-mis-black"),
            mis_grey: get("--n-mis-grey"),
            lights: (1..=8).map(|n| get(&format!("--light-{n}"))).collect(),
        }
    }

    /// The fill of an agent in `status` (`0` settled, `1` unsettled, `2`
    /// waiting, scouting or helping).
    fn status_fill(&self, status: u8) -> &str {
        match status {
            0 => &self.done,
            2 => &self.held,
            _ => &self.idle,
        }
    }

    /// The colour of group `leader`: the lights, which also tell apart the
    /// groups of a run.
    fn group(&self, leader: u32) -> &str {
        &self.lights[leader as usize % self.lights.len()]
    }
}

/// The tokens in force now.
fn theme(document: &Document) -> Rc<Theme> {
    THEME.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some(theme) = cache.as_ref() {
            return Rc::clone(theme);
        }
        let read = Rc::new(Theme::read(document));
        *cache = Some(Rc::clone(&read));
        read
    })
}

/// Agents gliding from where they were in frame `from` to the current frame.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Glide {
    from: usize,
    /// `Date.now()` when it started; also tells one glide from the next.
    started: f64,
    duration: f64,
}

/// How far a glide has got at `now`, from 0 to 1.
fn glide_progress(glide: &Glide, now: f64) -> f64 {
    if glide.duration <= 0.0 {
        return 1.0;
    }
    ((now - glide.started) / glide.duration).clamp(0.0, 1.0)
}

/// Slow at both ends, so a move starts and settles gently.
fn ease(t: f64) -> f64 {
    if t < 0.5 {
        2.0 * t * t
    } else {
        1.0 - (-2.0 * t + 2.0).powi(2) / 2.0
    }
}

/// How strongly each node is drawn as occupied while agents glide from
/// `before` to `after`, `t` of the way, and which agent's colour rings it.
/// A node held in both frames stays fully lit; one being left fades out as
/// one being reached fades in, so the highlight travels with the markers.
fn occupancy_during_glide(
    before: &[Vec<usize>],
    after: &[Vec<usize>],
    t: f64,
) -> Vec<(f64, Option<usize>)> {
    let t = t.clamp(0.0, 1.0);
    (0..before.len().max(after.len()))
        .map(|node| {
            let was = before.get(node).and_then(|b| b.first().copied());
            let is = after.get(node).and_then(|a| a.first().copied());
            match (was, is) {
                (Some(_), Some(agent)) => (1.0, Some(agent)),
                (None, Some(agent)) => (t, Some(agent)),
                (Some(agent), None) => (1.0 - t, Some(agent)),
                (None, None) => (0.0, None),
            }
        })
        .collect()
}

/// Where each agent is drawn: on a ring around its node.
fn ring_positions(
    by_node: &[Vec<usize>],
    points: &[(f64, f64)],
    radius: f64,
    agents: usize,
) -> Vec<Option<(f64, f64)>> {
    let mut out = vec![None; agents];
    for (node, bucket) in by_node.iter().enumerate() {
        let Some(point) = points.get(node) else {
            continue;
        };
        let distance = radius + 5.0 + bucket.len().min(10) as f64;
        for (index, &agent) in bucket.iter().enumerate() {
            let angle = index as f64 * std::f64::consts::TAU / bucket.len().max(1) as f64;
            if let Some(slot) = out.get_mut(agent) {
                *slot = Some((
                    point.0 + angle.cos() * distance,
                    point.1 + angle.sin() * distance,
                ));
            }
        }
    }
    out
}

fn element<T: JsCast>(document: &Document, id: &str) -> T {
    document
        .get_element_by_id(id)
        .unwrap_or_else(|| panic!("missing UI element #{id}"))
        .dyn_into::<T>()
        .unwrap_or_else(|_| panic!("UI element #{id} has wrong type"))
}

thread_local! {
    /// The simulator page's settings, as the page's schema panel last sent
    /// them (`on_setting`). A page without that panel (the dashboard) has
    /// none, and the helpers below read its form controls instead.
    static SETTINGS: RefCell<BTreeMap<String, String>> = const { RefCell::new(BTreeMap::new()) };
}

/// The setting `key`, when the page's panel has sent it.
fn setting(key: &str) -> Option<String> {
    SETTINGS.with(|settings| settings.borrow().get(key).cloned())
}

/// Calls `window.ccmHooks[name](...args)` when the page registered it. The
/// page, not this crate, owns the panels, so what the crate learns that the
/// page should show goes out through these hooks.
fn call_hook(name: &str, args: &[JsValue]) {
    let hooks = Reflect::get(&js_sys::global(), &"ccmHooks".into()).unwrap_or(JsValue::UNDEFINED);
    if !hooks.is_object() {
        return;
    }
    let Ok(function) = Reflect::get(&hooks, &name.into()) else {
        return;
    };
    if let Some(function) = function.dyn_ref::<js_sys::Function>() {
        let array = Array::new();
        for arg in args {
            array.push(arg);
        }
        let _ = function.apply(&hooks, &array);
    }
}

/// Changes a setting from this side (a clamped number, a placement an
/// algorithm requires) and tells the page's panel to show it.
fn put_setting(key: &str, text: &str) {
    SETTINGS.with(|settings| {
        settings
            .borrow_mut()
            .insert(key.to_owned(), text.to_owned())
    });
    call_hook(
        "setting",
        &[JsValue::from_str(key), JsValue::from_str(text)],
    );
}

fn value(document: &Document, id: &str) -> String {
    setting(id).unwrap_or_else(|| element::<HtmlInputElement>(document, id).value())
}

fn select_value(document: &Document, id: &str) -> String {
    setting(id).unwrap_or_else(|| element::<HtmlSelectElement>(document, id).value())
}

fn set_text(document: &Document, id: &str, text: &str) {
    element::<Element>(document, id).set_text_content(Some(text));
}

fn set_class(document: &Document, id: &str, class_name: &str) {
    let _ = element::<Element>(document, id).set_attribute("class", class_name);
}

fn say(document: &Document, message: &str, kind: &str) {
    set_text(document, "message", message);
    set_class(document, "message", &format!("message {kind}"));
}

fn number(document: &Document, id: &str, fallback: usize, min: usize, max: usize) -> usize {
    let parsed = value(document, id).trim().parse::<u64>().ok();
    let valid = parsed.is_some_and(|v| v >= min as u64 && v <= max as u64);
    if valid {
        parsed.unwrap_or(fallback as u64) as usize
    } else {
        set_value(document, id, &fallback.to_string());
        fallback
    }
}

/// Writes a control of the dashboard's form, or a setting of the simulator's.
fn set_value(document: &Document, id: &str, text: &str) {
    if setting(id).is_some() {
        put_setting(id, text);
    } else if let Some(element) = document.get_element_by_id(id) {
        if let Ok(input) = element.clone().dyn_into::<HtmlInputElement>() {
            input.set_value(text);
        } else if let Ok(select) = element.dyn_into::<HtmlSelectElement>() {
            select.set_value(text);
        }
    }
}

fn seeded_shuffle(size: usize, seed: u32) -> Vec<u32> {
    let mut values: Vec<u32> = (0..size as u32).collect();
    let mut x = if seed == 0 { 1 } else { seed };
    let random = |x: &mut u32| -> f64 {
        *x ^= *x << 13;
        *x ^= *x >> 17;
        *x ^= *x << 5;
        f64::from(*x) / 4_294_967_296.0
    };
    for i in (1..size).rev() {
        let j = (random(&mut x) * (i + 1) as f64).floor() as usize;
        values.swap(i, j);
    }
    values
}

pub fn make_graph(family: &str, n: usize, grid_columns: usize) -> Graph {
    make_graph_with_seed(family, n, grid_columns, 42)
}

pub fn make_graph_with_seed(family: &str, n: usize, grid_columns: usize, seed: u32) -> Graph {
    make_graph_full(family, n, grid_columns, 2, seed)
}

pub fn make_graph_full(
    family: &str,
    n: usize,
    grid_columns: usize,
    tree_branching: usize,
    seed: u32,
) -> Graph {
    make_graph_params(family, n, grid_columns, tree_branching, 0, seed)
}

/// The most edges the page materializes on the browser's main thread. The
/// graph is drawn and kept in memory as a flat edge list, so a dense family on
/// a few thousand nodes (a complete bipartite graph on 10,000 nodes has 25
/// million edges) is refused before any edge is built.
pub const MAX_BROWSER_EDGES: u128 = 200_000;

/// An upper bound on the edges of `family` on `n` nodes, with no allocation.
/// `bipartite_left` is the left side of a bipartite graph (`0`: even split).
pub fn edge_bound(family: &str, n: usize, bipartite_left: usize) -> u128 {
    let nodes = n as u128;
    match family {
        "complete" => nodes * nodes.saturating_sub(1) / 2,
        "bipartite" => {
            let left = bipartite_split(n, bipartite_left) as u128;
            left * nodes.saturating_sub(left)
        }
        "hypercube" if n.is_power_of_two() => nodes * u128::from(n.trailing_zeros()) / 2,
        "hypercube" => 0,
        "random" => nodes * 3,
        "cycle" => nodes,
        "grid" => nodes * 2,
        _ => nodes.saturating_sub(1),
    }
}

/// The left side of a bipartite graph: `left`, or half the nodes when `0`.
fn bipartite_split(n: usize, left: usize) -> usize {
    if left == 0 {
        n / 2
    } else {
        left.min(n)
    }
}

/// Whether `n == 1 + b + b^2 + ... + b^h` for some `h >= 0`: the sizes of a
/// perfect `b`-ary tree, as the native `balanced-tree` family requires.
pub fn is_perfect_tree_size(n: usize, branching: usize) -> bool {
    let mut total = 1_usize;
    let mut level = 1_usize;
    while total < n {
        let Some(next) = level.checked_mul(branching) else {
            return false;
        };
        level = next;
        let Some(sum) = total.checked_add(level) else {
            return false;
        };
        total = sum;
    }
    total == n
}

/// The first few perfect-tree sizes above one node, for a message.
fn perfect_tree_sizes(branching: usize) -> String {
    let mut sizes = Vec::new();
    let (mut total, mut level) = (1_usize, 1_usize);
    for _ in 0..5 {
        level = level.saturating_mul(branching);
        total = total.saturating_add(level);
        sizes.push(total.to_string());
    }
    sizes.join(", ")
}

/// Like [`make_graph_full`], with the left side of a bipartite graph. A graph
/// over [`MAX_BROWSER_EDGES`] comes back with no edges: callers refuse such a
/// request first, with a message, and this is only the backstop.
pub fn make_graph_params(
    family: &str,
    n: usize,
    grid_columns: usize,
    tree_branching: usize,
    bipartite_left: usize,
    seed: u32,
) -> Graph {
    if edge_bound(family, n, bipartite_left) > MAX_BROWSER_EDGES {
        return Graph {
            family: family.to_owned(),
            node_count: n,
            edges: Vec::new(),
            grid_columns,
            tree_branching,
        };
    }
    if family == "random" {
        let mut edges = Vec::new();
        let mut seen = BTreeSet::new();
        {
            let mut add_unique = |a: usize, b: usize| {
                if a != b && a < n && b < n {
                    let edge = if a < b { (a, b) } else { (b, a) };
                    if seen.insert(edge) {
                        edges.extend([edge.0 as u32, edge.1 as u32]);
                    }
                }
            };
            let order = seeded_shuffle(n, seed);
            let mut tree_state = if seed == 0 { 1 } else { seed };
            let mut next_tree = || {
                tree_state ^= tree_state << 13;
                tree_state ^= tree_state >> 17;
                tree_state ^= tree_state << 5;
                tree_state
            };
            for i in 1..order.len() {
                let parent = (next_tree() as usize) % i;
                add_unique(order[i] as usize, order[parent] as usize);
            }
        }
        let possible = n.saturating_mul(n.saturating_sub(1)) / 2;
        let target_edges = (n.saturating_sub(1) + n.saturating_mul(2)).min(possible);
        let mut state = if seed == 0 { 1 } else { seed };
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state
        };
        let mut attempts = 0usize;
        while seen.len() < target_edges && attempts < target_edges.saturating_mul(20).max(20) {
            attempts += 1;
            let a = (next() as usize) % n.max(1);
            let b = (next() as usize) % n.max(1);
            if a != b && a < n && b < n {
                let edge = if a < b { (a, b) } else { (b, a) };
                if seen.insert(edge) {
                    edges.extend([edge.0 as u32, edge.1 as u32]);
                }
            }
        }
        return Graph {
            family: family.to_owned(),
            node_count: n,
            edges,
            grid_columns,
            tree_branching,
        };
    }
    let mut edges = Vec::new();
    let mut add = |a: usize, b: usize| {
        if a != b && a < n && b < n {
            edges.extend([a as u32, b as u32]);
        }
    };
    if family == "path" || family == "cycle" {
        for i in 0..n.saturating_sub(1) {
            add(i, i + 1);
        }
    }
    if family == "cycle" && n > 2 {
        add(n - 1, 0);
    }
    if family == "star" {
        for i in 1..n {
            add(0, i);
        }
    }
    if family == "complete" {
        for i in 0..n {
            for j in i + 1..n {
                add(i, j);
            }
        }
    }
    if family == "random_tree" {
        for (a, b) in random_tree_edges(n, seed) {
            add(a, b);
        }
    }
    if family == "tree" {
        let branching = tree_branching.max(1);
        for i in 1..n {
            add((i - 1) / branching, i);
        }
    }
    // The native `balanced-tree`: every internal node has `branching`
    // children and every leaf the same depth, so only a perfect size builds.
    if family == "balanced_tree" {
        let branching = tree_branching.max(2);
        if is_perfect_tree_size(n, branching) {
            for i in 1..n {
                add((i - 1) / branching, i);
            }
        }
    }
    // As the native generators: the hypercube joins nodes whose numbers differ
    // in one bit (the node count must be a power of two, checked by the run);
    // the complete bipartite graph has its first `left` nodes on one side (half
    // of them unless a partition is given).
    if family == "hypercube" && n.is_power_of_two() {
        for i in 0..n {
            for bit in 0..n.trailing_zeros() {
                let j = i ^ (1 << bit);
                if i < j {
                    add(i, j);
                }
            }
        }
    }
    if family == "bipartite" {
        let left = bipartite_split(n, bipartite_left);
        for i in 0..left {
            for j in left..n {
                add(i, j);
            }
        }
    }
    let columns = grid_columns.max(1).min(n.max(1));
    if family == "grid" {
        for i in 0..n {
            if i % columns != columns - 1 {
                add(i, i + 1);
            }
            if i + columns < n {
                add(i, i + columns);
            }
        }
    }
    Graph {
        family: family.to_owned(),
        node_count: n,
        edges,
        grid_columns,
        tree_branching,
    }
}

/// A uniformly random labelled tree on `n` nodes, decoded from a seeded
/// Prüfer sequence: the page's counterpart of the native `random-tree`
/// family. Its shapes range from paths to stars.
fn random_tree_edges(n: usize, seed: u32) -> Vec<(usize, usize)> {
    if n < 2 {
        return Vec::new();
    }
    let mut state = if seed == 0 { 0x9e37_79b9 } else { seed };
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state as usize
    };
    let sequence: Vec<usize> = (0..n - 2).map(|_| next() % n).collect();
    let mut degree = vec![1_usize; n];
    for &node in &sequence {
        degree[node] += 1;
    }
    let mut leaves: BTreeSet<usize> = (0..n).filter(|&node| degree[node] == 1).collect();
    let mut edges = Vec::with_capacity(n - 1);
    for &node in &sequence {
        let Some(leaf) = leaves.pop_first() else {
            break;
        };
        edges.push((leaf.min(node), leaf.max(node)));
        degree[node] -= 1;
        if degree[node] == 1 {
            leaves.insert(node);
        }
    }
    if let (Some(a), Some(b)) = (leaves.pop_first(), leaves.pop_first()) {
        edges.push((a, b));
    }
    edges
}

/// The page's own script (`web/page.js`) applies the stored theme before
/// first paint, so there is nothing to restore here.
fn restore_theme(_document: &Document) {}

/// Calls `after` whenever the page's script has changed the theme
/// (`ccm-theme` on the window), so a canvas can repaint against the new
/// tokens.
fn hook_theme_toggle<F: FnMut() + 'static>(_document: &Document, mut after: F) {
    let closure = Closure::<dyn FnMut()>::new(move || {
        THEME.with(|cache| *cache.borrow_mut() = None);
        after();
    });
    if let Some(window) = web_sys::window() {
        let _ =
            window.add_event_listener_with_callback("ccm-theme", closure.as_ref().unchecked_ref());
    }
    closure.forget();
}

fn algorithm_label(value: &str) -> &'static str {
    match value {
        "help" => "Help by Scouts",
        "p1tree" => "P1Tree",
        "rooted" => "RootedDisp",
        "general" => "GeneralDisp",
        "rooted_async" => "RootedAsync (synchronous)",
        "rooted_async_random" => "RootedAsync (asynchronous)",
        "leader_election" => "Leader election",
        "rendezvous" => "Rendezvous",
        "mis" => "MIS by agents",
        "mis_general" => "MIS by agents (general start)",
        "random_walk" => "Random walk dispersion",
        "fault_tolerant" => "Crash-tolerant DFS dispersion",
        "dynamic" => "Dynamic-graph dispersion",
        "bfs_tree" => "BFS tree",
        "leader_election_bfs" => "Leader election + BFS tree",
        _ => "Drop and Freeze",
    }
}

/// The algorithm to run, as the worker names it: RootedAsync's schedule is
/// chosen in its own menu but travels as part of the name.
pub(crate) fn effective_algorithm(document: &Document) -> String {
    let algorithm = select_value(document, "algorithm");
    if algorithm == "rooted_async" && select_value(document, "schedule") == "async" {
        "rooted_async_random".to_owned()
    } else {
        algorithm
    }
}

/// Shows the Schedule menu, and on the simulator page the comparison, only
/// for the algorithm they apply to.
pub(crate) fn sync_schedule_menu(document: &Document) {
    let algorithm = select_value(document, "algorithm");
    let hidden = algorithm != "rooted_async";
    for id in ["scheduleWrap", "compareWrap"] {
        if let Some(wrap) = document.get_element_by_id(id) {
            let _ = wrap.class_list().toggle_with_force("hidden", hidden);
        }
    }
    sync_placement(
        document,
        needs_rooted_start(&algorithm),
        algorithm == "leader_election",
        bfs_view::is_bfs(&algorithm),
    );
    sync_rendezvous(document, algorithm == "rendezvous");
}

/// Rendezvous runs exactly two agents from two seeded distinct nodes, with
/// labels from the Labels box: it shows that box and its note and sets the
/// placement menu aside; `sync_agent_count` fixes the agent count at 2. The
/// dashboard has none of these controls.
fn sync_rendezvous(document: &Document, rendezvous: bool) {
    for id in ["labelsWrap", "rendezvousNote"] {
        if let Some(wrap) = document.get_element_by_id(id) {
            let _ = wrap.class_list().toggle_with_force("hidden", !rendezvous);
        }
    }
    if document.get_element_by_id("labels").is_none() {
        return;
    }
    if let Some(placement) = document
        .get_element_by_id("placement")
        .and_then(|e| e.dyn_into::<HtmlSelectElement>().ok())
    {
        placement.set_disabled(rendezvous);
    }
}

/// Help by Scouts, P1Tree, RootedDisp and `RootedAsync` are defined for a
/// rooted start only; any other placement makes the engine refuse or break the run.
fn needs_rooted_start(algorithm: &str) -> bool {
    matches!(
        algorithm,
        "help" | "p1tree" | "rooted" | "rooted_async" | "fault_tolerant" | "mis"
    )
}

/// Shows the Groups count only for the grouped placement, and the click hint
/// only for placement by clicking.
fn sync_groups_input(document: &Document) {
    let placement = select_value(document, "placement");
    if let Some(wrap) = document.get_element_by_id("groupsWrap") {
        let _ = wrap
            .class_list()
            .toggle_with_force("hidden", placement != "groups");
    }
    if let Some(wrap) = document.get_element_by_id("startNodesWrap") {
        let _ = wrap
            .class_list()
            .toggle_with_force("hidden", placement != "uniform");
    }
    if let Some(hint) = document.get_element_by_id("clickHint") {
        let _ = hint
            .class_list()
            .toggle_with_force("hidden", placement != "click");
    }
}

/// Locks the simulator's placement to node 0 while a rooted-only algorithm
/// is chosen, and to one agent per node or node 0 for leader election, and
/// says why. The dashboard has no placement menu.
fn sync_placement(document: &Document, rooted_only: bool, election: bool, tree: bool) {
    let Some(placement) = document
        .get_element_by_id("placement")
        .and_then(|e| e.dyn_into::<HtmlSelectElement>().ok())
    else {
        return;
    };
    if rooted_only {
        placement.set_value("rooted");
    } else if (election && !matches!(placement.value().as_str(), "rooted" | "dispersed"))
        || (tree && placement.value() != "dispersed")
    {
        placement.set_value("dispersed");
    }
    if let Ok(Some(option)) = placement.query_selector("option[value=rooted]") {
        let _ = if tree {
            option.set_attribute("disabled", "")
        } else {
            option.remove_attribute("disabled")
        };
    }
    for value in ["groups", "uniform", "click", "dispersed"] {
        let disabled = rooted_only || ((election || tree) && value != "dispersed");
        if let Ok(Some(option)) = placement.query_selector(&format!("option[value={value}]")) {
            let _ = if disabled {
                option.set_attribute("disabled", "")
            } else {
                option.remove_attribute("disabled")
            };
        }
    }
    sync_groups_input(document);
    if let Some(note) = document.get_element_by_id("placementNote") {
        let _ = note.class_list().toggle_with_force("hidden", !rooted_only);
    }
    if let Some(note) = document.get_element_by_id("electionNote") {
        let _ = note.class_list().toggle_with_force("hidden", !election);
    }
    if let Some(note) = document.get_element_by_id("bfsNote") {
        let _ = note.class_list().toggle_with_force("hidden", !tree);
    }
    sync_agent_count(document);
}

/// Leader election and MIS place one agent on every node and rendezvous runs
/// two, so while any is chosen the Agents box shows that count and cannot be
/// edited.
fn sync_agent_count(document: &Document) {
    let (Some(agents), Some(nodes)) = (
        document
            .get_element_by_id("agents")
            .and_then(|e| e.dyn_into::<HtmlInputElement>().ok()),
        document
            .get_element_by_id("nodes")
            .and_then(|e| e.dyn_into::<HtmlInputElement>().ok()),
    ) else {
        return;
    };
    let algorithm = select_value(document, "algorithm");
    match algorithm.as_str() {
        "leader_election" | "mis" | "mis_general" | "bfs_tree" | "leader_election_bfs" => {
            agents.set_value(&nodes.value());
        }
        "rendezvous" => agents.set_value("2"),
        _ => {}
    }
    agents.set_disabled(matches!(
        algorithm.as_str(),
        "leader_election"
            | "mis"
            | "mis_general"
            | "rendezvous"
            | "bfs_tree"
            | "leader_election_bfs"
    ));
}

/// What the round counter holds: rounds, or, under an asynchronous schedule,
/// epochs, the shortest intervals in which every agent completes a cycle.
fn time_unit(algorithm: &str) -> &'static str {
    if algorithm == "rooted_async_random" {
        "epochs"
    } else {
        "rounds"
    }
}

fn read_config(document: &Document) -> Config {
    let algorithm = effective_algorithm(document);
    let algorithm_name = algorithm.clone();
    let rendezvous = algorithm == "rendezvous";
    // Both MIS algorithms put one agent on every node.
    let mis = matches!(algorithm.as_str(), "mis" | mis_general_view::KEY);
    let node_count = number(document, "nodes", 26, 1, 10_000);
    // Bounded like the node count, not by it: more agents than nodes is kept
    // so the run is refused with a message rather than quietly reset to 5.
    // Rendezvous always runs two agents.
    let agent_count = if rendezvous {
        2.min(node_count)
    } else if mis {
        // MIS puts one agent on every node.
        node_count
    } else {
        number(document, "agents", 5.min(node_count), 1, 10_000)
    };
    set_value(document, "agents", &agent_count.to_string());
    // An invalid Labels box is reported by `prepare`, which reparses it.
    let labels = if rendezvous {
        rendezvous_view::parse_labels(&value(document, "labels")).unwrap_or_else(|_| vec![1, 2])
    } else {
        Vec::new()
    };
    Config {
        algorithm,
        family: select_value(document, "family"),
        placement: select_value(document, "placement"),
        node_count,
        agent_count,
        seed: number(document, "seed", 42, 0, u32::MAX as usize) as u32,
        round_limit: number(document, "roundLimit", 500, 1, 1_000_000) as u64,
        grid_columns: number(document, "gridColumns", 5, 1, 10_000),
        tree_branching: number(document, "treeBranching", 2, 2, 16),
        bipartite_left: number(document, "bipartiteLeft", 0, 0, 10_000),
        trace_mode: select_value(document, "traceMode"),
        max_trace_records: number(document, "traceLimit", 600, 0, 1_000_000),
        sample_every: number(document, "sampleEvery", 4, 1, 1_000_000),
        groups: number(document, "groups", 3, 1, agent_count),
        labels,
        model: read_model(document, &algorithm_name),
    }
}

/// The algorithms written against the assumption axes, which run through the
/// survey-model engine (`WalkSimulation`): the random walk and the two
/// literature algorithms.
fn uses_model(algorithm: &str) -> bool {
    matches!(algorithm, "random_walk" | "fault_tolerant" | "dynamic")
}

/// The assumption axes the panel holds. Only the survey-model algorithms honour
/// them: for any other algorithm the classic model is read, whatever the panel
/// holds.
fn read_model(document: &Document, algorithm: &str) -> ModelConfig {
    if !uses_model(algorithm) {
        return ModelConfig::default();
    }
    let word = |key: &str, fallback: &str| {
        setting(key)
            .filter(|text| !text.is_empty())
            .unwrap_or_else(|| fallback.to_owned())
    };
    let count = |key: &str, fallback: u32, max: u32| {
        setting(key)
            .and_then(|text| text.trim().parse::<u32>().ok())
            .map_or(fallback, |value| value.min(max))
    };
    let _ = document;
    ModelConfig {
        dynamics: word("dynamics", "static"),
        period: count("period", 3, 1000).max(2),
        direction: word("direction", "undirected"),
        faults: word("faults", "none"),
        fault_count: count("faultCount", 1, 10_000),
        comm: word("comm", "local"),
        hops: count("hops", 2, 1000).max(1),
        whiteboard: if word("whiteboard", "none") == "none" {
            0
        } else {
            count("whiteboardBits", 1, 64).max(1)
        },
        agent_ids: word("agentIds", "unique"),
        node_ids: word("nodeIds", "anonymous"),
        crowded: checked_setting("crowded"),
    }
}

/// A boolean setting of the panel; false when the panel has not sent it.
fn checked_setting(key: &str) -> bool {
    setting(key).is_some_and(|text| text == "true")
}

fn initial_frame(starts: &[u32]) -> Frame {
    Frame {
        step: 0,
        positions: starts.to_vec(),
        statuses: vec![1; starts.len()],
        homes: vec![-1; starts.len()],
        ..Frame::default()
    }
}

fn final_frame(result: &ResultData, mis: bool) -> Frame {
    Frame {
        step: result.rounds,
        positions: result.positions.clone(),
        statuses: result.statuses.clone(),
        homes: result.homes.clone(),
        ..if mis {
            Frame {
                colours: result.outputs.iter().map(|&c| c as i8).collect(),
                ..Frame::default()
            }
        } else {
            final_outputs(result)
        }
    }
}

/// What the outputs add to the final frame. Leader election ends with every
/// agent's minimum its leader. The BFS tree gives three entries per agent;
/// its depths are taken here and its parents, which need the graph, in
/// `accept_result`.
fn final_outputs(result: &ResultData) -> Frame {
    if bfs_view::has_tree_outputs(&result.outputs, result.positions.len()) {
        Frame {
            depths: result
                .outputs
                .chunks_exact(3)
                .map(|entry| entry[0])
                .collect(),
            ..Frame::default()
        }
    } else {
        Frame {
            minimums: result.outputs.clone(),
            leaders: result.outputs.clone(),
            ..Frame::default()
        }
    }
}

// Phase codes as `ccm-wasm`'s `phase_code` writes them into the trace stream.
// They must match it byte for byte; this crate does not depend on the engine.
const PHASE_MACRO_ROUND: u8 = 0;
const PHASE_PROBE_OUT: u8 = 1;
const PHASE_PROBE_BACK: u8 = 2;
const PHASE_MOVEMENT: u8 = 3;
const PHASE_SCOUT: u8 = 4;
const PHASE_VACATE: u8 = 5;
const PHASE_CHASE: u8 = 6;
const PHASE_FOLLOW: u8 = 7;
const PHASE_RETRACE: u8 = 8;
/// `Phase::Other`, which the engines use only for the start of a run.
const PHASE_START: u8 = 9;
const PHASE_HELPERS_HOME: u8 = 10;
/// Leader election: visiting agents step out to a neighbour, then come home.
const PHASE_VISIT_OUT: u8 = 11;
const PHASE_VISIT_BACK: u8 = 12;
/// MIS: the settler that is colouring itself steps out to a neighbour, then
/// comes home.
const PHASE_SCAN_OUT: u8 = 13;
const PHASE_SCAN_BACK: u8 = 14;
/// MIS general start: the labels carried up, and down, the trees.
const PHASE_CAST_UP: u8 = 15;
const PHASE_CAST_DOWN: u8 = 16;

/// Name of a phase code as `ccm-wasm` encodes it.
fn phase_name(code: u8) -> &'static str {
    match code {
        PHASE_MACRO_ROUND => "macro-round",
        PHASE_PROBE_OUT => "probe out",
        PHASE_PROBE_BACK => "probe back",
        PHASE_MOVEMENT => "movement",
        PHASE_SCOUT => "scout",
        PHASE_VACATE => "vacate",
        PHASE_CHASE => "chase",
        PHASE_FOLLOW => "follow",
        PHASE_RETRACE => "retrace",
        PHASE_START => "start",
        PHASE_HELPERS_HOME => "helpers home",
        PHASE_VISIT_OUT => "visit out",
        PHASE_VISIT_BACK => "visit back",
        PHASE_SCAN_OUT => "scan out",
        PHASE_SCAN_BACK => "scan back",
        PHASE_CAST_UP => "cast up",
        PHASE_CAST_DOWN => "cast down",
        _ => "unknown phase",
    }
}

/// `1 helper at node 4`, `3 helpers away from home`, or `no helpers`: the
/// agents a frame shows as settled but away (status 2).
fn helper_summary(frame: &Frame) -> String {
    let away: Vec<u32> = frame
        .statuses
        .iter()
        .zip(&frame.positions)
        .filter(|(status, _)| **status == 2)
        .map(|(_, node)| *node)
        .collect();
    let plural = if away.len() == 1 { "" } else { "s" };
    match away.first() {
        None => "no helpers".to_owned(),
        Some(node) if away.iter().all(|other| other == node) => {
            format!("{} helper{plural} at node {node}", away.len())
        }
        Some(_) => format!("{} helper{plural} away from home", away.len()),
    }
}

/// One note per playback frame naming the step and phase it shows. For
/// RootedDisp (`algorithm == "rooted"`) it also numbers the `Probe()` calls
/// and their passes, counts the helpers, and says which DFS move a movement
/// step was — all read from the frames, never recomputed. A bounded trace
/// that sampled steps away numbers only the probes it kept.
pub fn frame_notes(frames: &[Frame], algorithm: &str) -> Vec<String> {
    let rooted = algorithm == "rooted";
    let mut notes = vec![String::new(); frames.len()];
    let (mut probe, mut pass) = (0_u64, 0_u64);
    let mut previous_phase: Option<u8> = None;
    let mut previous_end: Option<usize> = None;
    let mut start = 0;
    while start < frames.len() {
        let step = frames[start].step;
        let mut end = start;
        while end + 1 < frames.len() && frames[end + 1].step == step {
            end += 1;
        }
        let phase = frames[start..=end].iter().find_map(|frame| frame.phase);
        let last = &frames[end];
        let note = match phase {
            None if step == 0 => "Start".to_owned(),
            None => format!("Step {step}"),
            Some(PHASE_START) => "Start".to_owned(),
            Some(code) if !rooted => format!("Step {step} · {}", phase_name(code)),
            Some(PHASE_PROBE_OUT) => {
                if previous_phase == Some(PHASE_PROBE_BACK) {
                    pass += 1;
                } else {
                    probe += 1;
                    pass = 1;
                }
                format!(
                    "Step {step} · Probe {probe}, pass {pass} · probe out · {}",
                    helper_summary(last)
                )
            }
            Some(PHASE_PROBE_BACK) => format!(
                "Step {step} · Probe {probe}, pass {pass} · probe back · {}",
                helper_summary(last)
            ),
            Some(PHASE_HELPERS_HOME) => format!("Step {step} · Probe {probe} · helpers home"),
            Some(PHASE_MOVEMENT) => {
                let before = previous_end.map(|index| &frames[index].statuses);
                let settled = last.statuses.iter().enumerate().find(|&(agent, status)| {
                    *status == 0 && before.and_then(|b| b.get(agent)) == Some(&1)
                });
                match settled {
                    Some((agent, _)) => format!(
                        "Step {step} · forward move · agent {agent} settles at node {}",
                        last.positions[agent]
                    ),
                    None => {
                        let to = last
                            .statuses
                            .iter()
                            .position(|status| *status == 1)
                            .map_or_else(String::new, |agent| {
                                format!(" to node {}", last.positions[agent])
                            });
                        format!("Step {step} · backward move{to}")
                    }
                }
            }
            Some(code) => format!("Step {step} · {}", phase_name(code)),
        };
        for slot in &mut notes[start..=end] {
            slot.clone_from(&note);
        }
        if phase.is_some() {
            previous_phase = phase;
        }
        previous_end = Some(end);
        start = end + 1;
    }
    notes
}

/// Where leader election's rounds fall: `n − 1` simulated rounds of `b`
/// blocks of `2Δ` rounds, starting after `offset` rounds of `RootedDisp`
/// (0 from a dispersed start). See `docs/leader-election.md`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ElectionSchedule {
    pub agents: usize,
    pub max_degree: usize,
    pub offset: u64,
}

impl ElectionSchedule {
    #[must_use]
    pub const fn new(agents: usize, max_degree: usize, offset: u64) -> Self {
        Self {
            agents,
            max_degree,
            offset,
        }
    }

    /// `b = ⌊log₂ n⌋ + 1`, the bits of every ID.
    #[must_use]
    pub const fn bits(&self) -> u32 {
        usize::BITS - self.agents.leading_zeros()
    }

    const fn block(&self) -> u64 {
        2 * self.max_degree as u64
    }

    /// The election's rounds, `(n − 1) · b · 2Δ`.
    #[must_use]
    pub const fn length(&self) -> u64 {
        self.agents.saturating_sub(1) as u64 * self.bits() as u64 * self.block()
    }

    /// Where round `step` falls: its simulated round (from 1), block (from 0),
    /// port, and whether it is an out round. `None` before the election.
    #[must_use]
    pub fn position(&self, step: u64) -> Option<(u64, u32, u64, bool)> {
        let block = self.block();
        if step <= self.offset || block == 0 {
            return None;
        }
        let round = step - self.offset - 1;
        let per_simulated = u64::from(self.bits()) * block;
        let within = round % per_simulated;
        Some((
            round / per_simulated + 1,
            (within / block) as u32,
            (within % block) / 2,
            within % 2 == 0,
        ))
    }

    /// Whether agent `agent` (ID `agent + 1`) has a 1 in bit `block`, counted
    /// from the most significant: whether it visits in that block.
    #[must_use]
    pub const fn visits(&self, agent: usize, block: u32) -> bool {
        ((agent + 1) >> (self.bits() - 1 - block)) & 1 == 1
    }
}

pub(crate) fn graph_max_degree(graph: &Graph) -> usize {
    let mut degree = vec![0_usize; graph.node_count];
    for &node in &graph.edges {
        if let Some(count) = degree.get_mut(node as usize) {
            *count += 1;
        }
    }
    degree.into_iter().max().unwrap_or(0)
}

/// `ID 1, ID 2, …` for agents 0, 1, …; past `limit` names only how many.
fn id_list(agents: &[usize], limit: usize) -> String {
    if agents.len() > limit {
        return format!("{} agents", agents.len());
    }
    agents
        .iter()
        .map(|agent| format!("ID {}", agent + 1))
        .collect::<Vec<_>>()
        .join(", ")
}

/// One note per playback frame for leader election: where the round falls in
/// the schedule, who visits in its block, which visits met the agent at home,
/// and at the end the leader. Agents are named by their IDs, `index + 1`.
pub fn election_notes(frames: &[Frame], schedule: ElectionSchedule) -> Vec<String> {
    frames
        .iter()
        .map(|frame| election_note(frame, schedule))
        .collect()
}

fn election_note(frame: &Frame, schedule: ElectionSchedule) -> String {
    let mut parts = Vec::new();
    match schedule.position(frame.step) {
        None if frame.step == 0 && schedule.offset == 0 => {
            parts.push("Start · one agent per node, each knowing only its own ID".to_owned());
        }
        None if frame.step == 0 => {
            parts.push("Start · every agent on node 0; RootedDisp disperses them first".to_owned());
        }
        None => parts.push(format!(
            "Step {} · RootedDisp disperses the agents · {}",
            frame.step,
            frame.phase.map_or("step", phase_name)
        )),
        Some((simulated, block, port, out)) => {
            let bits = schedule.bits();
            parts.push(format!(
                "Round {} · simulated round {simulated} of {} · block {} of {bits} (bit {}) · port {port} {}",
                frame.step,
                schedule.agents.saturating_sub(1),
                block + 1,
                block + 1,
                if out { "out" } else { "back" }
            ));
            let visiting: Vec<usize> = (0..schedule.agents)
                .filter(|&agent| schedule.visits(agent, block))
                .collect();
            parts.push(format!("visiting this block: {}", id_list(&visiting, 8)));
        }
    }
    if !frame.meetings.is_empty() {
        let met: Vec<String> = frame
            .meetings
            .iter()
            .take(6)
            .map(|&(visitor, host)| format!("ID {} meets ID {}", visitor + 1, host + 1))
            .collect();
        let more = frame.meetings.len().saturating_sub(met.len());
        parts.push(if more > 0 {
            format!("{} and {more} more", met.join(", "))
        } else {
            met.join(", ")
        });
    }
    if let Some(&leader) = frame.leaders.first().filter(|&&leader| leader >= 0) {
        parts.push(format!(
            "leader: ID {} (agent {leader}), known to every agent",
            leader + 1
        ));
    }
    parts.join(" \u{b7} ")
}

/// The most rounds MIS by agents can take on `graph` with the group at `root`:
/// `8m - 2n + 2 - 2*deg(root)` (docs/mis.md; `ccm_algorithms::mis::round_bound`
/// is the same number for the engine's graph).
pub(crate) fn mis_round_bound(graph: &Graph, root: u32) -> u64 {
    let n = graph.node_count as u64;
    let m = (graph.edges.len() / 2) as u64;
    let root_degree = node_degree(graph, root);
    (8 * m + 2).saturating_sub(2 * n + 2 * root_degree)
}

/// How many edge ends sit on `node`.
fn node_degree(graph: &Graph, node: u32) -> u64 {
    graph.edges.iter().filter(|&&end| end == node).count() as u64
}

/// One note per playback frame for MIS by agents. All the frames of a round
/// share a note: who settled, who is scanning which port of how many, who
/// decided a colour, or where the group walked. Agents are named by their IDs,
/// `index + 1`.
pub fn mis_notes(frames: &[Frame], graph: &Graph) -> Vec<String> {
    let mut notes = vec![String::new(); frames.len()];
    let mut start = 0;
    while start < frames.len() {
        let step = frames[start].step;
        let mut end = start;
        while end + 1 < frames.len() && frames[end + 1].step == step {
            end += 1;
        }
        let group = &frames[start..=end];
        let before = start.checked_sub(1).map(|index| &frames[index]);
        let last = &frames[end];
        let phase = group.iter().find_map(|frame| frame.phase);
        let mut parts = vec![match phase {
            None | Some(PHASE_START) if step == 0 => "Start".to_owned(),
            Some(code) => format!("Round {step} \u{b7} {}", phase_name(code)),
            None => format!("Round {step}"),
        }];
        let was_home = |agent: usize| {
            before
                .and_then(|frame| frame.homes.get(agent))
                .copied()
                .unwrap_or(-1)
        };
        let mut settled = false;
        for (agent, &home) in last.homes.iter().enumerate() {
            if home >= 0 && was_home(agent) < 0 {
                settled = true;
                parts.push(format!("ID {} settles at node {home}", agent + 1));
            }
        }
        let scan = group.iter().find_map(|frame| frame.scan);
        if let Some((agent, port)) = scan {
            let home = last.homes.get(agent as usize).copied().unwrap_or(-1);
            let degree = u32::try_from(home).map_or(0, |home| node_degree(graph, home));
            let direction = if phase == Some(PHASE_SCAN_BACK) {
                "back"
            } else {
                "out"
            };
            parts.push(format!(
                "ID {} scans port {port} (port {} of {degree}), {direction}",
                agent + 1,
                u64::from(port) + 1
            ));
        } else if !settled && phase == Some(PHASE_MOVEMENT) {
            let walking: Vec<usize> = last
                .statuses
                .iter()
                .enumerate()
                .filter(|&(_, &status)| status == 1)
                .map(|(agent, _)| agent)
                .collect();
            if let Some(&first) = walking.first() {
                parts.push(format!(
                    "the group of {} walks to node {}",
                    walking.len(),
                    last.positions[first]
                ));
            }
        }
        for (agent, &code) in last.colours.iter().enumerate() {
            let known = before
                .and_then(|frame| frame.colours.get(agent))
                .copied()
                .unwrap_or(-1);
            if code >= 0 && known < 0 {
                parts.push(format!(
                    "ID {} turns {}",
                    agent + 1,
                    if code == 1 { "black" } else { "grey" }
                ));
            }
        }
        let note = parts.join(" \u{b7} ");
        for slot in &mut notes[start..=end] {
            slot.clone_from(&note);
        }
        start = end + 1;
    }
    notes
}

/// The sentence after an MIS run: how many agents are black and grey, or why
/// there are no colours to show.
fn mis_summary(outputs: &[i32]) -> String {
    if outputs.is_empty() {
        return "The run stopped before every agent had a colour; raise the round limit."
            .to_owned();
    }
    let black = outputs.iter().filter(|&&colour| colour == 1).count();
    format!(
        "{black} black and {} grey: the black agents stand on a maximal independent set (Theorem 2).",
        outputs.len() - black
    )
}

/// The agent every agent output as its leader, if they all output the same one.
fn elected_leader(outputs: &[i32]) -> Option<usize> {
    let (&leader, rest) = outputs.split_first()?;
    if rest.iter().any(|&other| other != leader) {
        return None;
    }
    usize::try_from(leader).ok()
}

/// The sentence after a leader-election run: who was elected and where, or
/// why there is no leader to show.
fn election_summary(outputs: &[i32], homes: &[i32]) -> String {
    if outputs.is_empty() {
        return "The run stopped before the agents decided, so no leader was elected; \
                raise the round limit."
            .to_owned();
    }
    let Some(leader) = elected_leader(outputs) else {
        return "The agents output different leaders.".to_owned();
    };
    let at = homes
        .get(leader)
        .filter(|&&home| home >= 0)
        .map(|home| format!(" at node {home}"))
        .unwrap_or_default();
    let agreed = if outputs.len() == 1 {
        "it is the only agent".to_owned()
    } else {
        format!("all {} agents output ID {}", outputs.len(), leader + 1)
    };
    format!(
        "Leader: ID {} (agent {leader}){at}; {agreed}. The last frame rings its node.",
        leader + 1
    )
}

fn same_frame(a: &Frame, b: &Frame) -> bool {
    a.step == b.step && a.positions == b.positions && a.statuses == b.statuses && a.homes == b.homes
}

struct Reader<'a> {
    bytes: &'a [u8],
    offset: usize,
}
impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, offset: 0 }
    }
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.offset.checked_add(n)?;
        let out = self.bytes.get(self.offset..end)?;
        self.offset = end;
        Some(out)
    }
    fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|x| x[0])
    }
    fn u16(&mut self) -> Option<u16> {
        self.take(2).map(|x| u16::from_le_bytes([x[0], x[1]]))
    }
    fn u32(&mut self) -> Option<u32> {
        self.take(4)
            .map(|x| u32::from_le_bytes([x[0], x[1], x[2], x[3]]))
    }
    fn u64(&mut self) -> Option<u64> {
        let bytes = self.take(8)?;
        Some(u64::from_le_bytes(bytes.try_into().ok()?))
    }
    fn optional(&mut self, width: usize) -> Option<i32> {
        if self.u8()? == 0 {
            Some(-1)
        } else if width == 2 {
            Some(self.u16()? as i32)
        } else {
            Some(self.u32()? as i32)
        }
    }
}

/// Sets `values[agent]`; out-of-range agents are ignored, as elsewhere in the
/// decoder.
fn set_agent_value(values: &mut [i32], agent: u32, value: u32) {
    if let Some(slot) = values.get_mut(agent as usize) {
        *slot = value as i32;
    }
}

#[cfg(test)]
fn trace_frames(bytes: &[u8], starts: &[u32], result: &ResultData) -> Vec<Frame> {
    read_trace(bytes, starts, result, "").0
}

/// Decodes the render trace into frames, and says whether every record was
/// understood. A record this page does not know (from an engine newer than
/// the page) ends decoding there; the caller must not pass that off as a
/// complete playback.
///
/// `algorithm` is the run's key. The two MIS algorithms' output events carry
/// colours and their tree-edge events are drawn, from an arbitrary start only
/// those of `r*`'s DFS; every other algorithm's frames are decoded as before.
fn read_trace(
    bytes: &[u8],
    starts: &[u32],
    result: &ResultData,
    algorithm: &str,
) -> (Vec<Frame>, bool) {
    let general = algorithm == mis_general_view::KEY;
    let mis = general || algorithm == "mis";
    let initial = initial_frame(starts);
    if bytes.len() < 8 {
        return (vec![initial, final_frame(result, mis)], true);
    }
    let mut understood = true;
    let mut reader = Reader::new(bytes);
    let (version, kind, _flags, _reserved, count) = match (
        reader.u8(),
        reader.u8(),
        reader.u8(),
        reader.u8(),
        reader.u32(),
    ) {
        (Some(a), Some(b), Some(c), Some(d), Some(e)) => (a, b, c, d, e),
        _ => return (vec![initial], false),
    };
    if version != 1 {
        return (vec![initial], false);
    }
    let mut frames = Vec::new();
    let mut current = initial.clone();
    // Probes concluded since the last checkpoint, shown with the next one.
    let mut pending_probes: Vec<ProbeNote> = Vec::new();
    // Leader election's message exchanges, likewise.
    let mut pending_meetings: Vec<(u32, u32)> = Vec::new();
    // The BFS tree's adoptions, likewise.
    let mut pending_adoptions: Vec<(u32, u32)> = Vec::new();
    for _ in 0..count {
        let record_type = match reader.u8() {
            Some(v) => v,
            None => break,
        };
        let step = match reader.u64() {
            Some(v) => v,
            None => break,
        };
        if kind == 1 && record_type == 1 {
            let label = match reader.u8() {
                Some(v) => v,
                None => break,
            };
            let count = match reader.u32() {
                Some(v) => v as usize,
                None => break,
            };
            let mut positions = Vec::with_capacity(count);
            let mut statuses = Vec::with_capacity(count);
            for _ in 0..count {
                positions.push(match reader.u32() {
                    Some(v) => v,
                    None => return (vec![initial], false),
                });
                statuses.push(match reader.u8() {
                    Some(v) => v,
                    None => return (vec![initial], false),
                });
            }
            frames.push(Frame {
                step,
                positions,
                statuses,
                homes: vec![-1; count],
                label: Some(label),
                ..Frame::default()
            });
            continue;
        }
        if kind != 2 {
            break;
        }
        match record_type {
            2 => {
                let event = match reader.u8() {
                    Some(v) => v,
                    None => break,
                };
                if event == 7 {
                    let (Some(head), Some(port), Some(rule), Some(owner)) =
                        (reader.u32(), reader.u16(), reader.u8(), reader.optional(4))
                    else {
                        break;
                    };
                    pending_probes.push(ProbeNote {
                        head,
                        port,
                        rule,
                        owner,
                    });
                    continue;
                }
                // Leader election's events change what agents know, not where
                // they stand: they ride on the round's checkpoint frame.
                if event == 8 {
                    let (Some(agent), Some(output_kind)) = (reader.u32(), reader.u8()) else {
                        break;
                    };
                    // MIS output (kind 1): one byte, 1 black and 0 grey.
                    if mis && output_kind == 1 {
                        let Some(colour) = reader.u8() else {
                            break;
                        };
                        if current.colours.is_empty() {
                            current.colours = vec![-1; current.positions.len()];
                        }
                        if let Some(slot) = current.colours.get_mut(agent as usize) {
                            *slot = i8::from(colour != 0);
                        }
                        continue;
                    }
                    if output_kind == 2 {
                        // The BFS tree: depth, parent port or none, children.
                        let (Some(depth), Some(_parent), Some(_children)) =
                            (reader.u32(), reader.optional(2), reader.u16())
                        else {
                            break;
                        };
                        if current.depths.is_empty() {
                            current.depths = vec![-1; current.positions.len()];
                        }
                        set_agent_value(&mut current.depths, agent, depth);
                        continue;
                    }
                    if output_kind != 0 {
                        understood = false;
                        break;
                    }
                    let (Some(_is_leader), Some(leader)) = (reader.u8(), reader.u32()) else {
                        break;
                    };
                    if current.leaders.is_empty() {
                        current.leaders = vec![-1; current.positions.len()];
                    }
                    set_agent_value(&mut current.leaders, agent, leader);
                    continue;
                }
                if event == 9 {
                    let (Some(visitor), Some(host), Some(_node)) =
                        (reader.u32(), reader.u32(), reader.u32())
                    else {
                        break;
                    };
                    pending_meetings.push((visitor, host));
                    continue;
                }
                if event == 10 {
                    let (Some(agent), Some(min)) = (reader.u32(), reader.u32()) else {
                        break;
                    };
                    if current.minimums.is_empty() {
                        current.minimums = (0..current.positions.len()).map(|a| a as i32).collect();
                    }
                    set_agent_value(&mut current.minimums, agent, min);
                    continue;
                }
                // From an arbitrary start, a tree edge is one of `r*`'s DFS,
                // added in a movement round; never a BFS adoption.
                let tree_edge = if general {
                    current.phase == Some(PHASE_MOVEMENT)
                } else {
                    mis || current.phase == Some(PHASE_VISIT_BACK)
                };
                if event == 5 && tree_edge {
                    let (Some(parent), Some(child), Some(parent_node), Some(child_node)) =
                        (reader.u32(), reader.u32(), reader.u32(), reader.u32())
                    else {
                        break;
                    };
                    let (Some(_), Some(_)) = (reader.optional(2), reader.optional(2)) else {
                        break;
                    };
                    if mis {
                        current.tree_edges.push((parent_node, child_node));
                    } else {
                        let agents = current.positions.len();
                        if current.depths.is_empty() {
                            current.depths = vec![-1; agents];
                        }
                        if current.parents.is_empty() {
                            current.parents = vec![-1; agents];
                        }
                        // Only the root adopts before it has been adopted.
                        let parent_depth = match current.depths.get(parent as usize) {
                            Some(&depth) if depth >= 0 => depth,
                            _ => 0,
                        };
                        set_agent_value(&mut current.depths, parent, parent_depth as u32);
                        set_agent_value(&mut current.depths, child, parent_depth as u32 + 1);
                        set_agent_value(&mut current.parents, child, parent_node);
                        pending_adoptions.push((parent, child));
                    }
                    continue;
                }
                let mut next = current.clone();
                next.step = step;
                next.meetings.clear();
                next.adoptions.clear();
                match event {
                    0 => {
                        if let Some(code) = reader.u8() {
                            next.phase = Some(code);
                            // `r*` walks alone, with no group move to end a
                            // scan.
                            if general && !matches!(code, PHASE_SCAN_OUT | PHASE_SCAN_BACK) {
                                next.scan = None;
                            }
                        }
                    }
                    1 => {
                        let agent = reader.u32();
                        let from = reader.u32();
                        let to = reader.u32();
                        let out_port = reader.u16();
                        let _ = reader.optional(2);
                        if let (Some(a), Some(t)) = (agent, to) {
                            if (a as usize) < next.positions.len() {
                                next.positions[a as usize] = t;
                            }
                        }
                        // MIS: a settler away from home is scanning. On the
                        // way out it leaves its home through the port it
                        // scans; on the way back the port stays the same.
                        if let (true, Some(a), Some(from), Some(port)) =
                            (mis, agent, from, out_port)
                        {
                            let at_home = next.homes.get(a as usize) == Some(&(from as i32));
                            // From an arbitrary start others leave home too.
                            let scanning = !general || next.phase == Some(PHASE_SCAN_OUT);
                            if at_home && scanning {
                                next.scan = Some((a, port));
                            }
                        }
                    }
                    2 => {
                        let count = reader.u32().unwrap_or(0);
                        let mut ids = Vec::with_capacity(count as usize);
                        for _ in 0..count {
                            if let Some(id) = reader.u32() {
                                ids.push(id);
                            } else {
                                break;
                            }
                        }
                        let _ = reader.u32();
                        let to = reader.u32();
                        let _ = reader.u16();
                        next.scan = None;
                        if let Some(t) = to {
                            for id in ids {
                                if (id as usize) < next.positions.len() {
                                    next.positions[id as usize] = t;
                                }
                            }
                        }
                    }
                    3 => {
                        let agent = reader.u32();
                        let node = reader.u32();
                        next.scan = None;
                        if let (Some(a), Some(n)) = (agent, node) {
                            if (a as usize) < next.positions.len() {
                                next.positions[a as usize] = n;
                                next.statuses[a as usize] = 0;
                            }
                        }
                    }
                    4 => {
                        let agent = reader.u32();
                        let _ = reader.u8();
                        let status = reader.u8();
                        if let (Some(a), Some(s)) = (agent, status) {
                            if (a as usize) < next.statuses.len() {
                                next.statuses[a as usize] = s;
                            }
                        }
                    }
                    5 => {
                        let _ = reader.take(16);
                        let _ = reader.optional(2);
                        let _ = reader.optional(2);
                    }
                    6 => {
                        let _ = reader.u32();
                        let _ = reader.u8();
                    }
                    _ => {
                        understood = false;
                        break;
                    }
                }
                current = next.clone();
                frames.push(next);
            }
            3 | 4 => {
                let count = match reader.u32() {
                    Some(v) => v as usize,
                    None => break,
                };
                let mut positions = Vec::with_capacity(count);
                let mut statuses = Vec::with_capacity(count);
                let mut homes = Vec::with_capacity(count);
                for _ in 0..count {
                    positions.push(match reader.u32() {
                        Some(v) => v,
                        None => break,
                    });
                    statuses.push(match reader.u8() {
                        Some(v) => v,
                        None => break,
                    });
                    homes.push(reader.optional(4).unwrap_or(-1));
                }
                let mut transit = Vec::new();
                if record_type == 4 {
                    transit.reserve(count);
                    for _ in 0..count {
                        transit.push(reader.optional(4).unwrap_or(-1));
                    }
                }
                current = Frame {
                    step,
                    positions,
                    statuses,
                    homes,
                    label: None,
                    transit,
                    probes: std::mem::take(&mut pending_probes),
                    phase: current.phase,
                    minimums: std::mem::take(&mut current.minimums),
                    meetings: std::mem::take(&mut pending_meetings),
                    leaders: std::mem::take(&mut current.leaders),
                    roles: Vec::new(),
                    boards: Vec::new(),
                    present: Vec::new(),
                    colours: std::mem::take(&mut current.colours),
                    tree_edges: std::mem::take(&mut current.tree_edges),
                    scan: current.scan,
                    depths: std::mem::take(&mut current.depths),
                    parents: std::mem::take(&mut current.parents),
                    adoptions: std::mem::take(&mut pending_adoptions),
                };
                if general && current.leaders.is_empty() {
                    if let Some(leader) = mis_general_view::walking_leader(&current) {
                        current.leaders = vec![leader as i32; current.positions.len()];
                    }
                }
                frames.push(current.clone());
            }
            _ => {
                understood = false;
                break;
            }
        }
    }
    let mut final_state = final_frame(result, mis);
    if mis {
        if let Some(last) = frames.last() {
            final_state.tree_edges.clone_from(&last.tree_edges);
            if general {
                final_state.minimums.clone_from(&last.minimums);
                final_state.leaders.clone_from(&last.leaders);
            }
        }
    }
    if frames.last().map_or(true, |f| !same_frame(f, &final_state)) {
        frames.push(final_state);
    }
    let mut output = Vec::with_capacity(frames.len() + 1);
    output.push(initial);
    output.extend(frames);
    (output, understood)
}

fn checked(document: &Document, id: &str) -> bool {
    match setting(id) {
        Some(text) => text == "true",
        None => element::<HtmlInputElement>(document, id).checked(),
    }
}

fn set_disabled(element: &HtmlElement, disabled: bool) {
    if disabled {
        let _ = element.set_attribute("disabled", "disabled");
    } else {
        let _ = element.remove_attribute("disabled");
    }
}

fn set_busy(state: &Rc<RefCell<AppState>>, busy: bool) {
    {
        let mut app = state.borrow_mut();
        app.busy = busy;
        for id in ["reset", "compare", "comparePreset", "import"] {
            if let Some(button) = app.document.get_element_by_id(id) {
                if let Ok(button) = button.dyn_into::<HtmlElement>() {
                    set_disabled(&button, busy);
                }
            }
        }
        set_disabled(&element::<HtmlElement>(&app.document, "cancel"), !busy);
    }
    emit_state(state);
}

/// The word for one unit of time of the loaded run.
fn unit_word(app: &AppState) -> &'static str {
    match app.config.as_ref().map(|config| config.algorithm.as_str()) {
        Some("rooted_async_random") => "Epoch",
        _ => "Round",
    }
}

/// What the look beat says an agent sees, for the model's communication axis.
fn look_sentence(model: &ModelConfig) -> String {
    match model.comm.as_str() {
        "none" => "Agents see nobody, only whether another agent shares their node; a whiteboard adds a record every agent on the node can read.".to_owned(),
        "h-hop" => format!(
            "Agents see every agent within {} hop{} over the edges present that round.",
            model.hops,
            if model.hops == 1 { "" } else { "s" }
        ),
        "global" => "Agents see every agent.".to_owned(),
        _ => "Agents see only who stands on their own node.".to_owned(),
    }
}

/// The agents acting in the turn on screen, as a short phrase.
fn who_phrase(actors: &[(usize, u32, u32)]) -> String {
    match actors {
        [] => "nobody acts".to_owned(),
        [(agent, _, _)] => format!("agent {agent}"),
        [a, b] => format!("agents {}, {}", a.0, b.0),
        [a, b, c] => format!("agents {}, {}, {}", a.0, b.0, c.0),
        many => format!("{} agents", many.len()),
    }
}

fn update_frame_label(app: &AppState) {
    let last = app.frames.last().map_or(0, |frame| frame.step);
    let step = app.frames.get(app.frame).map_or(0, |frame| frame.step);
    let unit = unit_word(app);
    set_text(
        &app.document,
        "frameLabel",
        &format!("{unit} {step} / {last} \u{b7} frame {}", app.frame),
    );
    let model = app
        .config
        .as_ref()
        .map(|config| config.model.clone())
        .unwrap_or_default();
    let actors = acting(&app.frames, app.frame);
    let (head, beat_line) = match app.beat {
        None => (format!("{unit} {step}"), String::new()),
        Some(0) => (
            format!("{unit} {step} \u{b7} 1 Who: {}", who_phrase(&actors)),
            "Each acting agent is ringed.".to_owned(),
        ),
        Some(1) => (
            format!("{unit} {step} \u{b7} 2 Look: {}", who_phrase(&actors)),
            look_sentence(&model),
        ),
        Some(2) => (
            format!("{unit} {step} \u{b7} 3 Decide: {}", who_phrase(&actors)),
            "The dashed line is where each will go, and the port it takes.".to_owned(),
        ),
        Some(_) => (
            format!("{unit} {step} \u{b7} 4 Move"),
            "Agents move along their edges.".to_owned(),
        ),
    };
    set_text(&app.document, "turnHead", &head);
    set_text(
        &app.document,
        "phaseLabel",
        app.notes.get(app.frame).map_or("", String::as_str),
    );
    let mut info = app
        .frames
        .get(app.frame)
        .map_or_else(String::new, frame_caption);
    if !beat_line.is_empty() {
        if !info.is_empty() {
            info.push_str(" \u{b7} ");
        }
        info.push_str(&beat_line);
    }
    set_text(&app.document, "probeInfo", &info);
    if let Some(caption) = app.document.get_element_by_id("turn_caption") {
        let _ = caption
            .class_list()
            .toggle_with_force("hidden", app.frames.len() <= 1 && app.beat.is_none());
    }
    update_rendezvous_panel(app);
}

/// Shows rendezvous's strings and blocks for the current frame, or hides the
/// panel for any other run.
fn update_rendezvous_panel(app: &AppState) {
    let Some(panel) = app.document.get_element_by_id("rendezvousPanel") else {
        return;
    };
    let shown = app
        .config
        .as_ref()
        .zip(app.result.as_ref())
        .and_then(|(config, result)| {
            let data = result.rendezvous?;
            let step = app.frames.get(app.frame)?.step;
            Some(rendezvous_view::panel_html(&config.labels, &data, step))
        });
    let _ = panel
        .class_list()
        .toggle_with_force("hidden", shown.is_none());
    panel.set_inner_html(shown.as_deref().unwrap_or(""));
}

/// What a `RootedAsync` frame adds to the picture: the probes the head just
/// concluded, and how many agents are on edges.
fn frame_caption(frame: &Frame) -> String {
    let mut parts = Vec::new();
    if let Some(head) = frame.probes.first().map(|p| p.head) {
        let probes: Vec<String> = frame
            .probes
            .iter()
            .map(|p| {
                let rule = PROBE_RULES.get(usize::from(p.rule)).copied().unwrap_or("?");
                let found = match (p.owner, p.rule) {
                    (-1, _) => "empty".to_owned(),
                    (owner, 0) => format!("occupied by agent {owner}"),
                    (owner, _) => format!("vacated, owner agent {owner} is scouting"),
                };
                format!("port {} \u{2192} {rule}: {found}", p.port)
            })
            .collect();
        parts.push(format!("Head at node {head} probed {}", probes.join("; ")));
    }
    let moving = frame.transit.iter().filter(|&&from| from >= 0).count();
    if moving > 0 {
        parts.push(format!(
            "{moving} agent{} on an edge",
            if moving == 1 { "" } else { "s" }
        ));
    }
    parts.join(" \u{b7} ")
}

/// Recomputes the per-frame notes after the frames or the algorithm change.
fn refresh_notes(app: &mut AppState) {
    let algorithm = app
        .config
        .as_ref()
        .map_or("", |config| config.algorithm.as_str());
    let rendezvous = app.result.as_ref().and_then(|result| result.rendezvous);
    app.notes = match (algorithm, rendezvous, app.config.as_ref(), &app.groups) {
        ("rendezvous", Some(data), Some(config), _) => {
            rendezvous_view::notes(&app.frames, &config.labels, &data)
        }
        ("general", _, _, Some(groups)) => general::notes(&app.frames, groups),
        ("mis", ..) => match app.graph.as_ref() {
            Some(graph) => mis_notes(&app.frames, graph),
            None => frame_notes(&app.frames, algorithm),
        },
        (mis_general_view::KEY, ..) => match app.graph.as_ref() {
            Some(graph) => {
                let truncated = app.result.as_ref().is_some_and(|r| r.render_truncated);
                let schedule =
                    mis_general_view::schedule(&app.frames, graph, &app.starts, truncated);
                mis_general_view::notes(&app.frames, graph, schedule)
            }
            None => frame_notes(&app.frames, algorithm),
        },
        ("leader_election", ..) => match election_schedule(app) {
            Some(schedule) => election_notes(&app.frames, schedule),
            None => frame_notes(&app.frames, algorithm),
        },
        (algorithm, ..) if bfs_view::is_bfs(algorithm) => match bfs_schedules(app) {
            Some((schedule, election)) => bfs_view::notes(&app.frames, schedule, election),
            None => frame_notes(&app.frames, algorithm),
        },
        _ => frame_notes(&app.frames, algorithm),
    };
    let legend = if app.groups.is_some() && algorithm == "general" {
        "generalLegend"
    } else if algorithm == "leader_election" {
        "electionLegend"
    } else if algorithm == "mis" {
        "misLegend"
    } else if algorithm == mis_general_view::KEY {
        "misGeneralLegend"
    } else if bfs_view::is_bfs(algorithm) {
        "bfsLegend"
    } else {
        "statusLegend"
    };
    set_legend(&app.document, legend);
}

/// The loaded BFS-tree run's phase schedule, and with leader election first
/// the election's, which the BFS follows.
fn bfs_schedules(app: &AppState) -> Option<(bfs_view::BfsSchedule, Option<ElectionSchedule>)> {
    let graph = app.graph.as_ref()?;
    let algorithm = app.config.as_ref()?.algorithm.as_str();
    let max_degree = graph_max_degree(graph);
    let election = (algorithm == "leader_election_bfs")
        .then(|| ElectionSchedule::new(graph.node_count, max_degree, 0));
    let schedule = bfs_view::BfsSchedule {
        max_degree,
        offset: election.map_or(0, |election| election.length()),
    };
    Some((schedule, election))
}

/// The loaded leader-election run's schedule. The election always takes the
/// same number of rounds, so a completed run's rounds beyond it are
/// RootedDisp's; a run stopped early starts the election just before its
/// first visit.
fn election_schedule(app: &AppState) -> Option<ElectionSchedule> {
    let graph = app.graph.as_ref()?;
    let mut schedule = ElectionSchedule::new(graph.node_count, graph_max_degree(graph), 0);
    schedule.offset = match app.result.as_ref() {
        Some(result) if result.termination_code == 0 => {
            result.rounds.saturating_sub(schedule.length())
        }
        _ => app
            .frames
            .iter()
            .find(|frame| frame.phase == Some(PHASE_VISIT_OUT))
            .map_or(0, |frame| frame.step.saturating_sub(1)),
    };
    Some(schedule)
}

/// Shows the legend with id `shown` and hides the others.
fn set_legend(document: &Document, shown: &str) {
    for id in [
        "statusLegend",
        "generalLegend",
        "electionLegend",
        "misLegend",
        "misGeneralLegend",
        "bfsLegend",
    ] {
        if let Some(legend) = document.get_element_by_id(id) {
            let _ = legend.class_list().toggle_with_force("hidden", id != shown);
        }
    }
}

/// Shows the graph from the controls with the clicked starts, before a run.
fn preview(state: &Rc<RefCell<AppState>>) {
    let document = state.borrow().document.clone();
    if state.borrow().busy || select_value(&document, "placement") != "click" {
        return;
    }
    let config = read_config(&document);
    let graph = make_graph_params(
        &config.family,
        config.node_count,
        config.grid_columns,
        config.tree_branching,
        config.bipartite_left,
        config.seed,
    );
    {
        let mut app = state.borrow_mut();
        let nodes = graph.node_count;
        app.starts.retain(|node| (*node as usize) < nodes);
        let starts = app.starts.clone();
        set_value(&document, "agents", &starts.len().max(1).to_string());
        app.frames = vec![initial_frame(&starts)];
        app.frame = 0;
        app.notes = vec![format!(
            "{} agents placed · click a node to add one, shift-click to remove one",
            starts.len()
        )];
        app.graph = Some(graph);
        app.config = Some(config);
        app.result = None;
        app.groups = None;
        app.layout.clear();
        app.layout_size = (0.0, 0.0);
        app.selected = None;
        let _ = element::<Element>(&document, "emptyState")
            .class_list()
            .add_1("hidden");
        set_disabled(&element::<HtmlElement>(&document, "export"), true);
        set_text(&document, "runTitle", "Placing agents");
        set_legend(&document, "statusLegend");
        set_timeline(&app);
    }
    resize(state);
}

fn place_click(state: &Rc<RefCell<AppState>>, event: &MouseEvent) {
    let node = {
        let app = state.borrow();
        if app.busy || select_value(&app.document, "placement") != "click" {
            return;
        }
        let rect = app.canvas.get_bounding_client_rect();
        let x = f64::from(event.client_x()) - rect.left();
        let y = f64::from(event.client_y()) - rect.top();
        app.layout
            .iter()
            .enumerate()
            .map(|(node, point)| ((point.0 - x).hypot(point.1 - y), node))
            .filter(|(distance, _)| *distance < 14.0)
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, node)| node as u32)
    };
    let Some(node) = node else {
        return;
    };
    {
        let mut app = state.borrow_mut();
        let nodes = app.graph.as_ref().map_or(0, |graph| graph.node_count);
        if event.shift_key() {
            if let Some(index) = app.starts.iter().rposition(|start| *start == node) {
                app.starts.remove(index);
            }
        } else if app.starts.len() < nodes {
            app.starts.push(node);
        }
    }
    preview(state);
}

/// A GeneralDisp preset: the graph and starts of a tested fixture, then a run.
fn general_preset(state: &Rc<RefCell<AppState>>, family: &str, nodes: usize, starts: &[u32]) {
    let document = state.borrow().document.clone();
    set_value(&document, "algorithm", "general");
    set_value(&document, "family", family);
    set_value(&document, "placement", "click");
    set_value(&document, "traceMode", "full");
    set_value(&document, "nodes", &nodes.to_string());
    sync_groups_input(&document);
    state.borrow_mut().starts = starts.to_vec();
    run(state);
}

fn set_timeline(app: &AppState) {
    let timeline = element::<HtmlInputElement>(&app.document, "scrub");
    timeline.set_max(&app.frames.len().saturating_sub(1).to_string());
    timeline.set_value(&app.frame.to_string());
    timeline.set_disabled(app.frames.len() <= 1);
    for id in ["step_back", "step_event", "step_time"] {
        set_disabled(
            &element::<HtmlElement>(&app.document, id),
            app.frames.len() <= 1,
        );
    }
    update_frame_label(app);
}

fn set_frame(state: &Rc<RefCell<AppState>>, index: isize) {
    let mut app = state.borrow_mut();
    if app.frames.is_empty() {
        return;
    }
    app.frame = index.clamp(0, app.frames.len() as isize - 1) as usize;
    app.glide = None;
    let timeline = element::<HtmlInputElement>(&app.document, "scrub");
    timeline.set_value(&app.frame.to_string());
    update_frame_label(&app);
    drop(app);
    render(state);
    emit_state(state);
    emit_selection(state);
}

/// Whether any agent stands somewhere else in `frame` than in `before`.
fn moved(before: &Frame, frame: &Frame) -> bool {
    before.positions != frame.positions || before.transit != frame.transit
}

/// Whether playback with still steps skipped shows frame `j`: it has a move,
/// ends a run of still frames, or `marked` says something happened there.
fn shown_when_skipping(frames: &[Frame], j: usize, marked: &dyn Fn(usize) -> bool) -> bool {
    let last = frames.len().saturating_sub(1);
    j == 0
        || j >= last
        || moved(&frames[j - 1], &frames[j])
        || moved(&frames[j], &frames[j + 1])
        || marked(j)
}

/// The frame after `index`. With `skip_still`, a run of frames in which
/// nobody moves shows only as its last frame and its `marked` frames.
fn next_frame(
    frames: &[Frame],
    index: usize,
    skip_still: bool,
    marked: &dyn Fn(usize) -> bool,
) -> usize {
    let mut next = (index + 1).min(frames.len().saturating_sub(1));
    while skip_still && !shown_when_skipping(frames, next, marked) {
        next += 1;
    }
    next
}

/// The frame before `index`, skipping still frames as [`next_frame`] does.
fn prev_frame(
    frames: &[Frame],
    index: usize,
    skip_still: bool,
    marked: &dyn Fn(usize) -> bool,
) -> usize {
    let mut prev = index.saturating_sub(1);
    while skip_still && !shown_when_skipping(frames, prev, marked) {
        prev -= 1;
    }
    prev
}

/// Frames the GeneralDisp note line has a group change for.
fn group_change(app: &AppState, j: usize) -> bool {
    match (&app.groups, app.frames.get(j)) {
        (Some(groups), Some(frame)) => groups.changed_at(frame.step),
        _ => false,
    }
}

/// How the speed setting plays: the time between frames, and the length of a
/// turn when it is played as four beats (`turn:<ms>`).
struct Pace {
    interval: f64,
    turn: Option<f64>,
}

/// The speed menu's value: `1`, `5`, `10`, `20`, `100` times, `max`, or
/// `turn:250`, `turn:1000`, `turn:3000` milliseconds a turn. 1x is one frame
/// in two seconds.
fn pace(document: &Document) -> Pace {
    let text = setting("speed").unwrap_or_else(|| "10".to_owned());
    if let Some(turn) = text
        .strip_prefix("turn:")
        .and_then(|ms| ms.parse::<f64>().ok())
        .filter(|ms| *ms >= 40.0)
    {
        return Pace {
            interval: turn / 4.0,
            turn: Some(turn),
        };
    }
    let _ = document;
    let interval = if text == "max" {
        16.0
    } else {
        2000.0 / text.parse::<f64>().unwrap_or(10.0).max(0.1)
    };
    Pace {
        interval: interval.max(4.0),
        turn: None,
    }
}

/// Moves to the next frame, gliding the agents that moved instead of
/// jumping them, over `min(260, interval × 0.8)` ms. `coarse` moves to the
/// first frame of the next round instead.
fn step_forward(state: &Rc<RefCell<AppState>>) {
    step_forward_by(state, false);
}

fn step_forward_by(state: &Rc<RefCell<AppState>>, coarse: bool) {
    let (from, to) = {
        let app = state.borrow();
        let skip = checked(&app.document, "skipStill");
        let marked = |j| group_change(&app, j);
        let mut to = next_frame(&app.frames, app.frame, skip, &marked);
        if coarse {
            let step = app.frames.get(app.frame).map_or(0, |frame| frame.step);
            while app.frames.get(to).is_some_and(|frame| frame.step <= step)
                && to + 1 < app.frames.len()
            {
                to += 1;
            }
        }
        (app.frame, to)
    };
    set_frame(state, to as isize);
    let started = {
        let mut app = state.borrow_mut();
        let large = app
            .graph
            .as_ref()
            .map_or(true, |graph| graph.node_count > 2500);
        if app.frame == from || large || !checked(&app.document, "showAgents") {
            return;
        }
        let speed = pace(&app.document).interval;
        let started = js_sys::Date::now();
        app.glide = Some(Glide {
            from,
            started,
            duration: 260.0_f64.min(speed * 0.8),
        });
        started
    };
    animate(state, started);
}

/// One step back, as the scrubber's back button does, skipping still frames
/// as playback does.
fn step_back(state: &Rc<RefCell<AppState>>) {
    let prev = {
        let app = state.borrow();
        let marked = |j| group_change(&app, j);
        prev_frame(
            &app.frames,
            app.frame,
            checked(&app.document, "skipStill"),
            &marked,
        )
    };
    set_frame(state, prev as isize);
}

/// Redraws on every animation frame until the glide that began at `started`
/// ends or a newer one replaces it.
fn animate(state: &Rc<RefCell<AppState>>, started: f64) {
    let state = Rc::clone(state);
    let next = Closure::once_into_js(move || {
        let running = {
            let app = state.borrow();
            match app.glide {
                Some(glide) if glide.started == started => {
                    Some(glide_progress(&glide, js_sys::Date::now()) < 1.0)
                }
                _ => None,
            }
        };
        match running {
            Some(true) => {
                render(&state);
                animate(&state, started);
            }
            Some(false) => {
                state.borrow_mut().glide = None;
                render(&state);
            }
            None => {}
        }
    });
    if let Some(window) = web_sys::window() {
        let _ = window.request_animation_frame(next.unchecked_ref());
    }
}

fn layout_for(graph: &Graph, width: f64, height: f64) -> Vec<(f64, f64)> {
    let n = graph.node_count;
    if n == 0 {
        return Vec::new();
    }
    let margin = 30.0_f64.max(width.min(height) * 0.08);
    let mut points = vec![(width / 2.0, height / 2.0); n];
    if graph.family == "path" {
        for (i, point) in points.iter_mut().enumerate() {
            point.0 = margin
                + (width - margin * 2.0)
                    * if n == 1 {
                        0.5
                    } else {
                        i as f64 / (n - 1) as f64
                    };
            point.1 = height / 2.0 + (i as f64 * 0.55).sin() * height * 0.06;
        }
    } else if graph.family == "grid" {
        let columns = graph.grid_columns.max(1);
        let rows = if n == 0 { 0 } else { 1 + (n - 1) / columns };
        for (i, point) in points.iter_mut().enumerate() {
            point.0 = margin
                + (width - margin * 2.0) * (i % columns) as f64
                    / columns.saturating_sub(1).max(1) as f64;
            point.1 = margin
                + (height - margin * 2.0) * (i / columns) as f64
                    / rows.saturating_sub(1).max(1) as f64;
        }
    } else if graph.family == "tree" || graph.family == "balanced_tree" {
        points = tree_layout(graph, width, height, margin);
    } else if graph.family == "star" {
        // Hub at the centre, leaves on one ring.  A star's entire structure is
        // "one node adjacent to every other", which a plain circle hides by
        // putting the hub on the rim among its own leaves.
        let (radius_x, radius_y) = ring_radii(width, height, margin);
        points[0] = (width / 2.0, height / 2.0);
        let leaves = n.saturating_sub(1).max(1) as f64;
        for (i, point) in points.iter_mut().enumerate().skip(1) {
            let angle =
                -std::f64::consts::FRAC_PI_2 + (i - 1) as f64 * std::f64::consts::TAU / leaves;
            point.0 = width / 2.0 + angle.cos() * radius_x;
            point.1 = height / 2.0 + angle.sin() * radius_y;
        }
    } else if graph.family == "random" {
        let usable_width = (width - margin * 2.0).max(1.0);
        let usable_height = (height - margin * 2.0).max(1.0);
        for (i, point) in points.iter_mut().enumerate() {
            point.0 = margin + usable_width * layout_noise(i, 0x9e37_79b9);
            point.1 = margin + usable_height * layout_noise(i, 0x85eb_ca6b);
        }
    } else {
        // An ellipse rather than a circle. A circle is sized by the shorter axis,
        // so on a wide canvas it left roughly a quarter of the width empty on
        // each side while the graph sat squeezed in the middle. Spreading the
        // ring over both axes uses that space without changing what the picture
        // says: a cycle is still a ring, a complete graph still regular.
        let (radius_x, radius_y) = ring_radii(width, height, margin);
        for (i, point) in points.iter_mut().enumerate() {
            let angle =
                -std::f64::consts::FRAC_PI_2 + i as f64 * std::f64::consts::TAU / n.max(1) as f64;
            point.0 = width / 2.0 + angle.cos() * radius_x;
            point.1 = height / 2.0 + angle.sin() * radius_y;
        }
    }
    if graph.family == "random" && n <= 600 {
        spring_layout(graph, width, height, points)
    } else {
        points
    }
}

/// Tidy layered layout derived from the tree's own edges rather than from an
/// index convention.
///
/// Reading the structure back out of the edges is what makes this work for any
/// branching factor, for unbalanced trees, and for imported executions whose
/// node numbering this code did not choose. Leaves take successive slots left
/// to right and every parent is centred between its first and last child, so
/// no edge crosses another.
/// Semi-axes for a ring that fills the drawable box on both axes.
///
/// Port chips and agent markers are drawn outside their node, so the ring stops
/// short of the margin rather than sitting on it.
fn ring_radii(width: f64, height: f64, margin: f64) -> (f64, f64) {
    let inset = margin + RING_LABEL_INSET;
    (
        20.0_f64.max(width / 2.0 - inset),
        20.0_f64.max(height / 2.0 - inset),
    )
}

fn tree_layout(graph: &Graph, width: f64, height: f64, margin: f64) -> Vec<(f64, f64)> {
    let n = graph.node_count;
    let neighbors = sorted_neighbors(graph);
    let mut depth = vec![usize::MAX; n];
    let mut children: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut order = Vec::with_capacity(n);

    // Breadth-first from node 0, so `order` is sorted by depth.
    depth[0] = 0;
    let mut queue = std::collections::VecDeque::from([0_usize]);
    while let Some(node) = queue.pop_front() {
        order.push(node);
        for &next in &neighbors[node] {
            if depth[next] == usize::MAX {
                depth[next] = depth[node] + 1;
                children[node].push(next);
                queue.push_back(next);
            }
        }
    }

    // Leaves claim successive slots in a depth-first left-to-right walk.
    let mut slot = vec![0.0_f64; n];
    let mut next_slot = 0.0_f64;
    let mut stack = vec![0_usize];
    while let Some(node) = stack.pop() {
        if children[node].is_empty() {
            slot[node] = next_slot;
            next_slot += 1.0;
        }
        stack.extend(children[node].iter().rev());
    }
    // Deepest first, so a parent is centred once its children are placed.
    for &node in order.iter().rev() {
        if let (Some(&first), Some(&last)) = (children[node].first(), children[node].last()) {
            slot[node] = (slot[first] + slot[last]) / 2.0;
        }
    }

    // Anything unreachable from node 0 is not part of the tree; give it a row
    // of its own rather than stacking it on the root.
    let mut max_depth = order.iter().map(|&node| depth[node]).max().unwrap_or(0);
    let orphans: Vec<usize> = (0..n).filter(|&node| depth[node] == usize::MAX).collect();
    if !orphans.is_empty() {
        max_depth += 1;
        for &node in &orphans {
            depth[node] = max_depth;
            slot[node] = next_slot;
            next_slot += 1.0;
        }
    }

    let usable_width = (width - margin * 2.0).max(1.0);
    let usable_height = (height - margin * 2.0).max(1.0);
    let span = (next_slot - 1.0).max(1.0);
    let mut points = Vec::with_capacity(n);
    for node in 0..n {
        let x = if next_slot <= 1.0 {
            width / 2.0
        } else {
            margin + usable_width * slot[node] / span
        };
        let y = if max_depth == 0 {
            height / 2.0
        } else {
            margin + usable_height * depth[node] as f64 / max_depth as f64
        };
        points.push((x, y));
    }
    points
}

fn layout_noise(index: usize, salt: u32) -> f64 {
    let mut value = (index as u32).wrapping_add(1).wrapping_mul(salt) ^ 0xa5a5_5a5a;
    value ^= value << 13;
    value ^= value >> 17;
    value ^= value << 5;
    f64::from(value) / 4_294_967_296.0
}

fn spring_layout(
    graph: &Graph,
    width: f64,
    height: f64,
    mut points: Vec<(f64, f64)>,
) -> Vec<(f64, f64)> {
    let n = graph.node_count;
    if n < 2 {
        return points;
    }
    let margin = 30.0_f64.max(width.min(height) * 0.08);
    let area = (width - margin * 2.0).max(1.0) * (height - margin * 2.0).max(1.0);
    let ideal = (area / n as f64).sqrt().clamp(12.0, 100.0);
    let mut temperature = width.min(height) * 0.12;
    let shortest = width.min(height);
    let gravity_x = GRAVITY * (shortest / width.max(1.0));
    let gravity_y = GRAVITY * (shortest / height.max(1.0));
    for _ in 0..80 {
        let mut force = vec![(0.0, 0.0); n];
        for a in 0..n {
            for b in (a + 1)..n {
                let dx = points[a].0 - points[b].0;
                let dy = points[a].1 - points[b].1;
                let distance = (dx * dx + dy * dy).sqrt().max(1.0);
                let strength = (ideal * ideal / distance * 0.06).min(ideal * 2.0);
                let fx = dx / distance * strength;
                let fy = dy / distance * strength;
                force[a].0 += fx;
                force[a].1 += fy;
                force[b].0 -= fx;
                force[b].1 -= fy;
            }
        }
        for edge in graph.edges.chunks_exact(2) {
            let a = edge[0] as usize;
            let b = edge[1] as usize;
            let (Some(a_point), Some(b_point)) = (points.get(a), points.get(b)) else {
                continue;
            };
            let dx = b_point.0 - a_point.0;
            let dy = b_point.1 - a_point.1;
            let distance = (dx * dx + dy * dy).sqrt().max(1.0);
            let strength = distance * distance / ideal * 0.06;
            let fx = dx / distance * strength;
            let fy = dy / distance * strength;
            force[a].0 += fx;
            force[a].1 += fy;
            force[b].0 -= fx;
            force[b].1 -= fy;
        }
        for i in 0..n {
            // Gravity is weaker along the longer axis. With one coefficient on
            // both axes the layout relaxed into a circle whatever the canvas
            // shape, so a wide canvas ended up with a round graph adrift in the
            // middle and had to be stretched afterwards. Scaling the pull by
            // each axis lets the graph settle into the box's own proportions,
            // which is a real equilibrium rather than a distorted one: only
            // this external field is anisotropic, while the repulsion and edge
            // forces that set the distance between nodes stay isotropic.
            force[i].0 += (width / 2.0 - points[i].0) * gravity_x;
            force[i].1 += (height / 2.0 - points[i].1) * gravity_y;
            let magnitude = force[i].0.hypot(force[i].1).max(1.0);
            let step = magnitude.min(temperature) / magnitude;
            points[i].0 += force[i].0 * step;
            points[i].1 += force[i].1 * step;
        }
        temperature *= 0.94;
    }
    fit_layout(points, width, height, margin)
}

fn fit_layout(
    mut points: Vec<(f64, f64)>,
    width: f64,
    height: f64,
    margin: f64,
) -> Vec<(f64, f64)> {
    let min_x = points
        .iter()
        .map(|point| point.0)
        .fold(f64::INFINITY, f64::min);
    let max_x = points
        .iter()
        .map(|point| point.0)
        .fold(f64::NEG_INFINITY, f64::max);
    let min_y = points
        .iter()
        .map(|point| point.1)
        .fold(f64::INFINITY, f64::min);
    let max_y = points
        .iter()
        .map(|point| point.1)
        .fold(f64::NEG_INFINITY, f64::max);
    let span_x = (max_x - min_x).max(1.0);
    let span_y = (max_y - min_y).max(1.0);
    let fit_x = (width - margin * 2.0).max(1.0) / span_x;
    let fit_y = (height - margin * 2.0).max(1.0) / span_y;
    // A single uniform scale is bounded by the tighter axis, which on a wide
    // canvas left most of the width unused. Letting the axes differ takes that
    // space back, but only up to STRETCH_LIMIT: a force-directed layout encodes
    // distance, so stretching without bound would misreport how far apart
    // nodes are.
    let uniform = fit_x.min(fit_y);
    let scale_x = (fit_x.min(uniform * STRETCH_LIMIT) * 0.94).max(0.01);
    let scale_y = (fit_y.min(uniform * STRETCH_LIMIT) * 0.94).max(0.01);
    let center_x = (min_x + max_x) / 2.0;
    let center_y = (min_y + max_y) / 2.0;
    for point in &mut points {
        point.0 = (width / 2.0 + (point.0 - center_x) * scale_x).clamp(margin, width - margin);
        point.1 = (height / 2.0 + (point.1 - center_y) * scale_y).clamp(margin, height - margin);
    }
    points
}

/// Sorted neighbour lists.  A node's local port for a neighbour is that
/// neighbour's index in this list -- the one rule both the canvas and the hover
/// table read, so the two can never disagree about a port number.
fn sorted_neighbors(graph: &Graph) -> Vec<Vec<usize>> {
    let mut neighbors = vec![Vec::<usize>::new(); graph.node_count];
    for edge in graph.edges.chunks_exact(2) {
        let (a, b) = (edge[0] as usize, edge[1] as usize);
        if a < graph.node_count && b < graph.node_count {
            neighbors[a].push(b);
            neighbors[b].push(a);
        }
    }
    for list in &mut neighbors {
        list.sort_unstable();
    }
    neighbors
}

fn port_labels_are_legible(graph: &Graph) -> bool {
    let edge_count = graph.edges.len() / 2;
    if edge_count > MAX_PORT_LABEL_EDGES {
        return false;
    }
    let mut degrees = vec![0_usize; graph.node_count];
    for edge in graph.edges.chunks_exact(2) {
        let (a, b) = (edge[0] as usize, edge[1] as usize);
        if let Some(degree) = degrees.get_mut(a) {
            *degree += 1;
        }
        if let Some(degree) = degrees.get_mut(b) {
            *degree += 1;
        }
    }
    degrees.into_iter().max().unwrap_or(0) <= MAX_PORT_LABEL_DEGREE
}

/// One laid-out port label.
#[derive(Clone, Debug, PartialEq)]
struct PortChip {
    x: f64,
    y: f64,
    half_width: f64,
    label: String,
}

/// How far the agent markers around a node reach.  Mirrors the marker geometry
/// in `render` so port chips can sit outside them rather than on top.
fn agent_ring_extent(count: usize, radius: f64) -> f64 {
    if count == 0 {
        return radius;
    }
    radius + 5.0 + count.min(10) as f64 + (2.0_f64).max(radius * 0.58)
}

/// Smallest gap between consecutive bearings around a full turn.
fn smallest_angular_gap(bearings: &[f64]) -> f64 {
    if bearings.len() < 2 {
        return std::f64::consts::TAU;
    }
    let wrapped = bearings[0] + std::f64::consts::TAU - bearings[bearings.len() - 1];
    bearings
        .windows(2)
        .map(|pair| pair[1] - pair[0])
        .fold(wrapped, f64::min)
}

/// Lays each port label on a ring around the node that owns it, at the bearing
/// of that port's own edge.
///
/// Placing per node rather than per edge is what makes these readable.  The
/// previous per-edge placement offset every label by its own port number, so
/// labels sat at four different distances from their node, flipped sides on
/// port 4, and on short edges crossed the midpoint into the neighbour's
/// territory.  A ring gives every chip one distance from the node that owns it,
/// and widens when a node's edges leave at similar bearings.
fn port_chips(
    graph: &Graph,
    points: &[(f64, f64)],
    radius: f64,
    agents_at: &[usize],
    measure: &dyn Fn(&str) -> f64,
) -> Vec<PortChip> {
    let neighbors = sorted_neighbors(graph);
    let mut chips = Vec::new();
    for (node, list) in neighbors.iter().enumerate() {
        let Some(&origin) = points.get(node) else {
            continue;
        };
        let mut spokes: Vec<(f64, usize, f64)> = Vec::with_capacity(list.len());
        let mut shortest = f64::INFINITY;
        for (port, &neighbor) in list.iter().enumerate() {
            let Some(&target) = points.get(neighbor) else {
                continue;
            };
            let (dx, dy) = (target.0 - origin.0, target.1 - origin.1);
            let length = dx.hypot(dy);
            if length < 1.0 {
                continue;
            }
            shortest = shortest.min(length);
            let label = port.to_string();
            let half = measure(&label) / 2.0 + PORT_CHIP_PADDING;
            spokes.push((dy.atan2(dx), port, half));
        }
        if spokes.is_empty() {
            continue;
        }
        spokes.sort_by(|a, b| a.0.total_cmp(&b.0));

        // Clear the node and any agent markers drawn around it.
        let mut ring = agent_ring_extent(agents_at.get(node).copied().unwrap_or(0), radius) + 8.0;
        // Widen until neighbouring chips on the ring clear each other.
        let bearings: Vec<f64> = spokes.iter().map(|spoke| spoke.0).collect();
        let half_gap = (smallest_angular_gap(&bearings) / 2.0).sin().abs();
        if half_gap > f64::EPSILON {
            let widest = spokes.iter().map(|s| s.2).fold(0.0_f64, f64::max);
            ring = ring.max((widest + 2.0) / half_gap);
        }
        // Never past the midpoint of the node's shortest edge, so a chip always
        // reads as belonging to this node rather than its neighbour.
        ring = ring.min(shortest * 0.44);

        for (bearing, port, half_width) in spokes {
            // Nudge each chip to the left of its own outgoing bearing.  The two
            // chips on an edge therefore land on opposite sides of it -- left of
            // A->B is right of B->A -- so they cannot collide head-on however
            // short the edge is.  Without this, every gap on a path graph held
            // two competing chips and the lower node index always won, which
            // silently deleted one whole port number from the display.
            let offset = PORT_CHIP_HEIGHT / 2.0 + 2.0;
            chips.push(PortChip {
                x: origin.0 + bearing.cos() * ring - bearing.sin() * offset,
                y: origin.1 + bearing.sin() * ring + bearing.cos() * offset,
                half_width,
                label: port.to_string(),
            });
        }
    }
    chips
}

/// Drops any chip that would overlap one already kept.  Clamping the ring to
/// the shortest edge can still leave two chips fighting on a dense graph; a
/// dropped label is recoverable by hovering, an unreadable pile of them is not.
/// Returns the kept chips and how many were dropped.
fn resolve_port_overlaps(chips: Vec<PortChip>) -> (Vec<PortChip>, usize) {
    let mut kept: Vec<PortChip> = Vec::with_capacity(chips.len());
    let mut dropped = 0;
    for chip in chips {
        let clash = kept.iter().any(|other| {
            (chip.x - other.x).abs() < chip.half_width + other.half_width + 2.0
                && (chip.y - other.y).abs() < PORT_CHIP_HEIGHT + 2.0
        });
        if clash {
            dropped += 1;
        } else {
            kept.push(chip);
        }
    }
    (kept, dropped)
}

fn rounded_rect(context: &CanvasRenderingContext2d, x: f64, y: f64, w: f64, h: f64, r: f64) {
    context.begin_path();
    context.move_to(x + r, y);
    let _ = context.arc_to(x + w, y, x + w, y + h, r);
    let _ = context.arc_to(x + w, y + h, x, y + h, r);
    let _ = context.arc_to(x, y + h, x, y, r);
    let _ = context.arc_to(x, y, x + w, y, r);
    context.close_path();
}

/// A bordered chip rather than bare text: port labels sit on top of edges, and
/// an outline is what separates one from the line it covers.
fn draw_port_chip(
    context: &CanvasRenderingContext2d,
    chip: &PortChip,
    foreground: &str,
    background: &str,
    border: &str,
) {
    rounded_rect(
        context,
        chip.x - chip.half_width,
        chip.y - PORT_CHIP_HEIGHT / 2.0,
        chip.half_width * 2.0,
        PORT_CHIP_HEIGHT,
        4.0,
    );
    context.set_fill_style_str(background);
    context.fill();
    context.set_stroke_style_str(border);
    context.stroke();
    context.set_fill_style_str(foreground);
    let _ = context.fill_text(&chip.label, chip.x, chip.y + 0.5);
}

/// Agents standing on one node beyond this many are drawn as one disc with a
/// count badge.
const MAX_FANNED: usize = 6;

/// The next frame's difference from the one on screen: the agents that act in
/// this turn, with the node each is heading for.
fn acting(frames: &[Frame], index: usize) -> Vec<(usize, u32, u32)> {
    let (Some(now), Some(next)) = (frames.get(index), frames.get(index + 1)) else {
        return Vec::new();
    };
    (0..now.positions.len())
        .filter_map(|agent| {
            let from = *now.positions.get(agent)?;
            let to = *next.positions.get(agent)?;
            let changed = from != to
                || now.statuses.get(agent) != next.statuses.get(agent)
                || now.transit.get(agent) != next.transit.get(agent);
            changed.then_some((agent, from, to))
        })
        .collect()
}

/// The port of `from` that leads to `to`, as the page labels ports.
fn port_to(graph: &Graph, from: u32, to: u32, one_way: bool) -> Option<usize> {
    let mut neighbours: Vec<usize> = graph
        .edges
        .chunks_exact(2)
        .filter_map(|edge| {
            let (a, b) = (edge[0], edge[1]);
            if a == from {
                Some(b as usize)
            } else if b == from && !one_way {
                Some(a as usize)
            } else {
                None
            }
        })
        .collect();
    neighbours.sort_unstable();
    neighbours.iter().position(|&n| n == to as usize)
}

fn render(state: &Rc<RefCell<AppState>>) {
    let app = state.borrow();
    let context = match app
        .canvas
        .get_context("2d")
        .ok()
        .flatten()
        .and_then(|v| v.dyn_into::<CanvasRenderingContext2d>().ok())
    {
        Some(c) => c,
        None => return,
    };
    let rect = app.canvas.get_bounding_client_rect();
    let width = rect.width();
    let height = rect.height();
    let dpr = device_pixel_ratio();
    let _ = context.set_transform(dpr, 0.0, 0.0, dpr, 0.0, 0.0);
    context.clear_rect(0.0, 0.0, width, height);
    let (graph, frame) = match (app.graph.as_ref(), app.frames.get(app.frame)) {
        (Some(g), Some(f)) => (g, f),
        _ => return,
    };
    let points = if app.layout.len() == graph.node_count {
        app.layout.clone()
    } else {
        layout_for(graph, width, height)
    };
    let tokens = theme(&app.document);
    let (border, empty_fill) = (tokens.border.clone(), tokens.surface.clone());
    let model = app
        .config
        .as_ref()
        .map(|config| config.model.clone())
        .unwrap_or_default();
    let show_edges = checked(&app.document, "showEdges");
    let ports_requested = checked(&app.document, "showPorts");
    let ports_legible = port_labels_are_legible(graph);
    let show_ports = show_edges && ports_requested && ports_legible;
    set_text(
        &app.document,
        "legendTip",
        if show_edges && ports_requested && !ports_legible {
            "Port badges hidden at this density; hover a node for its full port table"
        } else {
            "Hover a node for details · click to inspect"
        },
    );
    let show_agents = checked(&app.document, "showAgents");
    let draw_individuals = show_agents && graph.node_count <= 2500;
    let by_node = if show_agents {
        visible_by_node(&app.document, frame, points.len())
    } else {
        vec![Vec::new(); points.len()]
    };
    // Agents on an edge are drawn along it rather than at either end.
    let moving = if show_agents {
        in_transit(&app.document, frame)
    } else {
        Vec::new()
    };
    let radius = (2.5_f64).max((9.0_f64).min(12.0 - graph.node_count as f64 / 1800.0));
    let shown = app
        .groups
        .as_ref()
        .map(|groups| groups.at(frame.step, frame.positions.len()));
    // An agent's fill: a fault first, then its role (GeneralDisp), then its
    // state. Fills are the shared state and fault tokens, so a colour means
    // the same here as in every other simulator.
    let agent_color = |agent: usize| -> String {
        match frame.roles.get(agent) {
            Some(1) => return tokens.crash.clone(),
            Some(2) => return tokens.byzantine.clone(),
            _ => {}
        }
        match shown.as_ref().and_then(|roles| roles.get(agent)) {
            Some(&(role, _, _)) => general::role_fill(role, &tokens).to_owned(),
            None => tokens
                .status_fill(frame.statuses.get(agent).copied().unwrap_or(1))
                .to_owned(),
        }
    };
    let previous = app
        .frame
        .checked_sub(1)
        .and_then(|index| app.frames.get(index));
    let crossed = if app.glide.is_some() || app.beat.is_some() {
        BTreeSet::new()
    } else {
        scene::crossed_edges(previous, frame)
    };
    if show_edges {
        scene::draw_edges(&context, graph, &points, frame, &crossed, &model, &tokens);
    }
    let algorithm = app
        .config
        .as_ref()
        .map_or("", |config| config.algorithm.as_str());
    // With leader election first, the election's view lasts as long as it does.
    let election_rounds = if algorithm == "leader_election_bfs" {
        ElectionSchedule::new(graph.node_count, graph_max_degree(graph), 0).length()
    } else {
        0
    };
    let election = algorithm == "leader_election"
        || (algorithm == "leader_election_bfs" && frame.step <= election_rounds);
    let tree = bfs_view::is_bfs(algorithm) && !election;
    if election {
        draw_meetings(&context, frame, &points, &tokens);
    }
    if tree {
        bfs_view::draw_edges(&context, frame, &points, &tokens.safe);
    }
    let general = algorithm == mis_general_view::KEY;
    // Both MIS algorithms draw the DFS tree and the black and grey fills.
    let mis = general || algorithm == "mis";
    if mis {
        draw_mis_tree(&context, frame, &points, &tokens);
    }
    // MIS: the fill of each node, from its settled agent's colour.
    let mis_fills: Vec<Option<&str>> = if mis {
        let mut fills = vec![None; points.len()];
        for (agent, &home) in frame.homes.iter().enumerate() {
            let fill = match frame.colours.get(agent) {
                Some(1) => &tokens.mis_black,
                Some(0) => &tokens.mis_grey,
                _ => continue,
            };
            if let Some(slot) = usize::try_from(home)
                .ok()
                .and_then(|node| fills.get_mut(node))
            {
                *slot = Some(fill.as_str());
            }
        }
        fills
    } else {
        Vec::new()
    };
    if show_ports {
        let counts: Vec<usize> = by_node.iter().map(Vec::len).collect();
        context.set_font(PORT_FONT);
        context.set_text_align("center");
        context.set_text_baseline("middle");
        context.set_line_width(1.0);
        // Measured in the live context font, so multi-digit ports size correctly
        // instead of assuming a fixed per-character width.
        let measure = |label: &str| {
            context
                .measure_text(label)
                .map(|metrics| metrics.width())
                .unwrap_or_else(|_| label.len() as f64 * 6.0)
        };
        let (chips, dropped) =
            resolve_port_overlaps(port_chips(graph, &points, radius, &counts, &measure));
        for chip in &chips {
            draw_port_chip(&context, chip, &tokens.text_2, &empty_fill, &border);
        }
        if dropped > 0 {
            set_text(
                &app.document,
                "legendTip",
                "Some port labels are hidden where they collide; hover a node for its full table",
            );
        }
    }
    if graph.node_count > 2500 {
        for (node, point) in points.iter().enumerate() {
            let agents = &by_node[node];
            let fill = agents
                .first()
                .map_or_else(|| empty_fill.clone(), |agent| agent_color(*agent));
            context.set_fill_style_str(&fill);
            context.fill_rect(point.0 - 1.0, point.1 - 1.0, 2.0, 2.0);
        }
        return;
    }
    // Where the agents were when the glide in progress began, and how far it
    // has got. The node highlight below fades with the same `t` the agent
    // markers move by, so a node lights up as its agent arrives rather than
    // the moment the step starts.
    let glide = app.glide.filter(|_| draw_individuals).and_then(|glide| {
        let before = app.frames.get(glide.from)?;
        let t = ease(glide_progress(&glide, js_sys::Date::now()));
        Some((visible_by_node(&app.document, before, points.len()), t))
    });
    let presence = match &glide {
        Some((start, t)) => occupancy_during_glide(start, &by_node, *t),
        None => occupancy_during_glide(&by_node, &by_node, 1.0),
    };
    // Nodes agents started from keep a faint ring for the whole run.
    if let Some(first) = app.frames.first().filter(|_| graph.node_count <= 500) {
        let mut seen = BTreeSet::new();
        for &node in &first.positions {
            if seen.insert(node) {
                if let Some(point) = points.get(node as usize) {
                    scene::draw_start_ring(&context, *point, radius, &tokens);
                }
            }
        }
    }
    let beat = app.beat;
    let actors = if beat.is_some() {
        acting(&app.frames, app.frame)
    } else {
        Vec::new()
    };
    let selected_node = match app.selected {
        Some(Selection::Node(node)) => Some(node),
        Some(Selection::Agent(agent)) => frame.positions.get(agent).map(|&n| n as usize),
        None => None,
    };
    // Communication, drawn for the look beat and for the selection.
    if matches!(model.comm.as_str(), "h-hop") && (beat == Some(1) || selected_node.is_some()) {
        let sources: Vec<usize> = if beat == Some(1) {
            actors.iter().map(|&(_, from, _)| from as usize).collect()
        } else {
            selected_node.into_iter().collect()
        };
        for source in sources.into_iter().take(8) {
            scene::draw_halo(
                &context,
                graph,
                &points,
                &scene::Look {
                    from: source,
                    hops: model.hops as usize,
                    frame,
                    model: &model,
                },
                radius,
                &tokens,
            );
        }
    }
    for (node, (point, &(weight, holder))) in points.iter().zip(&presence).enumerate() {
        let mis_fill = mis_fills.get(node).copied().flatten();
        context.set_fill_style_str(mis_fill.unwrap_or(&empty_fill));
        // A black node keeps a light edge, so it shows on a dark canvas.
        context.set_stroke_style_str(if mis_fill.is_some() {
            &tokens.text_2
        } else {
            &tokens.border_strong
        });
        context.set_line_width(2.0);
        context.begin_path();
        let _ = context.arc(point.0, point.1, radius, 0.0, std::f64::consts::TAU);
        context.fill();
        context.stroke();
        let Some(agent) = holder.filter(|_| weight > 0.0) else {
            continue;
        };
        context.set_global_alpha(weight);
        context.set_fill_style_str(mis_fill.unwrap_or(&tokens.accent_weak));
        // A node whose agent has settled gets the safe ring; otherwise the
        // ring is the colour of the agent standing there.
        let settled = frame.statuses.get(agent) == Some(&0)
            && frame.roles.get(agent).copied().unwrap_or(0) == 0
            && shown.is_none();
        let ring = if settled {
            tokens.safe.clone()
        } else {
            agent_color(agent)
        };
        context.set_stroke_style_str(&ring);
        context.set_line_width(2.0);
        context.begin_path();
        let _ = context.arc(point.0, point.1, radius + 1.0, 0.0, std::f64::consts::TAU);
        context.fill();
        context.stroke();
        context.set_global_alpha(1.0);
    }
    // Labelled nodes show their number; anonymous nodes show none.
    if model.node_ids == "labelled" && graph.node_count <= 200 {
        context.set_font(PORT_FONT);
        context.set_text_align("center");
        context.set_text_baseline("middle");
        context.set_fill_style_str(&tokens.text_3);
        for (node, point) in points.iter().enumerate() {
            let _ = context.fill_text(&node.to_string(), point.0, point.1 + radius + 9.0);
        }
    }
    // Whiteboards.
    if !frame.boards.is_empty() {
        let before = previous.map(|f| &f.boards);
        let few = graph.node_count <= 150;
        for (node, point) in points.iter().enumerate() {
            let state = frame.boards.get(node).copied().unwrap_or(0);
            if state == 0 && !few {
                continue;
            }
            let was = before
                .and_then(|boards| boards.get(node))
                .copied()
                .unwrap_or(0);
            scene::draw_whiteboard(
                &context,
                *point,
                radius,
                state,
                state != 0 && was == 0 && app.glide.is_some(),
                &tokens,
            );
        }
    }
    if !draw_individuals {
        draw_rooted_async_overlay(
            &context,
            frame,
            &points,
            radius,
            &moving,
            &app.document,
            &tokens,
        );
        return;
    }
    let agent_count = frame.positions.len();
    let target = ring_positions(&by_node, &points, radius, agent_count);
    let glide = glide.map(|(start, t)| (ring_positions(&start, &points, radius, agent_count), t));
    let agent_radius = (2.0_f64).max(radius * 0.58);
    let ids: &[i32] = app
        .result
        .as_ref()
        .map_or(&[][..], |result| result.visible_ids.as_slice());
    let mut at = vec![None; agent_count];
    for (node, bucket) in by_node.iter().enumerate() {
        if bucket.len() > MAX_FANNED {
            if let Some(point) = points.get(node) {
                scene::draw_count_badge(&context, *point, radius, bucket.len(), &tokens);
            }
        }
    }
    for (agent, to) in target.iter().enumerate() {
        let Some(to) = to else {
            continue;
        };
        let (x, y) = match &glide {
            Some((start, t)) => match start.get(agent).copied().flatten() {
                Some(from) => (from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t),
                None => *to,
            },
            None => *to,
        };
        at[agent] = Some((x, y));
        let crowded = by_node.iter().any(|bucket| {
            bucket.len() > MAX_FANNED && bucket.first() != Some(&agent) && bucket.contains(&agent)
        });
        if crowded {
            continue;
        }
        // An agent that is moving in this glide is the moving colour.
        let gliding = glide.as_ref().is_some_and(|(start, t)| {
            *t < 1.0
                && start
                    .get(agent)
                    .copied()
                    .flatten()
                    .is_some_and(|from| from != *to)
        });
        let fill = if gliding && frame.roles.get(agent).copied().unwrap_or(0) == 0 {
            tokens.moving.clone()
        } else {
            agent_color(agent)
        };
        context.set_fill_style_str(&fill);
        context.begin_path();
        let _ = context.arc(x, y, agent_radius, 0.0, std::f64::consts::TAU);
        context.fill();
        if graph.node_count <= 300 {
            context.set_stroke_style_str(&tokens.outline);
            context.set_line_width(1.0);
            context.stroke();
        }
        match frame.roles.get(agent) {
            Some(1) => scene::draw_cross(&context, (x, y), agent_radius, &tokens),
            Some(2) => scene::draw_double_outline(&context, (x, y), agent_radius, &tokens),
            _ => {}
        }
        if let Some(&(role, _, leader)) = shown.as_ref().and_then(|roles| roles.get(agent)) {
            context.set_stroke_style_str(tokens.group(leader));
            context.set_line_width(1.8);
            // A zombie is drawn dashed: it is following, not deciding.
            let _ = context.set_line_dash(&if role >= 4 {
                Array::of2(&2.0.into(), &2.0.into()).into()
            } else {
                Array::new().into()
            });
            context.begin_path();
            let _ = context.arc(x, y, agent_radius + 1.5, 0.0, std::f64::consts::TAU);
            context.stroke();
            let _ = context.set_line_dash(&Array::new());
        }
        if let Some(&id) = ids.get(agent).filter(|&&id| id >= 0) {
            if agent_count <= 40 {
                context.set_font(PORT_FONT);
                context.set_text_align("center");
                context.set_text_baseline("middle");
                scene::draw_label(
                    &context,
                    &id.to_string(),
                    (x, y - agent_radius - 6.0),
                    &tokens.text_2,
                    &tokens,
                );
            }
        }
    }
    // Face-to-face communication: the agents on one node, joined, in the look beat.
    if beat == Some(1) && model.comm == "local" {
        for bucket in &by_node {
            let members: Vec<(f64, f64)> = bucket.iter().filter_map(|&a| at[a]).collect();
            scene::draw_bracket(&context, &members, &tokens);
        }
    }
    // MIS: the settler that is scanning a neighbour stands out.
    if mis {
        for (agent, status) in frame.statuses.iter().enumerate() {
            // From an arbitrary start others are away too; ring the scanner.
            let scanning = !general
                || frame
                    .scan
                    .is_some_and(|(scanner, _)| scanner as usize == agent);
            if *status == 2 && scanning {
                if let Some(here) = at.get(agent).copied().flatten() {
                    scene::draw_actor(&context, here, agent_radius, &tokens);
                }
            }
        }
    }
    // The four beats of a turn: who acts, look, decide, move.
    if let Some(step) = beat {
        let one_way = model.directed() && scene::oriented(&graph.family);
        for &(agent, from, to) in &actors {
            let Some(here) = at[agent] else {
                continue;
            };
            match step {
                0 => scene::draw_actor(&context, here, agent_radius, &tokens),
                1 => scene::draw_actor(&context, here, agent_radius, &tokens),
                2 => {
                    if let (true, Some(target)) = (from != to, points.get(to as usize)) {
                        scene::draw_intent(
                            &context,
                            here,
                            *target,
                            port_to(graph, from, to, one_way),
                            &tokens,
                        );
                    }
                    scene::draw_actor(&context, here, agent_radius, &tokens);
                }
                _ => {}
            }
        }
    }
    // The selection.
    match app.selected {
        Some(Selection::Agent(agent)) => {
            if let Some(here) = at.get(agent).copied().flatten() {
                let node = frame.positions.get(agent).map_or(0, |&n| n as usize);
                let neighbours: Vec<(f64, f64)> = sorted_neighbors(graph)
                    .get(node)
                    .map(|list| {
                        list.iter()
                            .filter_map(|&n| points.get(n).copied())
                            .collect()
                    })
                    .unwrap_or_default();
                scene::draw_selection(&context, here, agent_radius + 4.0, &neighbours, &tokens);
            }
        }
        Some(Selection::Node(node)) => {
            if let Some(here) = points.get(node) {
                let neighbours: Vec<(f64, f64)> = sorted_neighbors(graph)
                    .get(node)
                    .map(|list| {
                        list.iter()
                            .filter_map(|&n| points.get(n).copied())
                            .collect()
                    })
                    .unwrap_or_default();
                scene::draw_selection(&context, *here, radius + 5.0, &neighbours, &tokens);
            }
        }
        None => {}
    }
    if election {
        draw_election_labels(&context, frame, &points, radius, &tokens);
    }
    if tree {
        bfs_view::draw_labels(&context, frame, &points, radius, &tokens);
    }
    if general {
        mis_general_view::draw_labels(&context, frame, &points, radius, &tokens);
    }
    draw_rooted_async_overlay(
        &context,
        frame,
        &points,
        radius,
        &moving,
        &app.document,
        &tokens,
    );
}

/// MIS: the walk's tree so far, each edge a thick line in the grey of a grey
/// node, under the nodes.
fn draw_mis_tree(
    context: &CanvasRenderingContext2d,
    frame: &Frame,
    points: &[(f64, f64)],
    tokens: &Theme,
) {
    if frame.tree_edges.is_empty() {
        return;
    }
    context.set_stroke_style_str(&tokens.mis_grey);
    context.set_line_width(3.0);
    context.begin_path();
    for &(parent, child) in &frame.tree_edges {
        if let (Some(from), Some(to)) = (points.get(parent as usize), points.get(child as usize)) {
            context.move_to(from.0, from.1);
            context.line_to(to.0, to.1);
        }
    }
    context.stroke();
}

/// Above this many nodes the per-node labels would overlap, so only the
/// leader's are drawn; hover for the rest.
const MAX_ELECTION_LABELS: usize = 60;

/// Leader election: each visit that met the agent at home, drawn as a thick
/// edge from the visitor's home to the node it visited.
fn draw_meetings(
    context: &CanvasRenderingContext2d,
    frame: &Frame,
    points: &[(f64, f64)],
    tokens: &Theme,
) {
    if frame.meetings.is_empty() {
        return;
    }
    context.set_stroke_style_str(&tokens.accent);
    context.set_line_width(3.5);
    context.begin_path();
    for &(visitor, host) in &frame.meetings {
        let from = frame
            .homes
            .get(visitor as usize)
            .and_then(|&home| usize::try_from(home).ok())
            .and_then(|home| points.get(home));
        let to = frame
            .positions
            .get(host as usize)
            .and_then(|&node| points.get(node as usize));
        if let (Some(a), Some(b)) = (from, to) {
            context.move_to(a.0, a.1);
            context.line_to(b.0, b.1);
        }
    }
    context.stroke();
}

/// Leader election: inside each node the current minimum of the agent whose
/// home it is, its ID above, and at the end a ring round the leader's home.
fn draw_election_labels(
    context: &CanvasRenderingContext2d,
    frame: &Frame,
    points: &[(f64, f64)],
    radius: f64,
    tokens: &Theme,
) {
    let text_color = tokens.text.as_str();
    let leader = frame
        .leaders
        .first()
        .and_then(|&leader| usize::try_from(leader).ok());
    if let Some(point) = leader
        .and_then(|leader| frame.homes.get(leader))
        .and_then(|&home| usize::try_from(home).ok())
        .and_then(|home| points.get(home))
    {
        context.set_stroke_style_str(&tokens.held);
        context.set_line_width(4.0);
        context.begin_path();
        let _ = context.arc(point.0, point.1, radius + 7.0, 0.0, std::f64::consts::TAU);
        context.stroke();
    }
    // On a crowded graph only the leader keeps its labels.
    let crowded = points.len() > MAX_ELECTION_LABELS;
    context.set_font(PORT_FONT);
    context.set_text_align("center");
    context.set_text_baseline("middle");
    for (agent, &home) in frame.homes.iter().enumerate() {
        if crowded && leader != Some(agent) {
            continue;
        }
        let Some(point) = usize::try_from(home).ok().and_then(|home| points.get(home)) else {
            continue;
        };
        let min = frame.minimums.get(agent).copied().unwrap_or(agent as i32);
        // An occupied node is filled dark; an agent away visiting leaves its
        // home empty, drawn in the page's own colours.
        let at_home = frame.positions.get(agent).map(|&node| node as i32) == Some(home);
        context.set_fill_style_str(if at_home {
            &tokens.text
        } else {
            &tokens.text_3
        });
        let _ = context.fill_text(&(min + 1).to_string(), point.0, point.1);
        let label = if leader == Some(agent) {
            format!("ID {} \u{2605} leader", agent + 1)
        } else {
            format!("ID {}", agent + 1)
        };
        context.set_fill_style_str(text_color);
        let _ = context.fill_text(&label, point.0, point.1 - radius - 18.0);
    }
}

/// Whether each agent passes the settled/unsettled/scout filters.
fn visible_agents(document: &Document, frame: &Frame) -> Vec<bool> {
    let show = [
        checked(document, "showSettled"),
        checked(document, "showUnsettled"),
        checked(document, "showScout"),
    ];
    (0..frame.positions.len())
        .map(
            |agent| match frame.statuses.get(agent).copied().unwrap_or(1) {
                0 => show[0],
                2 => show[2],
                _ => show[1],
            },
        )
        .collect()
}

/// The shown agents standing at each node; agents on an edge are left out.
fn visible_by_node(document: &Document, frame: &Frame, nodes: usize) -> Vec<Vec<usize>> {
    let visible = visible_agents(document, frame);
    let mut by_node = vec![Vec::new(); nodes];
    for (agent, node) in frame.positions.iter().enumerate() {
        let on_edge = frame.transit.get(agent).is_some_and(|&from| from >= 0);
        if visible[agent] && !on_edge {
            if let Some(bucket) = by_node.get_mut(*node as usize) {
                bucket.push(agent);
            }
        }
    }
    by_node
}

/// The shown agents on an edge, as `(agent, from, to)`.
fn in_transit(document: &Document, frame: &Frame) -> Vec<(usize, usize, usize)> {
    let visible = visible_agents(document, frame);
    frame
        .positions
        .iter()
        .enumerate()
        .filter_map(|(agent, &node)| {
            let from = frame.transit.get(agent).copied().unwrap_or(-1);
            (visible[agent] && from >= 0).then_some((agent, from as usize, node as usize))
        })
        .collect()
}

/// `RootedAsync`'s extra layer: a dashed ring on the home of every scout that
/// is away from it, a ring on the head while it probes, and each agent on an
/// edge drawn halfway along that edge.
fn draw_rooted_async_overlay(
    context: &CanvasRenderingContext2d,
    frame: &Frame,
    points: &[(f64, f64)],
    radius: f64,
    moving: &[(usize, usize, usize)],
    document: &Document,
    tokens: &Theme,
) {
    let dashed = Array::of2(&3.0.into(), &3.0.into());
    if checked(document, "showScout") {
        let _ = context.set_line_dash(&dashed);
        context.set_stroke_style_str(&tokens.held);
        context.set_line_width(1.5);
        for (agent, &home) in frame.homes.iter().enumerate() {
            let away = frame.statuses.get(agent) == Some(&2)
                && home >= 0
                && (frame.positions.get(agent) != Some(&(home as u32))
                    || frame.transit.get(agent).is_some_and(|&from| from >= 0));
            if let (true, Some(point)) = (away, points.get(home as usize)) {
                context.begin_path();
                let _ = context.arc(point.0, point.1, radius + 4.5, 0.0, std::f64::consts::TAU);
                context.stroke();
            }
        }
        let _ = context.set_line_dash(&Array::new());
    }
    if let Some(point) = frame
        .probes
        .first()
        .and_then(|p| points.get(p.head as usize))
    {
        context.set_stroke_style_str(&tokens.accent);
        context.set_line_width(2.5);
        context.begin_path();
        let _ = context.arc(point.0, point.1, radius + 8.0, 0.0, std::f64::consts::TAU);
        context.stroke();
    }
    for &(agent, from, to) in moving {
        let (Some(a), Some(b)) = (points.get(from), points.get(to)) else {
            continue;
        };
        let (x, y) = ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
        context.set_fill_style_str(
            tokens.status_fill(frame.statuses.get(agent).copied().unwrap_or(1)),
        );
        context.set_stroke_style_str(&tokens.outline);
        context.set_line_width(1.5);
        context.begin_path();
        let _ = context.arc(
            x,
            y,
            (2.5_f64).max(radius * 0.6),
            0.0,
            std::f64::consts::TAU,
        );
        context.fill();
        context.stroke();
    }
}

/// Device pixel ratio, guarded against the zero/NaN a detached window reports.
fn device_pixel_ratio() -> f64 {
    let ratio = web_sys::window().map_or(1.0, |window| window.device_pixel_ratio());
    if ratio.is_finite() && ratio > 0.0 {
        ratio
    } else {
        1.0
    }
}

/// Matches the backing store to the canvas box and rebuilds the cached layout
/// when that box changes.
///
/// The measurement has to come from the canvas itself. Sizing the backing store
/// from the wrapper measured the border box, which is two pixels larger in each
/// axis, so the browser rescaled the bitmap by `dpr * 1.003` rather than exactly
/// `dpr`. That destroys the 1:1 device-pixel mapping the ratio exists to give:
/// every frame is resampled, and content drifts toward the right and bottom
/// edges by roughly two pixels. `render` and `tooltip` both measure the canvas,
/// so it is the box all three have to agree on.
fn resize(state: &Rc<RefCell<AppState>>) {
    let mut app = state.borrow_mut();
    let rect = app.canvas.get_bounding_client_rect();
    let css_width = rect.width().max(1.0);
    let css_height = rect.height().max(1.0);
    let dpr = device_pixel_ratio();

    // Round rather than truncate: a fractional CSS box would otherwise lose up
    // to a whole device pixel and reintroduce the rescale this fixes.
    let width = ((css_width * dpr).round() as u32).max(1);
    let height = ((css_height * dpr).round() as u32).max(1);
    // Assigning either dimension clears the canvas, so only assign on a change.
    if app.canvas.width() != width {
        app.canvas.set_width(width);
    }
    if app.canvas.height() != height {
        app.canvas.set_height(height);
    }

    // Both a ResizeObserver and a window listener call this, so the same box
    // arrives twice for one visual change; rebuilding the layout each time
    // would rerun the spring solver for nothing.
    let node_count = app.graph.as_ref().map(|graph| graph.node_count);
    let stale = node_count.is_some_and(|count| app.layout.len() != count);
    if stale || app.layout_size != (css_width, css_height) {
        app.layout_size = (css_width, css_height);
        app.layout = app
            .graph
            .as_ref()
            .map(|graph| layout_for(graph, css_width, css_height))
            .unwrap_or_default();
    }
    drop(app);
    render(state);
}

fn reflected_value(data: &JsValue, name: &str) -> Result<JsValue, String> {
    Reflect::get(data, &JsValue::from_str(name))
        .map_err(|_| format!("worker result is missing {name}"))
}

fn reflected_u64(data: &JsValue, name: &str) -> Result<u64, String> {
    let value = reflected_value(data, name)?
        .as_f64()
        .ok_or_else(|| format!("worker result {name} is not numeric"))?;
    if !value.is_finite() || value < 0.0 || value.fract() != 0.0 || value > u64::MAX as f64 {
        return Err(format!(
            "worker result {name} is outside the supported range"
        ));
    }
    Ok(value as u64)
}

fn result_from_message(data: &JsValue) -> Result<ResultData, String> {
    let positions = reflected_value(data, "positions")?;
    let statuses = reflected_value(data, "statuses")?;
    let homes = reflected_value(data, "homes")?;
    let render_bytes = reflected_value(data, "renderBytes")?;
    if !positions.is_instance_of::<Uint32Array>()
        || !statuses.is_instance_of::<Uint8Array>()
        || !homes.is_instance_of::<Int32Array>()
        || !render_bytes.is_instance_of::<Uint8Array>()
    {
        return Err("worker result contains invalid typed arrays".to_owned());
    }
    Ok(ResultData {
        positions: Uint32Array::new(&positions).to_vec(),
        statuses: Uint8Array::new(&statuses).to_vec(),
        homes: Int32Array::new(&homes).to_vec(),
        termination_code: u8::try_from(reflected_u64(data, "terminationCode")?)
            .map_err(|_| "worker termination code is invalid".to_owned())?,
        rounds: reflected_u64(data, "rounds")?,
        moves: reflected_u64(data, "moves")?,
        probes: reflected_u64(data, "probes")?,
        render_record_count: u32::try_from(reflected_u64(data, "renderRecordCount")?)
            .map_err(|_| "worker render record count is invalid".to_owned())?,
        render_truncated: reflected_value(data, "renderTruncated")?
            .as_bool()
            .ok_or_else(|| "worker render truncation flag is invalid".to_owned())?,
        render_bytes: Uint8Array::new(&render_bytes).to_vec(),
        group_bytes: reflected_value(data, "groupBytes")
            .ok()
            .filter(|bytes| bytes.is_instance_of::<Uint8Array>())
            .map(|bytes| Uint8Array::new(&bytes).to_vec())
            .unwrap_or_default(),
        outputs: reflected_value(data, "outputs")
            .ok()
            .filter(|values| values.is_instance_of::<Int32Array>())
            .map(|values| Int32Array::new(&values).to_vec())
            .unwrap_or_default(),
        rendezvous: rendezvous_from_message(data),
        visible_ids: Vec::new(),
        walk_frames: Vec::new(),
    })
    .map(|mut result| {
        walk_from_message(data, &mut result);
        result
    })
}

/// The frames of a `random_walk` result: the engine reports them per round, in
/// dense arrays, instead of a trace to decode.
fn walk_from_message(data: &JsValue, result: &mut ResultData) {
    let Ok(walk) = Reflect::get(data, &"walk".into()) else {
        return;
    };
    if !walk.is_object() {
        return;
    }
    let number = |name: &str| {
        Reflect::get(&walk, &name.into())
            .ok()
            .and_then(|value| value.as_f64())
            .map_or(0, |value| value as usize)
    };
    let (frames, agents, nodes, edges) = (
        number("frames"),
        number("agents"),
        number("nodes"),
        number("edges"),
    );
    let array = |name: &str| Reflect::get(&walk, &name.into()).unwrap_or(JsValue::UNDEFINED);
    let positions = Uint32Array::new(&array("positions")).to_vec();
    let statuses = Uint8Array::new(&array("statuses")).to_vec();
    let roles = Uint8Array::new(&array("roles")).to_vec();
    let boards = Uint8Array::new(&array("boards")).to_vec();
    let present = Uint8Array::new(&array("present")).to_vec();
    let rounds_at = Uint32Array::new(&array("roundsAt")).to_vec();
    result.visible_ids = Int32Array::new(&array("visibleIds")).to_vec();
    result.walk_frames = (0..frames)
        .filter(|&f| positions.len() >= (f + 1) * agents)
        .map(|f| {
            let slice = |all: &[u8], width: usize| -> Vec<u8> {
                if width == 0 || all.len() < (f + 1) * width {
                    Vec::new()
                } else {
                    all[f * width..(f + 1) * width].to_vec()
                }
            };
            let role_slice = slice(&roles, agents);
            Frame {
                step: u64::from(rounds_at.get(f).copied().unwrap_or(0)),
                positions: positions[f * agents..(f + 1) * agents].to_vec(),
                statuses: slice(&statuses, agents),
                homes: vec![-1; agents],
                // Without a fault every agent is honest: keep the frame small.
                roles: if role_slice.iter().all(|&r| r == 0) {
                    Vec::new()
                } else {
                    role_slice
                },
                boards: slice(&boards, nodes),
                present: slice(&present, edges),
                ..Frame::default()
            }
        })
        .collect();
}

/// The rendezvous fields of a worker result, present when the engine ran
/// rendezvous (its block length is then at least 2).
fn rendezvous_from_message(data: &JsValue) -> Option<RendezvousData> {
    let number = |name: &str| {
        Reflect::get(data, &name.into())
            .ok()
            .and_then(|value| value.as_f64())
    };
    let block_len = number("blockLen").filter(|&value| value > 0.0)?;
    Some(RendezvousData {
        meeting_node: number("meetingNode").map_or(-1, |value| value as i32),
        meeting_round: number("meetingRound").map_or(0, |value| value as u64),
        block_len: block_len as u64,
        round_bound: number("roundBound").map_or(0, |value| value as u64),
        memory_bits: number("memoryBits").map_or(0, |value| value as u64),
    })
}

fn termination(code: u8) -> &'static str {
    [
        "completed",
        "round limit reached",
        "cancelled",
        "invalid / invariant failure",
    ]
    .get(code as usize)
    .copied()
    .unwrap_or("unknown termination")
}

fn accept_result(state: &Rc<RefCell<AppState>>, result: ResultData) {
    let mut app = state.borrow_mut();
    let starts = app.starts.clone();
    let (mut frames, understood) = if result.walk_frames.is_empty() {
        let algorithm = app
            .config
            .as_ref()
            .map_or("", |config| config.algorithm.as_str());
        read_trace(&result.render_bytes, &starts, &result, algorithm)
    } else {
        (result.walk_frames.clone(), true)
    };
    if let (Some(graph), Some(last)) = (app.graph.as_ref(), frames.last_mut()) {
        if bfs_view::has_tree_outputs(&result.outputs, result.positions.len()) {
            let (depths, parents) =
                bfs_view::tree_from_outputs(&result.outputs, &result.homes, graph);
            last.depths = depths;
            last.parents = parents;
        }
    }
    app.frames = frames;
    app.selected = None;
    app.groups = general::Groups::decode(&result.group_bytes);
    app.frame = 0;
    app.result = Some(result.clone());
    refresh_notes(&mut app);
    let config = app.config.clone();
    set_text(&app.document, "rounds", &result.rounds.to_string());
    let unit = config
        .as_ref()
        .map_or("rounds", |c| time_unit(&c.algorithm));
    set_text(&app.document, "roundsUnit", unit);
    set_text(&app.document, "moves", &result.moves.to_string());
    set_text(&app.document, "probes", &result.probes.to_string());
    set_text(
        &app.document,
        "recordCount",
        &format!(
            "{}{}",
            result.render_record_count,
            if result.render_truncated { "+" } else { "" }
        ),
    );
    let _ = element::<Element>(&app.document, "emptyState")
        .class_list()
        .add_1("hidden");
    let election = config
        .as_ref()
        .is_some_and(|c| c.algorithm == "leader_election");
    let mis = config.as_ref().is_some_and(|c| c.algorithm == "mis");
    let mis_general = config
        .as_ref()
        .is_some_and(|c| c.algorithm == mis_general_view::KEY);
    let tree = config
        .as_ref()
        .is_some_and(|c| bfs_view::is_bfs(&c.algorithm));
    if let Some(c) = config {
        let elected = if election {
            elected_leader(&result.outputs)
                .map(|leader| format!(" · leader ID {}", leader + 1))
                .unwrap_or_default()
        } else if bfs_view::has_tree_outputs(&result.outputs, result.positions.len()) {
            let height = result.outputs.chunks_exact(3).map(|entry| entry[0]).max();
            height
                .map(|height| format!(" · tree depth {height}"))
                .unwrap_or_default()
        } else {
            String::new()
        };
        set_text(
            &app.document,
            "runTitle",
            &format!(
                "{} · {} · {}{elected}",
                algorithm_label(&c.algorithm),
                c.family,
                termination(result.termination_code)
            ),
        );
    }
    set_timeline(&app);
    set_disabled(&element::<HtmlElement>(&app.document, "export"), false);
    if let (true, Some(data)) = (understood, result.rendezvous) {
        let outcome = if data.meeting_node >= 0 {
            format!(
                "Met on node {} in round {} (limit {}).",
                data.meeting_node, data.meeting_round, data.round_bound
            )
        } else {
            format!(
                "Stopped after {} rounds without meeting; raise the round limit (the task's limit is {}).",
                result.rounds, data.round_bound
            )
        };
        say(&app.document, &outcome, "");
    } else if understood {
        let mut message = format!(
            "Completed with {} playback frames{}.",
            app.frames.len(),
            if result.render_truncated {
                " (trace bounded)"
            } else {
                ""
            }
        );
        if election {
            message.push(' ');
            message.push_str(&election_summary(&result.outputs, &result.homes));
        }
        if mis {
            message.push(' ');
            message.push_str(&mis_summary(&result.outputs));
        }
        if mis_general {
            message.push(' ');
            message.push_str(&mis_general_view::summary(&result.outputs));
        }
        if tree {
            message.push(' ');
            message.push_str(&bfs_view::summary(&result.outputs, result.positions.len()));
        }
        say(&app.document, &message, "");
    } else {
        say(&app.document, STALE_PAGE, "error");
    }
    let autoplay = std::mem::take(&mut app.autoplay);
    drop(app);
    resize(state);
    emit_state(state);
    if autoplay {
        toggle_play(state);
    }
}

/// Algorithms the comparison runs, RootedDisp first so its row loads first.
const COMPARED: [&str; 6] = [
    "rooted",
    "rooted_async",
    "drop",
    "help",
    "p1tree",
    "general",
];

/// Sends one job to the worker: `"run"` for the configured algorithm, or
/// `"compare"` for every algorithm in `algorithms` on the same inputs.
fn post_run(
    worker: &Worker,
    kind: &str,
    algorithms: &[&str],
    config: &Config,
    graph: &Graph,
    starts: &[u32],
) -> Result<(), JsValue> {
    let message = Object::new();
    Reflect::set(&message, &"type".into(), &kind.into())?;
    let names = Array::new();
    for name in algorithms {
        names.push(&JsValue::from_str(name));
    }
    Reflect::set(&message, &"algorithms".into(), &names)?;
    Reflect::set(
        &message,
        &"algorithm".into(),
        &config.algorithm.clone().into(),
    )?;
    Reflect::set(
        &message,
        &"traceMode".into(),
        &config.trace_mode.clone().into(),
    )?;
    Reflect::set(
        &message,
        &"nodeCount".into(),
        &(graph.node_count as u32).into(),
    )?;
    Reflect::set(
        &message,
        &"edges".into(),
        &Uint32Array::from(graph.edges.as_slice()),
    )?;
    Reflect::set(&message, &"starts".into(), &Uint32Array::from(starts))?;
    Reflect::set(
        &message,
        &"roundLimit".into(),
        &(config.round_limit as f64).into(),
    )?;
    Reflect::set(
        &message,
        &"maxTraceRecords".into(),
        &(config.max_trace_records as u32).into(),
    )?;
    Reflect::set(
        &message,
        &"sampleEvery".into(),
        &(config.sample_every as u32).into(),
    )?;
    // Seeds RootedAsync's asynchronous order; other algorithms ignore it.
    Reflect::set(&message, &"scheduleSeed".into(), &config.seed.into())?;
    if !config.labels.is_empty() {
        Reflect::set(
            &message,
            &"labels".into(),
            &Uint32Array::from(config.labels.as_slice()),
        )?;
    }
    if uses_model(&config.algorithm) {
        let model = &config.model;
        let code = |text: &str, words: &[&str]| words.iter().position(|w| *w == text).unwrap_or(0);
        let object = Object::new();
        let put = |name: &str, value: JsValue| Reflect::set(&object, &name.into(), &value);
        put("directed", model.directed().into())?;
        put("oriented", scene::oriented(&config.family).into())?;
        put(
            "dynamics",
            code(&model.dynamics, &["static", "1-interval", "periodic"]).into(),
        )?;
        put("period", model.period.into())?;
        put(
            "faults",
            code(
                &model.faults,
                &["none", "crash", "weak-byzantine", "strong-byzantine"],
            )
            .into(),
        )?;
        put("faultCount", model.fault_count.into())?;
        put(
            "comm",
            code(&model.comm, &["none", "local", "h-hop", "global"]).into(),
        )?;
        put("hops", model.hops.into())?;
        put("whiteboard", model.whiteboard.into())?;
        put(
            "agentIds",
            code(&model.agent_ids, &["unique", "homonymous", "anonymous"]).into(),
        )?;
        put(
            "nodeIds",
            code(&model.node_ids, &["anonymous", "labelled"]).into(),
        )?;
        put("crowded", model.crowded.into())?;
        Reflect::set(&message, &"model".into(), &object)?;
    }
    worker.post_message(&message)
}

fn create_worker(state: &Rc<RefCell<AppState>>) {
    let old = state.borrow_mut().worker.take();
    if let Some(worker) = old {
        worker.terminate();
    }
    let worker_url = format!("./worker.js?session={:.0}", js_sys::Date::now());
    let worker = match Worker::new(&worker_url) {
        Ok(w) => w,
        Err(_) => {
            let app = state.borrow();
            set_text(
                &app.document,
                "engineState",
                "The simulator stopped unexpectedly.",
            );
            say(
                &app.document,
                "The simulator failed to start. Try reloading the page.",
                "error",
            );
            return;
        }
    };
    let ready_state = Rc::clone(state);
    let onmessage = Closure::<dyn FnMut(MessageEvent)>::new(move |event: MessageEvent| {
        let data = event.data();
        let typ = Reflect::get(&data, &"type".into())
            .ok()
            .and_then(|v| v.as_string())
            .unwrap_or_default();
        let app = ready_state.borrow();
        if typ == "ready" {
            // The worker fetches the newest engine on every run, but this page
            // keeps the code it loaded with. After a deploy the two disagree on
            // the trace format, so refuse the run rather than mis-play it.
            let page_build = Reflect::get(&js_sys::global(), &"ccmBuildId".into())
                .ok()
                .and_then(|v| v.as_string())
                .unwrap_or_default();
            let engine_build = Reflect::get(&data, &"buildId".into())
                .ok()
                .and_then(|v| v.as_string())
                .unwrap_or_default();
            if !page_build.is_empty() && !engine_build.is_empty() && page_build != engine_build {
                set_class(&app.document, "engineState", "engine-state error");
                set_text(&app.document, "engineState", "Reload needed");
                say(&app.document, STALE_PAGE, "error");
                drop(app);
                if let Some(worker) = ready_state.borrow_mut().worker.take() {
                    worker.terminate();
                }
                ready_state.borrow_mut().compare_seed = None;
                set_busy(&ready_state, false);
                return;
            }
            set_text(&app.document, "engineState", "Ready");
            set_class(&app.document, "engineState", "engine-state ready");
        } else if typ == "progress" {
            let message = Reflect::get(&data, &"message".into())
                .ok()
                .and_then(|v| v.as_string())
                .unwrap_or_else(|| "Running…".into());
            say(&app.document, &message, "busy");
        } else if typ == "error" {
            let message = Reflect::get(&data, &"message".into())
                .ok()
                .and_then(|v| v.as_string())
                .unwrap_or_else(|| "The simulator stopped unexpectedly.".into());
            set_class(&app.document, "engineState", "engine-state error");
            say(&app.document, &message, "error");
            drop(app);
            // A failed run leaves nothing to show. A failed schedule sweep
            // does not touch the run on screen, so it stays.
            let phase = Reflect::get(&data, &"phase".into())
                .ok()
                .and_then(|v| v.as_string());
            if phase.as_deref() == Some("run") {
                clear_view(&ready_state);
            }
            set_busy(&ready_state, false);
        } else if typ == "sweep-result" {
            let seed = app.compare_seed.unwrap_or(0);
            let results = Reflect::get(&data, &"results".into()).unwrap_or(JsValue::NULL);
            show_schedule_comparison(&app.document, seed, &results);
            drop(app);
            ready_state.borrow_mut().compare_seed = None;
            set_busy(&ready_state, false);
        } else if typ == "result" {
            let result = Reflect::get(&data, &"result".into())
                .map_err(|_| "worker response did not contain a result".to_owned())
                .and_then(|value| result_from_message(&value));
            drop(app);
            match result {
                Ok(result) => {
                    accept_result(&ready_state, result);
                    set_busy(&ready_state, false);
                }
                Err(message) => {
                    let app = ready_state.borrow();
                    say(&app.document, &message, "error");
                    drop(app);
                    set_busy(&ready_state, false);
                }
            }
        } else if typ == "compare-result" {
            drop(app);
            match comparison_from_message(&data) {
                Ok(rows) => accept_comparison(&ready_state, rows),
                Err(message) => say(&ready_state.borrow().document, &message, "error"),
            }
            set_busy(&ready_state, false);
        }
    });
    worker.set_onmessage(Some(onmessage.as_ref().unchecked_ref()));
    onmessage.forget();
    let error_state = Rc::clone(state);
    let onerror = Closure::<dyn FnMut(Event)>::new(move |_| {
        let app = error_state.borrow();
        set_class(&app.document, "engineState", "engine-state error");
        say(
            &app.document,
            "The simulator failed to start. Try reloading the page.",
            "error",
        );
        drop(app);
        set_busy(&error_state, false);
    });
    worker.set_onerror(Some(onerror.as_ref().unchecked_ref()));
    onerror.forget();
    state.borrow_mut().worker = Some(worker);
}

fn run(state: &Rc<RefCell<AppState>>) {
    let Some((config, graph, starts)) = prepare(state, false) else {
        return;
    };
    let document = state.borrow().document.clone();
    set_text(
        &document,
        "runTitle",
        &format!("{} · {}", algorithm_label(&config.algorithm), config.family),
    );
    start_job(state, "run", &[], &config, &graph, &starts);
}

/// Runs every algorithm in [`COMPARED`] on one graph, one set of port labels
/// and one seed, with every agent on node 0: the rooted start P1Tree and
/// RootedDisp require, so all four answer the same question.
fn compare(state: &Rc<RefCell<AppState>>) {
    let Some((config, graph, starts)) = prepare(state, true) else {
        return;
    };
    let document = state.borrow().document.clone();
    set_text(
        &document,
        "runTitle",
        &format!("Comparing algorithms · {}", config.family),
    );
    start_job(state, "compare", &COMPARED, &config, &graph, &starts);
}

/// The comparison preset: the 9-node star of the RootedDisp worked example,
/// nine agents at the hub, full trace, then [`compare`].
fn compare_preset(state: &Rc<RefCell<AppState>>) {
    {
        let app = state.borrow();
        let document = &app.document;
        set_value(document, "algorithm", "rooted");
        set_value(document, "family", "star");
        set_value(document, "placement", "rooted");
        set_value(document, "traceMode", "full");
        set_value(document, "nodes", "9");
        set_value(document, "agents", "9");
    }
    compare(state);
}

fn start_job(
    state: &Rc<RefCell<AppState>>,
    kind: &str,
    algorithms: &[&str],
    config: &Config,
    graph: &Graph,
    starts: &[u32],
) {
    let document = state.borrow().document.clone();
    set_busy(state, true);
    say(&document, "Preparing the graph…", "busy");
    create_worker(state);
    let worker = state.borrow().worker.clone();
    if let Some(worker) = worker {
        if post_run(&worker, kind, algorithms, config, graph, starts).is_err() {
            say(&document, "Unable to start the simulator.", "error");
            set_busy(state, false);
        }
    }
}

/// Reads and checks the controls, builds the graph and starting placement,
/// and resets the view for a new execution. `rooted` puts every agent on
/// node 0 whatever the placement control says, and sets the control to match.
fn prepare(state: &Rc<RefCell<AppState>>, rooted: bool) -> Option<(Config, Graph, Vec<u32>)> {
    let document = state.borrow().document.clone();
    if rooted {
        set_value(&document, "placement", "rooted");
    }
    let mut config = read_config(&document);
    let crowded_ok = config.algorithm == "random_walk" && config.model.crowded;
    if config.agent_count > config.node_count && !crowded_ok {
        say(
            &document,
            "Agents cannot exceed nodes. Turn on \u{201c}More agents than nodes\u{201d} with Random walk dispersion to try it.",
            "error",
        );
        clear_view(state);
        return None;
    }
    if config.family == "hypercube" && !config.node_count.is_power_of_two() {
        say(
            &document,
            "A hypercube needs a power of two nodes: 2, 4, 8, 16, 32\u{2026}",
            "error",
        );
        clear_view(state);
        return None;
    }
    if config.family == "bipartite" && config.node_count < 2 {
        say(
            &document,
            "A bipartite graph needs at least 2 nodes.",
            "error",
        );
        clear_view(state);
        return None;
    }
    if config.family == "bipartite" && config.bipartite_left >= config.node_count {
        say(
            &document,
            "The left side of a bipartite graph needs at least 1 node and must leave at least 1 \
             for the right. Set it to 0 to split the nodes evenly.",
            "error",
        );
        clear_view(state);
        return None;
    }
    if config.family == "balanced_tree"
        && !is_perfect_tree_size(config.node_count, config.tree_branching.max(2))
    {
        say(
            &document,
            &format!(
                "A perfect balanced tree with branching {} needs 1 + {b} + {b}\u{b2} + \u{2026} nodes: 1, {}\u{2026} Choose one of those, or the Tree family for any size.",
                config.tree_branching.max(2),
                perfect_tree_sizes(config.tree_branching.max(2)),
                b = config.tree_branching.max(2),
            ),
            "error",
        );
        clear_view(state);
        return None;
    }
    // Before any edge is built on this thread: a dense family on many nodes
    // is refused, not attempted.
    let edges = edge_bound(&config.family, config.node_count, config.bipartite_left);
    if edges > MAX_BROWSER_EDGES {
        say(
            &document,
            &format!(
                "A {} graph on {} nodes has {} edges; this page draws at most {}. Use fewer nodes.",
                config.family.replace('_', " "),
                config.node_count,
                edges,
                MAX_BROWSER_EDGES
            ),
            "error",
        );
        clear_view(state);
        return None;
    }
    if config.algorithm == "fault_tolerant" && !checked_setting("roundLimitChosen") {
        // Crash-tolerant DFS walks each edge at most twice in each of at most
        // f + 2 epochs.
        let rounds = (config.model.fault_count as u64 + 2)
            .saturating_mul(2 * edges as u64 + config.node_count as u64 + 4)
            + 16;
        let needed = rounds.min(1_000_000);
        if config.round_limit < needed {
            config.round_limit = needed;
            set_value(&document, "roundLimit", &needed.to_string());
        }
    }
    if config.algorithm == "dynamic" && !checked_setting("roundLimitChosen") {
        // One node is occupied per round: at most k - 1 rounds.
        let needed = (config.agent_count as u64 + 8).min(1_000_000);
        if config.round_limit < needed {
            config.round_limit = needed;
            set_value(&document, "roundLimit", &needed.to_string());
        }
    }
    if config.algorithm == "random_walk" && !checked_setting("roundLimitChosen") {
        // No limit was asked for, so pick one that fits: random walks need
        // about the graph's cover time, and a lower default would only cut
        // the run short. A limit the user or a link chose is theirs and is
        // used as given, even when it ends the run early.
        let nodes = config.node_count as u64;
        let needed = (64 * nodes * nodes + 1000).min(1_000_000);
        if config.round_limit < needed {
            config.round_limit = needed;
            set_value(&document, "roundLimit", &needed.to_string());
        }
    }
    if config.algorithm == "rendezvous" {
        if let Err(message) = rendezvous_view::parse_labels(&value(&document, "labels")) {
            say(&document, &message, "error");
            return None;
        }
        if !rendezvous_view::is_tree_family(&config.family) {
            say(
                &document,
                "Rendezvous runs on trees: choose Path, Star, Tree, Perfect balanced tree or Random tree.",
                "error",
            );
            return None;
        }
        if config.node_count < 2 {
            say(
                &document,
                "Rendezvous needs at least 2 nodes, one per agent.",
                "error",
            );
            return None;
        }
        // The agents are certain to meet by the task's exact limit, so a lower
        // limit would only cut the run short.
        let bound = rendezvous_view::round_bound(config.node_count, &config.labels);
        if config.round_limit < bound {
            config.round_limit = bound;
            set_value(&document, "roundLimit", &bound.to_string());
        }
    }
    if needs_rooted_start(&select_value(&document, "algorithm")) && config.placement != "rooted" {
        say(&document, "Help by Scouts, P1Tree, RootedDisp and RootedAsync need every agent to start at node 0. Choose \u{201c}Rooted at node 0\u{201d}.", "error");
        clear_view(state);
        return None;
    }
    let election = config.algorithm == "leader_election";
    if election {
        if !matches!(config.placement.as_str(), "dispersed" | "rooted") {
            say(&document, "Leader election starts with one agent per node. Choose \u{201c}One agent per node\u{201d}, or \u{201c}Rooted at node 0\u{201d} to disperse with RootedDisp first.", "error");
            return None;
        }
        // n agents on n nodes, whatever the agent box says.
        config.agent_count = config.node_count;
        set_value(&document, "agents", &config.node_count.to_string());
    }
    if bfs_view::is_bfs(&config.algorithm) {
        if config.placement != "dispersed" {
            say(&document, "The BFS tree starts with one agent per node. Choose \u{201c}One agent per node\u{201d}.", "error");
            clear_view(state);
            return None;
        }
        // n agents on n nodes, whatever the agent box says.
        config.agent_count = config.node_count;
        set_value(&document, "agents", &config.node_count.to_string());
    }
    if config.family == "complete" && config.node_count > 500 {
        say(
            &document,
            "Complete graphs are limited to 500 nodes here.",
            "error",
        );
        clear_view(state);
        return None;
    }
    if config.node_count > 1000 && config.trace_mode == "full" {
        config.trace_mode = "bounded".into();
        config.max_trace_records = config.max_trace_records.min(256);
        config.sample_every = config.sample_every.max(10);
        set_value(&document, "traceMode", "bounded");
        say(
            &document,
            "Large visualization: switched to a bounded sampled trace.",
            "busy",
        );
    }
    let (graph, mut starts) = prepared_input(&config);
    if config.placement == "uniform" {
        let distinct = number(&document, "startNodes", 3, 1, config.node_count);
        starts = general::uniform_starts(
            config.node_count,
            config.agent_count,
            distinct,
            u64::from(config.seed),
        );
    }
    if config.placement == "click" {
        let picked: Vec<u32> = state
            .borrow()
            .starts
            .iter()
            .copied()
            .filter(|node| (*node as usize) < config.node_count)
            .collect();
        if picked.is_empty() {
            say(
                &document,
                "Click nodes on the graph to place agents.",
                "error",
            );
            return None;
        }
        config.agent_count = picked.len();
        set_value(&document, "agents", &picked.len().to_string());
        starts = picked;
    }
    let scattered = starts.windows(2).any(|pair| pair[0] != pair[1]);
    let rooted_only =
        needs_rooted_start(&config.algorithm) || config.algorithm == "rooted_async_random";
    if scattered && rooted_only {
        say(
            &document,
            &format!(
                "{} needs every agent on one node. Choose “Rooted at node 0”, or GeneralDisp for scattered starts.",
                algorithm_label(&config.algorithm)
            ),
            "error",
        );
        clear_view(state);
        return None;
    }
    if config.algorithm == "general" {
        config.round_limit = config
            .round_limit
            .max(general::round_limit(config.agent_count));
    }
    if config.algorithm == "mis" && !checked_setting("roundLimitChosen") {
        // The walk and the scans take at most this many rounds from node 0,
        // so a lower default would only cut the run short. A limit the user
        // or a link chose is theirs and is used as given.
        let bound = mis_round_bound(&graph, 0).min(1_000_000);
        if config.round_limit < bound {
            config.round_limit = bound;
            set_value(&document, "roundLimit", &bound.to_string());
        }
    }
    if config.algorithm == mis_general_view::KEY && !checked_setting("roundLimitChosen") {
        // The bound of the whole run; a limit the user or a link chose is used
        // as given.
        let bound = mis_general_view::round_bound(&graph, &starts).min(1_000_000);
        if config.round_limit < bound {
            config.round_limit = bound;
            set_value(&document, "roundLimit", &bound.to_string());
        }
    }
    if election {
        // The schedule's length is fixed by n and Δ; a smaller limit could
        // only cut the election short. RootedDisp gets its usual 40 (k + 1).
        let schedule = ElectionSchedule::new(config.node_count, graph_max_degree(&graph), 0);
        let dispersal = if config.placement == "rooted" {
            40 * (config.agent_count as u64 + 1)
        } else {
            0
        };
        config.round_limit = config.round_limit.max(schedule.length() + dispersal);
    }
    if bfs_view::is_bfs(&config.algorithm) {
        // A run takes (ecc + 1) · 2Δ rounds and ecc ≤ n − 1, so n · 2Δ always
        // fits; with leader election first, its fixed schedule as well.
        let max_degree = graph_max_degree(&graph);
        let mut bound = 2 * max_degree as u64 * config.node_count as u64;
        if config.algorithm == "leader_election_bfs" {
            bound += ElectionSchedule::new(config.node_count, max_degree, 0).length();
        }
        config.round_limit = config.round_limit.max(bound);
    }
    {
        let mut app = state.borrow_mut();
        app.config = Some(config.clone());
        app.graph = Some(graph.clone());
        app.starts = starts.clone();
        forget_run(&mut app);
    }
    Some((config, graph, starts))
}

/// Drops the loaded execution: its result, frames, GeneralDisp groups, notes,
/// comparison rows, any glide in progress and the cached layout. The graph,
/// starts and config are the caller's to replace.
fn forget_run(app: &mut AppState) {
    app.result = None;
    app.groups = None;
    app.frames.clear();
    app.frame = 0;
    app.glide = None;
    app.notes.clear();
    app.comparison.clear();
    app.compare_selected = None;
    app.selected = None;
    app.beat = None;
    app.layout.clear();
    app.layout_size = (0.0, 0.0);
    set_disabled(&element::<HtmlElement>(&app.document, "export"), true);
    let _ = element::<Element>(&app.document, "comparePanel")
        .class_list()
        .add_1("hidden");
}

/// Puts the live view back to how it looks before the first run: no graph, no
/// metrics, the empty-state card. A run that is refused or fails calls this,
/// so the last run is never left on screen next to the error.
fn clear_view(state: &Rc<RefCell<AppState>>) {
    {
        let mut app = state.borrow_mut();
        if let Some(timer) = app.timer.take() {
            if let Some(window) = web_sys::window() {
                window.clear_interval_with_handle(timer);
            }
        }
        forget_run(&mut app);
        app.config = None;
        app.graph = None;
        app.starts.clear();
        for id in ["rounds", "moves", "probes", "recordCount"] {
            set_text(&app.document, id, "\u{2014}");
        }
        set_text(&app.document, "roundsUnit", "rounds");
        set_text(&app.document, "runTitle", "Ready to simulate");
        let _ = element::<Element>(&app.document, "emptyState")
            .class_list()
            .remove_1("hidden");
        set_timeline(&app);
    }
    render(state);
    emit_state(state);
    emit_selection(state);
}

/// One row of a comparison: the algorithm's UI value and its result, or the
/// error the worker reported for it.
type ComparisonRow = (String, Result<ResultData, String>);

fn comparison_from_message(data: &JsValue) -> Result<Vec<ComparisonRow>, String> {
    let rows = Reflect::get(data, &"results".into())
        .ok()
        .and_then(|value| value.dyn_into::<Array>().ok())
        .ok_or_else(|| "worker comparison did not contain results".to_owned())?;
    rows.iter()
        .map(|row| {
            let algorithm = reflected_value(&row, "algorithm")?
                .as_string()
                .ok_or_else(|| "worker comparison row has no algorithm".to_owned())?;
            let result = match reflected_value(&row, "result") {
                Ok(value) if !value.is_undefined() => result_from_message(&value),
                _ => Err(reflected_value(&row, "error")?
                    .as_string()
                    .unwrap_or_else(|| "failed".to_owned())),
            };
            Ok((algorithm, result))
        })
        .collect()
}

fn escape_html(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Draws the comparison table, marking the row whose playback is loaded.
fn render_comparison(app: &AppState) {
    let mut html = String::from(
        "<table><thead><tr><th>Algorithm</th><th>Result</th><th>Rounds</th>\
         <th>Moves</th><th>Probes</th><th></th></tr></thead><tbody>",
    );
    for (index, (algorithm, result)) in app.comparison.iter().enumerate() {
        let selected = if app.compare_selected == Some(index) {
            " class=\"selected\""
        } else {
            ""
        };
        html.push_str(&format!(
            "<tr{selected}><th>{}</th>",
            escape_html(algorithm_label(algorithm))
        ));
        match result {
            Ok(result) => html.push_str(&format!(
                "<td{}>{}</td><td>{}</td><td>{}</td><td>{}</td>\
                 <td><button type=\"button\" class=\"row-play\" data-compare=\"{index}\">Play</button></td></tr>",
                if result.termination_code == 0 { "" } else { " class=\"capped\"" },
                termination(result.termination_code),
                result.rounds,
                result.moves,
                result.probes,
            )),
            Err(message) => html.push_str(&format!(
                "<td class=\"capped\" colspan=\"5\">{}</td></tr>",
                escape_html(message)
            )),
        }
    }
    html.push_str("</tbody></table>");
    element::<Element>(&app.document, "compareTable").set_inner_html(&html);
    let _ = element::<Element>(&app.document, "comparePanel")
        .class_list()
        .remove_1("hidden");
}

/// Loads the playback of comparison row `index` into the main view.
fn show_comparison(state: &Rc<RefCell<AppState>>, index: usize) {
    let (algorithm, result) = {
        let app = state.borrow();
        match app.comparison.get(index) {
            Some((algorithm, Ok(result))) => (algorithm.clone(), result.clone()),
            _ => return,
        }
    };
    {
        let mut app = state.borrow_mut();
        app.compare_selected = Some(index);
        app.groups = None;
        if let Some(config) = app.config.as_mut() {
            config.algorithm.clone_from(&algorithm);
        }
        set_value(&app.document, "algorithm", &algorithm);
        render_comparison(&app);
    }
    accept_result(state, result);
}

fn accept_comparison(state: &Rc<RefCell<AppState>>, rows: Vec<ComparisonRow>) {
    let first = rows.iter().position(|(_, result)| result.is_ok());
    let count = rows.len();
    state.borrow_mut().comparison = rows;
    match first {
        Some(index) => show_comparison(state, index),
        None => render_comparison(&state.borrow()),
    }
    let app = state.borrow();
    say(
        &app.document,
        &format!("Compared {count} algorithms on the same graph, ports and seed, every agent at node 0. Choose a row to play it."),
        "",
    );
}

/// The graph and starting nodes a configuration describes.
fn prepared_input(config: &Config) -> (Graph, Vec<u32>) {
    let graph = make_graph_params(
        &config.family,
        config.node_count,
        config.grid_columns,
        config.tree_branching,
        config.bipartite_left,
        config.seed,
    );
    (graph, start_nodes(config))
}

/// Where the agents start. `rooted` puts them all on node 0; `groups` deals
/// them round-robin onto `groups` seeded distinct nodes, so several nodes
/// each hold a crowd; `dispersed` puts each agent on its own seeded node. An
/// export from before groups existed may say `spread`, which is the same.
fn start_nodes(config: &Config) -> Vec<u32> {
    if config.algorithm == "rendezvous" {
        return rendezvous_view::start_pair(&seeded_shuffle(config.node_count, config.seed));
    }
    let groups = match config.placement.as_str() {
        "rooted" => return vec![0; config.agent_count],
        "spread" | "dispersed" => config.agent_count,
        _ => config.groups,
    }
    .clamp(1, config.agent_count.min(config.node_count).max(1));
    let nodes = seeded_shuffle(config.node_count, config.seed);
    (0..config.agent_count)
        .map(|agent| nodes[agent % groups])
        .collect()
}

/// The schedules a comparison runs, in table order: the label shown, the
/// algorithm name the worker takes, and the seed of the random order.
fn comparison_schedules(seed: u32) -> [(String, &'static str, u32); 4] {
    let s = |offset: u32| seed.wrapping_add(offset);
    [
        ("Synchronous".to_owned(), "rooted_async", 0),
        (
            format!("Asynchronous, seed {}", s(0)),
            "rooted_async_random",
            s(0),
        ),
        (
            format!("Asynchronous, seed {}", s(1)),
            "rooted_async_random",
            s(1),
        ),
        (
            format!("Asynchronous, seed {}", s(2)),
            "rooted_async_random",
            s(2),
        ),
    ]
}

/// Runs `RootedAsync` on the current input under the synchronous schedule and
/// three seeded random ones, so the schedules can be compared side by side.
fn compare_schedules(state: &Rc<RefCell<AppState>>) {
    let document = state.borrow().document.clone();
    let config = read_config(&document);
    if config.placement != "rooted" {
        say(
            &document,
            "RootedAsync needs every agent rooted at node 0.",
            "error",
        );
        return;
    }
    if config.agent_count > config.node_count {
        say(&document, "Agents cannot exceed nodes.", "error");
        return;
    }
    let (graph, starts) = prepared_input(&config);
    let jobs = Array::new();
    for (_, algorithm, seed) in comparison_schedules(config.seed) {
        let job = Object::new();
        let _ = Reflect::set(&job, &"algorithm".into(), &algorithm.into());
        let _ = Reflect::set(&job, &"seed".into(), &seed.into());
        let _ = Reflect::set(&job, &"nodeCount".into(), &(graph.node_count as u32).into());
        let _ = Reflect::set(
            &job,
            &"edges".into(),
            &Uint32Array::from(graph.edges.as_slice()),
        );
        let _ = Reflect::set(
            &job,
            &"starts".into(),
            &Uint32Array::from(starts.as_slice()),
        );
        let _ = Reflect::set(
            &job,
            &"roundLimit".into(),
            &(config.round_limit as f64).into(),
        );
        jobs.push(&job);
    }
    let message = Object::new();
    let _ = Reflect::set(&message, &"type".into(), &"sweep".into());
    let _ = Reflect::set(&message, &"algorithm".into(), &"rooted_async".into());
    let _ = Reflect::set(&message, &"jobs".into(), &jobs);
    state.borrow_mut().compare_seed = Some(config.seed);
    set_busy(state, true);
    say(
        &document,
        "Running the same input under four schedules…",
        "busy",
    );
    create_worker(state);
    let worker = state.borrow().worker.clone();
    if let Some(worker) = worker {
        if worker.post_message(&message).is_err() {
            say(&document, "Unable to start the simulator.", "error");
            set_busy(state, false);
        }
    }
}

/// Fills the comparison table from the worker's results.
fn show_schedule_comparison(document: &Document, seed: u32, results: &JsValue) {
    let rows = Array::from(results);
    let read = |row: &JsValue, name: &str| Reflect::get(row, &name.into()).ok();
    let number =
        |row: &JsValue, name: &str| read(row, name).and_then(|v| v.as_f64()).unwrap_or(0.0);
    let placement = |row: &JsValue| {
        read(row, "positions")
            .map(|v| Uint32Array::new(&v).to_vec())
            .unwrap_or_default()
    };
    let reference = placement(&rows.get(0));
    let mut html = String::from(
        "<thead><tr><th>Schedule</th><th>Time</th><th>Moves</th><th>Probes</th>\
         <th>Same placement</th></tr></thead><tbody>",
    );
    for (index, (label, _, _)) in comparison_schedules(seed).iter().enumerate() {
        let row = rows.get(index as u32);
        let completed = read(&row, "completed").and_then(|v| v.as_bool()) == Some(true);
        let unit = if index == 0 { "rounds" } else { "epochs" };
        let same = if placement(&row) == reference {
            "yes"
        } else {
            "NO"
        };
        html.push_str(&format!(
            "<tr><td>{label}</td><td>{} {unit}{}</td><td>{}</td><td>{}</td><td>{same}</td></tr>",
            number(&row, "rounds"),
            if completed { "" } else { " (limit)" },
            number(&row, "moves"),
            number(&row, "probes"),
        ));
    }
    html.push_str("</tbody>");
    let table: Element = element(document, "scheduleCompareTable");
    table.set_inner_html(&html);
    let _ = table.class_list().remove_1("hidden");
    say(
        document,
        "Compared four schedules. Rounds and epochs measure different things; the placement is what must agree.",
        "ok",
    );
}

fn cancel(state: &Rc<RefCell<AppState>>) {
    let mut app = state.borrow_mut();
    if !app.busy {
        return;
    }
    if let Some(worker) = app.worker.take() {
        worker.terminate();
    }
    app.busy = false;
    drop(app);
    set_busy(state, false);
    let app = state.borrow();
    set_text(&app.document, "engineState", "Stopped");
    say(&app.document, "Cancelled. Ready for another run.", "");
}

/// Stops the playback timer and the beat, if either is running.
fn stop_playing(state: &Rc<RefCell<AppState>>) {
    {
        let mut app = state.borrow_mut();
        if let Some(timer) = app.timer.take() {
            if let Some(window) = web_sys::window() {
                window.clear_interval_with_handle(timer);
            }
        }
        app.beat = None;
        update_frame_label(&app);
    }
    render(state);
    emit_state(state);
}

/// Starts (or restarts, at a new speed) the playback timer. In per-turn speed
/// the timer ticks once per beat; otherwise once per frame.
fn start_timer(state: &Rc<RefCell<AppState>>) {
    let interval = {
        let mut app = state.borrow_mut();
        if let Some(timer) = app.timer.take() {
            if let Some(window) = web_sys::window() {
                window.clear_interval_with_handle(timer);
            }
        }
        pace(&app.document).interval as i32
    };
    let weak = Rc::clone(state);
    let callback = Closure::<dyn FnMut()>::new(move || {
        let (done, per_turn) = {
            let app = weak.borrow();
            (
                app.frame + 1 >= app.frames.len(),
                pace(&app.document).turn.is_some(),
            )
        };
        if done {
            stop_playing(&weak);
        } else if !per_turn {
            weak.borrow_mut().beat = None;
            step_forward(&weak);
        } else {
            let beat = {
                let mut app = weak.borrow_mut();
                let next = match app.beat {
                    None | Some(3) => 0,
                    Some(beat) => beat + 1,
                };
                app.beat = Some(next);
                update_frame_label(&app);
                next
            };
            if beat == 3 {
                step_forward(&weak);
            } else {
                render(&weak);
            }
        }
    });
    let timer = web_sys::window()
        .expect("window")
        .set_interval_with_callback_and_timeout_and_arguments_0(
            callback.as_ref().unchecked_ref(),
            interval.max(4),
        )
        .unwrap_or(-1);
    callback.forget();
    state.borrow_mut().timer = Some(timer);
}

fn toggle_play(state: &Rc<RefCell<AppState>>) {
    if state.borrow().timer.is_some() {
        stop_playing(state);
        return;
    }
    {
        let mut app = state.borrow_mut();
        if app.frames.len() <= 1 {
            return;
        }
        if app.frame + 1 >= app.frames.len() {
            app.frame = 0;
            app.glide = None;
        }
        app.beat = None;
    }
    start_timer(state);
    render(state);
    emit_state(state);
}

/// Play: pause while playing, play from here when a run is loaded, and
/// otherwise compute the run and play it as soon as it arrives.
fn play_or_run(state: &Rc<RefCell<AppState>>) {
    let (busy, loaded) = {
        let app = state.borrow();
        (app.busy, app.frames.len() > 1 && app.result.is_some())
    };
    if busy {
        state.borrow_mut().autoplay = true;
    } else if loaded || state.borrow().timer.is_some() {
        toggle_play(state);
    } else {
        state.borrow_mut().autoplay = true;
        run(state);
    }
}

/// What a page's script needs to know about the run, as JSON: its state (the
/// test handle's `state`), where it is and how long it is.
fn state_json(app: &AppState) -> String {
    let frames = app.frames.len();
    let playing = app.timer.is_some();
    let state = if app.busy {
        "loading"
    } else if playing {
        "running"
    } else if frames > 1 && app.frame + 1 >= frames {
        "ended"
    } else if frames > 1 {
        "paused"
    } else {
        "ready"
    };
    let frame = app.frames.get(app.frame);
    let counts = frame.map_or([0_usize; 5], |frame| {
        let mut counts = [0_usize; 5];
        for (agent, status) in frame.statuses.iter().enumerate() {
            match frame.roles.get(agent) {
                Some(1) => counts[3] += 1,
                Some(2) => counts[4] += 1,
                _ => counts[usize::from(*status).min(2)] += 1,
            }
        }
        counts
    });
    serde_json::json!({
        "state": state,
        "playing": playing,
        "busy": app.busy,
        "frame": app.frame,
        "frames": frames,
        "round": frame.map_or(0, |frame| frame.step),
        "rounds": app.frames.last().map_or(0, |frame| frame.step),
        "unit": unit_word(app),
        "algorithm": app.config.as_ref().map(|config| config.algorithm.clone()),
        "family": app.config.as_ref().map(|config| config.family.clone()),
        "agents": frame.map_or(0, |frame| frame.positions.len()),
        "counts": {"settled": counts[0], "unsettled": counts[1], "waiting": counts[2], "crashed": counts[3], "byzantine": counts[4]},
        "hasRun": app.result.is_some(),
        "beat": app.beat,
        "selected": app.selected.map(|selection| match selection {
            Selection::Agent(agent) => format!("agent:{agent}"),
            Selection::Node(node) => format!("node:{node}"),
        }),
    })
    .to_string()
}

/// Tells the page the state changed. The page's hook must not call back
/// into this crate while it runs.
fn emit_state(state: &Rc<RefCell<AppState>>) {
    let text = match state.try_borrow() {
        Ok(app) => state_json(&app),
        Err(_) => return,
    };
    call_hook("state", &[JsValue::from_str(&text)]);
}

fn export_json(state: &Rc<RefCell<AppState>>) {
    let app = state.borrow();
    let (config, graph, result) =
        match (app.config.as_ref(), app.graph.as_ref(), app.result.as_ref()) {
            (Some(c), Some(g), Some(r)) => (c, g, r),
            _ => return,
        };
    let payload = ExportPayload {
        schema: "ccm-browser-v1",
        exported_at: js_sys::Date::new_0().to_iso_string().into(),
        config,
        graph,
        starts: &app.starts,
        result: ExportResult {
            positions: &result.positions,
            statuses: &result.statuses,
            homes: &result.homes,
            termination_code: result.termination_code,
            rounds: result.rounds,
            moves: result.moves,
            probes: result.probes,
            render_record_count: result.render_record_count,
            render_truncated: result.render_truncated,
            outputs: &result.outputs,
            visible_ids: &result.visible_ids,
        },
        frames: &app.frames,
    };
    let text = match serde_json::to_string_pretty(&payload) {
        Ok(v) => v,
        Err(_) => return,
    };
    let parts = Array::new();
    parts.push(&JsValue::from_str(&text));
    let blob = match Blob::new_with_str_sequence(&parts) {
        Ok(v) => v,
        Err(_) => return,
    };
    let url = match web_sys::Url::create_object_url_with_blob(&blob) {
        Ok(v) => v,
        Err(_) => return,
    };
    let anchor: HtmlAnchorElement = app
        .document
        .create_element("a")
        .expect("anchor")
        .dyn_into()
        .expect("anchor element");
    let _ = anchor.set_attribute("href", &url);
    let _ = anchor.set_attribute(
        "download",
        &format!("ccm-{}-{}.json", config.algorithm, config.family),
    );
    if let Some(body) = app.document.body() {
        let _ = body.append_child(&anchor);
    }
    anchor.click();
    anchor.remove();
    let revoke = Closure::<dyn FnMut()>::new(move || {
        let _ = web_sys::Url::revoke_object_url(&url);
    });
    let _ = web_sys::window().and_then(|window| {
        window
            .set_timeout_with_callback_and_timeout_and_arguments_0(
                revoke.as_ref().unchecked_ref(),
                1_000,
            )
            .ok()
    });
    revoke.forget();
}

fn import_file(state: &Rc<RefCell<AppState>>, event: Event) {
    let input: HtmlInputElement = event
        .target()
        .and_then(|v| v.dyn_into().ok())
        .unwrap_or_else(|| element(&state.borrow().document, "import"));
    let file = match input.files().and_then(|files| files.get(0)) {
        Some(file) => file,
        None => return,
    };
    let reader = match FileReader::new() {
        Ok(v) => v,
        Err(_) => return,
    };
    let target = Rc::clone(state);
    let reader_copy = reader.clone();
    let onload = Closure::<dyn FnMut(Event)>::new(move |_| {
        let text = reader_copy.result().ok().and_then(|v| v.as_string());
        let Some(text) = text else { return };
        match serde_json::from_str::<ImportPayload>(&text) {
            Ok(data) if validate_import(&data).is_ok() => {
                let mut app = target.borrow_mut();
                app.config = Some(data.config);
                app.graph = Some(data.graph);
                app.starts = data.starts;
                app.result = Some(data.result.clone());
                app.frames = data.frames;
                app.groups = None;
                app.selected = None;
                app.beat = None;
                app.frame = 0;
                refresh_notes(&mut app);
                app.layout.clear();
                app.layout_size = (0.0, 0.0);
                let _ = element::<Element>(&app.document, "emptyState")
                    .class_list()
                    .add_1("hidden");
                set_text(&app.document, "rounds", &data.result.rounds.to_string());
                let unit = app
                    .config
                    .as_ref()
                    .map_or("rounds", |c| time_unit(&c.algorithm));
                set_text(&app.document, "roundsUnit", unit);
                set_text(&app.document, "moves", &data.result.moves.to_string());
                set_text(&app.document, "probes", &data.result.probes.to_string());
                set_text(
                    &app.document,
                    "recordCount",
                    &data.result.render_record_count.to_string(),
                );
                set_timeline(&app);
                set_disabled(&element::<HtmlElement>(&app.document, "export"), false);
                set_text(&app.document, "runTitle", "Imported execution");
                say(
                    &app.document,
                    &format!("Imported {} playback frames.", app.frames.len()),
                    "",
                );
                drop(app);
                resize(&target);
            }
            Ok(data) => {
                let message = validate_import(&data)
                    .err()
                    .unwrap_or_else(|| "unknown validation error".to_owned());
                let app = target.borrow();
                say(&app.document, &format!("Import failed: {message}"), "error");
            }
            Err(_) => {
                let app = target.borrow();
                say(
                    &app.document,
                    "Import failed: that file is not a run saved from this simulator.",
                    "error",
                );
            }
        }
    });
    reader.set_onload(Some(onload.as_ref().unchecked_ref()));
    onload.forget();
    let _ = reader.read_as_text(&file);
}

fn validate_import(data: &ImportPayload) -> Result<(), String> {
    let node_count = data.graph.node_count;
    if data.schema != "ccm-browser-v1" {
        return Err("this file was not saved by this simulator".to_owned());
    }
    if !(1..=10_000).contains(&node_count) {
        return Err("node count must be between 1 and 10,000".to_owned());
    }
    if data.config.node_count != node_count {
        return Err("configuration and graph node counts differ".to_owned());
    }
    let agent_count = data.config.agent_count;
    // A random-walk run that allowed more agents than nodes exports that many:
    // it re-imports, as the page's own run does.
    let crowded = data.config.algorithm == "random_walk" && data.config.model.crowded;
    if agent_count == 0 || (agent_count > node_count && !crowded) {
        return Err(
            "agent count must be between 1 and the node count (more agents than nodes only for \
             a random-walk run that allows it)"
                .to_owned(),
        );
    }
    if agent_count > MAX_IMPORT_AGENTS {
        return Err(format!(
            "agent count exceeds the {MAX_IMPORT_AGENTS}-agent display limit"
        ));
    }
    if data.graph.edges.len() % 2 != 0 {
        return Err("edges must contain source/destination pairs".to_owned());
    }
    if data.graph.edges.len() / 2 > MAX_IMPORT_EDGES {
        return Err(format!(
            "graph exceeds the {MAX_IMPORT_EDGES}-edge display limit"
        ));
    }
    let mut edges = BTreeSet::new();
    for edge in data.graph.edges.chunks_exact(2) {
        let (a, b) = (edge[0] as usize, edge[1] as usize);
        if a >= node_count || b >= node_count {
            return Err("an edge endpoint is outside the graph".to_owned());
        }
        if a == b {
            return Err("self-loops are not supported".to_owned());
        }
        let normalized = if a < b { (a, b) } else { (b, a) };
        if !edges.insert(normalized) {
            return Err("parallel edges are not supported".to_owned());
        }
    }
    if data.frames.is_empty() || data.frames.len() > MAX_IMPORT_FRAMES {
        return Err("playback frame count is outside the supported range".to_owned());
    }
    if data.starts.len() != agent_count {
        return Err("initial placement length does not match the agent count".to_owned());
    }
    validate_agent_vectors(
        &data.starts,
        &vec![1; agent_count],
        &vec![-1; agent_count],
        node_count,
        agent_count,
        "initial placement",
    )?;
    validate_agent_vectors(
        &data.result.positions,
        &data.result.statuses,
        &data.result.homes,
        node_count,
        agent_count,
        "final result",
    )?;
    for frame in &data.frames {
        validate_agent_vectors(
            &frame.positions,
            &frame.statuses,
            &frame.homes,
            node_count,
            agent_count,
            "playback frame",
        )?;
    }
    if data.result.termination_code > 3 {
        return Err("termination code is invalid".to_owned());
    }
    Ok(())
}

fn validate_agent_vectors(
    positions: &[u32],
    statuses: &[u8],
    homes: &[i32],
    node_count: usize,
    agent_count: usize,
    context: &str,
) -> Result<(), String> {
    if positions.len() != agent_count || statuses.len() != agent_count || homes.len() != agent_count
    {
        return Err(format!("{context} dimensions do not match the agent count"));
    }
    if positions
        .iter()
        .any(|position| *position as usize >= node_count)
    {
        return Err(format!("{context} contains a position outside the graph"));
    }
    if statuses.iter().any(|status| *status > 2) {
        return Err(format!("{context} contains an invalid agent status"));
    }
    if homes
        .iter()
        .any(|home| *home < -1 || (*home >= 0 && *home as usize >= node_count))
    {
        return Err(format!("{context} contains a home outside the graph"));
    }
    Ok(())
}

/// The words for an agent's three states in the run on screen.
fn status_names(algorithm: &str) -> [&'static str; 3] {
    match algorithm {
        "rooted" => ["settler (home)", "explorer", "helper"],
        "leader_election" | "bfs_tree" | "leader_election_bfs" => {
            ["at home", "unsettled", "visiting"]
        }
        "mis" => ["at home", "unsettled", "scanning"],
        "mis_general" => ["at home", "unsettled", "away or waiting"],
        "random_walk" | "fault_tolerant" | "dynamic" => ["settled", "walking", "waiting"],
        _ => ["settled", "unsettled", "waiting"],
    }
}

/// The state tokens a chip's dot is coloured with, by status.
fn status_token(status: u8) -> &'static str {
    match status {
        0 => "--s-done",
        2 => "--s-held",
        _ => "--s-idle",
    }
}

/// The agent standing nearest `(x, y)` within `reach` pixels, among those
/// drawn, and failing that the nearest node within 14.
fn pick(app: &AppState, x: f64, y: f64) -> Option<Selection> {
    let (graph, frame) = (app.graph.as_ref()?, app.frames.get(app.frame)?);
    if app.layout.len() != graph.node_count {
        return None;
    }
    if graph.node_count <= 2500 && checked(&app.document, "showAgents") {
        let by_node = visible_by_node(&app.document, frame, app.layout.len());
        let radius = (2.5_f64).max((9.0_f64).min(12.0 - graph.node_count as f64 / 1800.0));
        let at = ring_positions(&by_node, &app.layout, radius, frame.positions.len());
        let best = at
            .iter()
            .enumerate()
            .filter_map(|(agent, point)| {
                let point = (*point)?;
                let distance = (point.0 - x).hypot(point.1 - y);
                (distance <= (radius * 0.58).max(2.0) + 4.0).then_some((distance, agent))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0));
        if let Some((_, agent)) = best {
            return Some(Selection::Agent(agent));
        }
    }
    app.layout
        .iter()
        .enumerate()
        .filter_map(|(node, point)| {
            let distance = (point.0 - x).hypot(point.1 - y);
            (distance < 14.0).then_some((distance, node))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, node)| Selection::Node(node))
}

/// Why an agent of the random walk does what it does in this frame, in plain
/// words: `role` and `status` are its own, `next` is where it is, and what it
/// is, in the frame after.
fn walk_reason(
    role: u8,
    status: u8,
    node: usize,
    next: Option<(usize, u8)>,
    model: &ModelConfig,
) -> String {
    match role {
        1 => {
            return "It has crashed: it halts for good where it stands and never acts again."
                .to_owned();
        }
        2 => {
            return "It is Byzantine: it keeps wandering and tells every agent it meets that its node is already taken, so they move on."
                .to_owned();
        }
        _ => {}
    }
    if status == 0 {
        let board = if model.whiteboard > 0 {
            ", and its claim is written on the node's whiteboard"
        } else {
            ""
        };
        return format!(
            "It has settled on node {node}: it stays, and holds the node so that no other agent settles here{board}."
        );
    }
    let dynamic = match model.dynamics.as_str() {
        "1-interval" => " An edge may be missing this round: the adversary removes edges but keeps the graph connected.",
        "periodic" => " An edge may be missing this round: each edge is present only at its own times.",
        _ => "",
    };
    match next {
        Some((to, settled)) if to == node && settled == 0 => format!(
            "No agent holds node {node} and no claim is on it, so it settles here."
        ),
        Some((to, _)) if to != node => format!(
            "Nobody can settle it on node {node}, so it picks one of the node's ports at random and walks to node {to}.{dynamic}"
        ),
        Some(_) => format!(
            "It stays on node {node} this round: the port it picked leads nowhere it can go now, or another agent settled first.{dynamic}"
        ),
        None => "The run ends in this frame.".to_owned(),
    }
}

fn list_text(items: &[String], none: &str) -> String {
    if items.is_empty() {
        none.to_owned()
    } else {
        items.join(", ")
    }
}

/// The inspector's content for the selection, as the six groups of the kit's
/// card: identity, position, local view, memory, next move and why. Rows are
/// `[label, value]`, and a third item `"observer"` marks a fact only the
/// observer knows (an index no agent can see).
#[allow(clippy::too_many_lines)]
fn inspect_json(app: &AppState) -> Option<String> {
    let selection = app.selected?;
    let (graph, frame, config) = (
        app.graph.as_ref()?,
        app.frames.get(app.frame)?,
        app.config.as_ref()?,
    );
    let model = &config.model;
    let neighbours = sorted_neighbors(graph);
    let one_way = model.directed() && scene::oriented(&graph.family);
    let ports_of = |node: usize| -> String {
        let list: Vec<usize> = if one_way {
            graph
                .edges
                .chunks_exact(2)
                .filter(|edge| edge[0] as usize == node)
                .map(|edge| edge[1] as usize)
                .collect()
        } else {
            neighbours.get(node).cloned().unwrap_or_default()
        };
        if list.is_empty() {
            "none".to_owned()
        } else {
            list.iter()
                .enumerate()
                .map(|(port, to)| format!("{port}\u{2192}{to}"))
                .collect::<Vec<_>>()
                .join(", ")
        }
    };
    let board_text = |node: usize| -> Option<&'static str> {
        frame.boards.get(node).map(|state| match state {
            0 => "empty",
            1 => "claim bit set by the settled agent",
            _ => "claim bit set, but nobody settled here: forged",
        })
    };
    let names = status_names(&config.algorithm);
    let next = app.frames.get(app.frame + 1);
    let shown = app
        .groups
        .as_ref()
        .map(|groups| groups.at(frame.step, frame.positions.len()));
    let why = {
        let note = app.notes.get(app.frame).cloned().unwrap_or_default();
        let probe = frame_caption(frame);
        let both = [note, probe]
            .into_iter()
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
            .join(" \u{b7} ");
        if both.is_empty() {
            None
        } else {
            Some(both)
        }
    };
    let value = match selection {
        Selection::Agent(agent) => {
            let node = *frame.positions.get(agent)? as usize;
            let status = frame.statuses.get(agent).copied().unwrap_or(1);
            let role = frame.roles.get(agent).copied().unwrap_or(0);
            let (label, token) = match role {
                1 => ("crashed", "--f-crash"),
                2 => ("Byzantine", "--f-byzantine"),
                _ => (names[usize::from(status).min(2)], status_token(status)),
            };
            let here: Vec<String> = frame
                .positions
                .iter()
                .enumerate()
                .filter(|(other, at)| **at as usize == node && *other != agent)
                .map(|(other, _)| other.to_string())
                .collect();
            let shown_id = app
                .result
                .as_ref()
                .and_then(|result| result.visible_ids.get(agent))
                .copied();
            let mut identity = Vec::new();
            match shown_id {
                Some(id) if id >= 0 => {
                    identity.push(serde_json::json!(["ID shown to others", id.to_string()]));
                    identity.push(serde_json::json!([
                        "Observer index",
                        agent.to_string(),
                        "observer"
                    ]));
                }
                Some(_) => {
                    identity.push(serde_json::json!(["ID shown to others", "none: anonymous"]));
                    identity.push(serde_json::json!([
                        "Observer index",
                        agent.to_string(),
                        "observer"
                    ]));
                }
                None => identity.push(serde_json::json!(["Agent", agent.to_string()])),
            }
            if let Some(&(role, level, leader)) = shown.as_ref().and_then(|roles| roles.get(agent))
            {
                identity.push(serde_json::json!([
                    "Role",
                    general::ROLE_NAMES[role as usize % 6]
                ]));
                identity.push(serde_json::json!(["Group", format!("{level}:{leader}")]));
            }
            let mut position = vec![serde_json::json!(["Node", node.to_string()])];
            if let Some(from) = frame.transit.get(agent).filter(|from| **from >= 0) {
                position.push(serde_json::json!([
                    "On an edge",
                    format!("from node {from}")
                ]));
            }
            if let Some(home) = frame.homes.get(agent).filter(|home| **home >= 0) {
                position.push(serde_json::json!(["Home", home.to_string()]));
            }
            let mut view = vec![
                serde_json::json!(["Agents here", list_text(&here, "none")]),
                serde_json::json!(["Ports", ports_of(node)]),
            ];
            if uses_model(&config.algorithm) {
                view.insert(0, serde_json::json!(["Sees", look_sentence(model)]));
            }
            if let Some(text) = board_text(node) {
                view.push(serde_json::json!(["Whiteboard", text]));
            }
            let mut memory = vec![serde_json::json!(["State", label])];
            if config.algorithm == "leader_election" {
                let min = frame.minimums.get(agent).copied().unwrap_or(agent as i32);
                memory.push(serde_json::json!([
                    "Smallest ID seen",
                    (min + 1).to_string()
                ]));
            }
            if config.algorithm == mis_general_view::KEY {
                let min = frame.minimums.get(agent).copied().unwrap_or(agent as i32);
                memory.push(serde_json::json!(["Label", (min + 1).to_string()]));
            }
            // With leader election first, the tree rows wait for the first
            // adoption, which is when the frame starts carrying depths.
            if config.algorithm == "bfs_tree"
                || (config.algorithm == "leader_election_bfs" && !frame.depths.is_empty())
            {
                let depth = bfs_view::depth(frame, agent);
                memory.push(serde_json::json!([
                    "Depth",
                    depth.map_or_else(|| "none yet".to_owned(), |d| d.to_string())
                ]));
                let parent = frame.parents.get(agent).copied().filter(|p| *p >= 0);
                memory.push(serde_json::json!([
                    "Parent",
                    match (parent, depth) {
                        (Some(node), _) => format!("the agent at node {node}"),
                        (None, Some(0)) => "none: the root".to_owned(),
                        (None, _) => "none yet".to_owned(),
                    }
                ]));
            }
            if role == 2 {
                memory.push(serde_json::json!([
                    "Behaviour",
                    "wanders, and tells every agent it meets that its node is taken"
                ]));
            }
            if role == 1 {
                memory.push(serde_json::json!([
                    "Behaviour",
                    "halted for good where it stands"
                ]));
            }
            let next_rows = match next.and_then(|next| next.positions.get(agent)) {
                Some(&to) if to as usize != node => vec![
                    serde_json::json!(["Next node", to.to_string()]),
                    serde_json::json!([
                        "Via port",
                        port_to(graph, node as u32, to, one_way)
                            .map_or_else(|| "?".to_owned(), |port| port.to_string())
                    ]),
                ],
                Some(_) => vec![serde_json::json!(["Next", "stays on this node"])],
                None => Vec::new(),
            };
            let why = if config.algorithm == "random_walk" {
                Some(walk_reason(
                    role,
                    status,
                    node,
                    next.and_then(|next| {
                        Some((
                            *next.positions.get(agent)? as usize,
                            *next.statuses.get(agent)?,
                        ))
                    }),
                    model,
                ))
            } else {
                why
            };
            serde_json::json!({
                "kind": "agent",
                "title": format!("Agent {agent}"),
                "chip": {"label": label, "token": token},
                "identity": identity,
                "position": position,
                "view": view,
                "memory": memory,
                "next": next_rows,
                "why": why,
            })
        }
        Selection::Node(node) => {
            let here: Vec<String> = frame
                .positions
                .iter()
                .enumerate()
                .filter(|(_, at)| **at as usize == node)
                .map(|(agent, _)| agent.to_string())
                .collect();
            let (first, last) = {
                let visited = |f: &Frame| f.positions.iter().any(|&at| at as usize == node);
                (
                    app.frames.iter().position(visited),
                    app.frames.iter().rposition(visited),
                )
            };
            let mut identity = vec![serde_json::json!([
                "Degree",
                neighbours.get(node).map_or(0, Vec::len).to_string()
            ])];
            identity.push(serde_json::json!([
                "Label",
                if model.node_ids == "labelled" {
                    node.to_string()
                } else {
                    "anonymous: agents see only its ports".to_owned()
                }
            ]));
            if model.node_ids != "labelled" && uses_model(&config.algorithm) {
                identity.push(serde_json::json!([
                    "Observer index",
                    node.to_string(),
                    "observer"
                ]));
            }
            let mut view = vec![
                serde_json::json!(["Ports", ports_of(node)]),
                serde_json::json!(["Agents here", list_text(&here, "none")]),
            ];
            if let Some(text) = board_text(node) {
                view.push(serde_json::json!(["Whiteboard", text]));
            }
            let history = match (first, last) {
                (Some(first), Some(last)) => vec![
                    serde_json::json!(["First occupied", format!("frame {first}")]),
                    serde_json::json!(["Last occupied", format!("frame {last}")]),
                ],
                _ => vec![serde_json::json!(["History", "never occupied"])],
            };
            serde_json::json!({
                "kind": "node",
                "title": format!("Node {node}"),
                "chip": {
                    "label": if here.is_empty() { "empty" } else { "occupied" },
                    "token": if here.is_empty() { "--e-neutral" } else { "--s-idle" },
                },
                "identity": identity,
                "position": [["Node", node.to_string()]],
                "view": view,
                "memory": history,
                "next": [],
                "why": why,
            })
        }
    };
    Some(value.to_string())
}

/// Tells the page what the inspector should show: the selection's content,
/// or `null` when nothing is selected.
fn emit_selection(state: &Rc<RefCell<AppState>>) {
    let text = match state.try_borrow() {
        Ok(app) => inspect_json(&app),
        Err(_) => return,
    };
    call_hook(
        "select",
        &[text.map_or(JsValue::NULL, |text| JsValue::from_str(&text))],
    );
}

/// Selects the agent or node under a click, or clears the selection.
fn select_at(state: &Rc<RefCell<AppState>>, x: f64, y: f64) {
    let picked = {
        let app = state.borrow();
        pick(&app, x, y)
    };
    state.borrow_mut().selected = picked;
    render(state);
    emit_state(state);
    emit_selection(state);
}

/// A click on the canvas places an agent in the click placement, and
/// otherwise selects.
fn canvas_click(state: &Rc<RefCell<AppState>>, event: &MouseEvent) {
    let placing = {
        let app = state.borrow();
        !app.busy && select_value(&app.document, "placement") == "click"
    };
    if placing {
        place_click(state, event);
        return;
    }
    let (x, y) = {
        let app = state.borrow();
        let rect = app.canvas.get_bounding_client_rect();
        (
            f64::from(event.client_x()) - rect.left(),
            f64::from(event.client_y()) - rect.top(),
        )
    };
    select_at(state, x, y);
}

/// The running page, or nothing before `start`.
fn app() -> Option<Rc<RefCell<AppState>>> {
    APP.with(|app| app.borrow().clone())
}

/// A setting changed in the page's panel. The page keeps the panel; this crate
/// keeps the values it runs with.
#[wasm_bindgen]
pub fn on_setting(key: &str, text: &str) {
    SETTINGS.with(|settings| {
        settings
            .borrow_mut()
            .insert(key.to_owned(), text.to_owned());
    });
    let Some(state) = app() else {
        return;
    };
    match key {
        "speed" if state.borrow().timer.is_some() => start_timer(&state),
        "showEdges" | "showPorts" | "showAgents" | "showSettled" | "showUnsettled"
        | "showScout" => render(&state),
        "placement" | "family" | "nodes" | "gridColumns" | "treeBranching" | "bipartiteLeft"
        | "seed" => {
            if key == "placement" {
                state.borrow_mut().starts.clear();
            }
            let document = state.borrow().document.clone();
            sync_groups_input(&document);
            sync_agent_count(&document);
            preview(&state);
        }
        _ => {}
    }
}

/// Play, pause, or compute the run and play it.
#[wasm_bindgen]
pub fn ccm_play() {
    if let Some(state) = app() {
        play_or_run(&state);
    }
}

/// Pauses.
#[wasm_bindgen]
pub fn ccm_pause() {
    if let Some(state) = app() {
        if state.borrow().timer.is_some() {
            stop_playing(&state);
        }
    }
}

/// One step: `unit` is `"event"` (one frame) or `"time"` (one round); `back`
/// goes the other way. Playback pauses.
#[wasm_bindgen]
pub fn ccm_step(unit: &str, back: bool) {
    let Some(state) = app() else {
        return;
    };
    if state.borrow().timer.is_some() {
        stop_playing(&state);
    }
    state.borrow_mut().beat = None;
    if back {
        step_back(&state);
    } else {
        step_forward_by(&state, unit == "time");
    }
}

/// A new run from the current settings, paused at its start. With `play`, it
/// plays when it arrives.
#[wasm_bindgen]
pub fn ccm_reset(play: bool) {
    let Some(state) = app() else {
        return;
    };
    if state.borrow().busy {
        return;
    }
    stop_playing(&state);
    run(&state);
    state.borrow_mut().autoplay = play;
}

/// Shows frame `index`.
#[wasm_bindgen]
pub fn ccm_seek(index: u32) {
    if let Some(state) = app() {
        if state.borrow().timer.is_some() {
            stop_playing(&state);
        }
        set_frame(&state, index as isize);
    }
}

/// Selects `"agent"` or `"node"` number `index`; anything else clears the
/// selection.
#[wasm_bindgen]
pub fn ccm_select(kind: &str, index: u32) {
    let Some(state) = app() else {
        return;
    };
    let selection = match kind {
        "agent" => Some(Selection::Agent(index as usize)),
        "node" => Some(Selection::Node(index as usize)),
        _ => None,
    };
    state.borrow_mut().selected = selection;
    render(&state);
    emit_state(&state);
    emit_selection(&state);
}

/// The run's state as JSON: `state`, `frame`, `frames`, `round`, `counts`...
#[wasm_bindgen]
pub fn ccm_state() -> String {
    app().map_or_else(|| "{}".to_owned(), |state| state_json(&state.borrow()))
}

/// Draws again, after the page changed a design token (a theme change).
#[wasm_bindgen]
pub fn ccm_redraw() {
    THEME.with(|cache| *cache.borrow_mut() = None);
    if let Some(state) = app() {
        render(&state);
    }
}

/// The comparison and preset commands of the Examples menu.
#[wasm_bindgen]
pub fn ccm_command(name: &str) {
    let Some(state) = app() else {
        return;
    };
    match name {
        "compare" => compare(&state),
        "compare-preset" => compare_preset(&state),
        "compare-schedules" => compare_schedules(&state),
        "two-groups" => general_preset(&state, "path", 6, &[0, 0, 0, 0, 3, 3]),
        "three-groups" => general_preset(&state, "cycle", 8, &[1, 5, 5, 4, 4, 1, 4, 1]),
        "cancel" => cancel(&state),
        "export-json" => export_json(&state),
        _ => {}
    }
}

/// The frames of the loaded run as CSV: one row per frame, with the round, the
/// agents in each state, the nodes held, and how many agents moved.
#[wasm_bindgen]
pub fn ccm_csv() -> String {
    let Some(state) = app() else {
        return String::new();
    };
    let app = state.borrow();
    let mut out = String::from(
        "frame,round,phase,settled,unsettled,waiting,crashed,byzantine,occupied_nodes,moved\n",
    );
    for (index, frame) in app.frames.iter().enumerate() {
        let mut counts = [0_usize; 5];
        for (agent, status) in frame.statuses.iter().enumerate() {
            match frame.roles.get(agent) {
                Some(1) => counts[3] += 1,
                Some(2) => counts[4] += 1,
                _ => counts[usize::from(*status).min(2)] += 1,
            }
        }
        let occupied: BTreeSet<u32> = frame.positions.iter().copied().collect();
        let moved = index
            .checked_sub(1)
            .and_then(|before| app.frames.get(before))
            .map_or(0, |before| {
                before
                    .positions
                    .iter()
                    .zip(&frame.positions)
                    .filter(|(a, b)| a != b)
                    .count()
            });
        out.push_str(&format!(
            "{index},{},{},{},{},{},{},{},{},{moved}\n",
            frame.step,
            frame
                .phase
                .map_or_else(String::new, |p| phase_name(p).to_owned()),
            counts[0],
            counts[1],
            counts[2],
            counts[3],
            counts[4],
            occupied.len()
        ));
    }
    out
}

/// Wires the simulator page. The page's own script builds the panels and
/// registers `window.ccmHooks` first; this crate then owns the run, the
/// playback and the canvas.
///
/// # Errors
///
/// Returns an error when the window or document is unavailable or the canvas
/// cannot be observed.
#[wasm_bindgen]
pub fn start() -> Result<(), JsValue> {
    let window = web_sys::window().ok_or_else(|| JsValue::from_str("window unavailable"))?;
    let document = window
        .document()
        .ok_or_else(|| JsValue::from_str("document unavailable"))?;
    let canvas: HtmlCanvasElement = element(&document, "canvas");
    let state = Rc::new(RefCell::new(AppState {
        document: document.clone(),
        canvas,
        worker: None,
        observer: None,
        busy: false,
        graph: None,
        starts: Vec::new(),
        config: None,
        result: None,
        frames: Vec::new(),
        groups: None,
        notes: Vec::new(),
        comparison: Vec::new(),
        compare_selected: None,
        frame: 0,
        timer: None,
        glide: None,
        layout: Vec::new(),
        layout_size: (0.0, 0.0),
        compare_seed: None,
        selected: None,
        beat: None,
        autoplay: false,
    }));
    APP.with(|app| *app.borrow_mut() = Some(Rc::clone(&state)));
    {
        // One listener for the whole comparison table: a row's Play button
        // carries its index in `data-compare`.
        let state = Rc::clone(&state);
        let closure = Closure::<dyn FnMut(Event)>::new(move |event: Event| {
            let index = event
                .target()
                .and_then(|target| target.dyn_into::<Element>().ok())
                .and_then(|target| target.closest("[data-compare]").ok().flatten())
                .and_then(|button| button.get_attribute("data-compare"))
                .and_then(|value| value.parse::<usize>().ok());
            if let Some(index) = index {
                show_comparison(&state, index);
            }
        });
        let _ = element::<Element>(&document, "compareTable")
            .add_event_listener_with_callback("click", closure.as_ref().unchecked_ref());
        closure.forget();
    }
    let scrub: HtmlInputElement = element(&document, "scrub");
    {
        let state = Rc::clone(&state);
        let closure = Closure::<dyn FnMut(Event)>::new(move |_| {
            if state.borrow().timer.is_some() {
                stop_playing(&state);
            }
            let n = value(&state.borrow().document, "scrub")
                .parse::<isize>()
                .unwrap_or(0);
            set_frame(&state, n);
        });
        let _ = scrub.add_event_listener_with_callback("input", closure.as_ref().unchecked_ref());
        closure.forget();
    }
    let import: HtmlInputElement = element(&document, "import");
    {
        let state = Rc::clone(&state);
        let closure = Closure::<dyn FnMut(Event)>::new(move |event| import_file(&state, event));
        let _ = import.add_event_listener_with_callback("change", closure.as_ref().unchecked_ref());
        closure.forget();
    }
    let canvas: HtmlCanvasElement = element(&document, "canvas");
    {
        let state = Rc::clone(&state);
        let closure = Closure::<dyn FnMut(MouseEvent)>::new(move |event| tooltip(&state, event));
        let _ =
            canvas.add_event_listener_with_callback("mousemove", closure.as_ref().unchecked_ref());
        closure.forget();
    }
    {
        let state = Rc::clone(&state);
        let closure = Closure::<dyn FnMut(MouseEvent)>::new(move |event: MouseEvent| {
            canvas_click(&state, &event);
        });
        let _ = canvas.add_event_listener_with_callback("click", closure.as_ref().unchecked_ref());
        closure.forget();
    }
    {
        let state = Rc::clone(&state);
        let closure = Closure::<dyn FnMut(Event)>::new(move |_| {
            let app = state.borrow();
            let _ = element::<Element>(&app.document, "tooltip").set_attribute("hidden", "");
        });
        let _ =
            canvas.add_event_listener_with_callback("mouseleave", closure.as_ref().unchecked_ref());
        closure.forget();
    }
    let observer_state = Rc::clone(&state);
    let observer_callback = Closure::<dyn FnMut(Array, ResizeObserver)>::new(move |_, _| {
        resize(&observer_state);
    });
    let observer = ResizeObserver::new(observer_callback.as_ref().unchecked_ref())?;
    observer.observe(&element::<Element>(&document, "stage"));
    observer_callback.forget();
    state.borrow_mut().observer = Some(observer);
    let state_resize = Rc::clone(&state);
    let closure = Closure::<dyn FnMut(Event)>::new(move |_| resize(&state_resize));
    window.add_event_listener_with_callback("resize", closure.as_ref().unchecked_ref())?;
    closure.forget();
    // The page's script changes the theme; the canvas draws with its tokens.
    {
        let state = Rc::clone(&state);
        hook_theme_toggle(&document, move || render(&state));
    }
    resize(&state);
    create_worker(&state);
    emit_state(&state);
    Ok(())
}

fn tooltip(state: &Rc<RefCell<AppState>>, event: MouseEvent) {
    let app = state.borrow();
    let graph = match app.graph.as_ref() {
        Some(v) => v,
        None => return,
    };
    let rect = app.canvas.get_bounding_client_rect();
    let x = f64::from(event.client_x()) - rect.left();
    let y = f64::from(event.client_y()) - rect.top();
    let points = if app.layout.len() == graph.node_count {
        &app.layout
    } else {
        return;
    };
    let nearest = points
        .iter()
        .enumerate()
        .filter_map(|(i, p)| {
            let d = (p.0 - x).hypot(p.1 - y);
            (d < 14.0).then_some((d, i))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|v| v.1);
    let tooltip: Element = element(&app.document, "tooltip");
    let Some(node) = nearest else {
        let _ = tooltip.set_attribute("hidden", "");
        return;
    };
    let frame = match app.frames.get(app.frame) {
        Some(v) => v,
        None => return,
    };
    let rooted = app
        .config
        .as_ref()
        .is_some_and(|config| config.algorithm == "rooted");
    let election = app
        .config
        .as_ref()
        .is_some_and(|config| config.algorithm == "leader_election");
    // RootedDisp's roles, with its leader marked: the paper makes the
    // largest ID, the last agent here, a_max.
    let names = if rooted {
        ["settler (home)", "explorer", "helper"]
    } else if election {
        ["at home", "unsettled", "visiting"]
    } else {
        ["settled", "unsettled", "waiting"]
    };
    let leader = frame.positions.len().saturating_sub(1);
    let shown = app
        .groups
        .as_ref()
        .map(|groups| groups.at(frame.step, frame.positions.len()));
    let agents: Vec<String> = frame
        .positions
        .iter()
        .enumerate()
        .filter(|(_, position)| **position as usize == node)
        .map(|(i, position)| {
            let status = names[frame.statuses.get(i).copied().unwrap_or(1) as usize % 3];
            let status = if let Some(&(role, level, group)) =
                shown.as_ref().and_then(|roles| roles.get(i))
            {
                format!(
                    "{} · group {level}:{group}",
                    general::ROLE_NAMES[role as usize % 6]
                )
            } else if rooted && i == leader {
                format!("{status} · leader a_max")
            } else if election {
                let min = frame.minimums.get(i).copied().unwrap_or(i as i32);
                let elected = match frame.leaders.get(i) {
                    Some(&chosen) if chosen == i as i32 => " · the leader",
                    Some(&chosen) if chosen >= 0 => " · not the leader",
                    _ => "",
                };
                format!(
                    "ID {} · {status} · smallest ID seen {}{elected}",
                    i + 1,
                    min + 1
                )
            } else {
                status.to_owned()
            };
            let home = frame
                .homes
                .get(i)
                .filter(|home| **home >= 0)
                .map_or_else(String::new, |home| format!(" · home {}", home));
            format!("Agent {}: node {} · {}{}", i, position, status, home)
        })
        .collect();
    let port_neighbors = sorted_neighbors(graph)
        .get(node)
        .cloned()
        .unwrap_or_default();
    let degree = port_neighbors.len();
    let ports = if port_neighbors.is_empty() {
        "No ports".to_owned()
    } else {
        format!(
            "Ports: {}",
            port_neighbors
                .iter()
                .enumerate()
                .map(|(port, neighbor)| format!("{port}→{neighbor}"))
                .collect::<Vec<_>>()
                .join(", ")
        )
    };
    tooltip.set_inner_html(&format!(
        "<b>Node {node}</b><br>Degree {degree}<br>{ports}<br>{}",
        if agents.is_empty() {
            "No agents at this node".into()
        } else {
            format!("<b>Agents at node</b><br>{}", agents.join("<br>"))
        }
    ));
    let _ = tooltip.remove_attribute("hidden");
    let _ = tooltip.set_attribute(
        "style",
        &format!(
            "left:{}px;top:{}px",
            (x + 16.0).min(rect.width() - 245.0).max(8.0),
            (y - 12.0).max(8.0)
        ),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The node highlight follows a gliding agent: the node it leaves fades
    /// out and the node it reaches fades in, instead of the highlight jumping
    /// ahead of the marker.
    #[test]
    fn the_node_highlight_travels_with_a_gliding_agent() {
        // Agent 0 moves 0 -> 1; agent 1 stays on 2.
        let before = vec![vec![0], vec![], vec![1]];
        let after = vec![vec![], vec![0], vec![1]];
        let start = occupancy_during_glide(&before, &after, 0.0);
        assert_eq!(start, vec![(1.0, Some(0)), (0.0, Some(0)), (1.0, Some(1))]);
        let middle = occupancy_during_glide(&before, &after, 0.25);
        assert_eq!(
            middle,
            vec![(0.75, Some(0)), (0.25, Some(0)), (1.0, Some(1))]
        );
        let end = occupancy_during_glide(&before, &after, 1.0);
        assert_eq!(end, vec![(0.0, Some(0)), (1.0, Some(0)), (1.0, Some(1))]);
        // Without a glide every occupied node is fully lit.
        let still = occupancy_during_glide(&after, &after, 1.0);
        assert_eq!(still, vec![(0.0, None), (1.0, Some(0)), (1.0, Some(1))]);
    }

    #[test]
    fn grouped_placement_crowds_a_few_nodes() {
        let config = |placement: &str, groups: usize| Config {
            algorithm: "drop".to_owned(),
            family: "path".to_owned(),
            placement: placement.to_owned(),
            node_count: 26,
            agent_count: 7,
            seed: 42,
            round_limit: 500,
            grid_columns: 5,
            tree_branching: 2,
            bipartite_left: 0,
            trace_mode: "full".to_owned(),
            max_trace_records: 600,
            sample_every: 4,
            groups,
            labels: Vec::new(),
            model: ModelConfig::default(),
        };
        assert_eq!(start_nodes(&config("rooted", 3)), vec![0; 7]);
        let grouped = start_nodes(&config("groups", 3));
        let distinct: BTreeSet<u32> = grouped.iter().copied().collect();
        assert_eq!(distinct.len(), 3);
        assert_eq!(grouped, start_nodes(&config("groups", 3)));
        // More groups than agents is clamped to one agent per node, which is
        // also what an old `spread` export means.
        assert_eq!(
            start_nodes(&config("groups", 99)),
            start_nodes(&config("spread", 1))
        );
    }

    #[test]
    fn graph_families_are_deterministic() {
        assert_eq!(make_graph("path", 4, 2).edges, vec![0, 1, 1, 2, 2, 3]);
        assert_eq!(make_graph("cycle", 3, 2).edges.len(), 6);
        assert_eq!(make_graph("star", 4, 2).edges, vec![0, 1, 0, 2, 0, 3]);
        let random = make_graph_with_seed("random", 20, 2, 7);
        assert_eq!(random.edges, make_graph_with_seed("random", 20, 2, 7).edges);
        assert_eq!(random.edges.len(), 2 * (19 + 40));
        let path = make_graph("path", 3, 2);
        assert_eq!(sorted_neighbors(&path), vec![vec![1], vec![0, 2], vec![1]]);
        assert!(port_labels_are_legible(&path));
        assert!(!port_labels_are_legible(&make_graph("complete", 20, 2)));
        let spring = layout_for(&random, 800.0, 600.0);
        assert_eq!(spring, layout_for(&random, 800.0, 600.0));
        assert!(spring
            .iter()
            .all(|(x, y)| *x >= 30.0 && *x <= 770.0 && *y >= 30.0 && *y <= 570.0));
        let boundary_count = spring
            .iter()
            .filter(|(x, y)| *x <= 31.0 || *x >= 769.0 || *y <= 31.0 || *y >= 569.0)
            .count();
        assert!(boundary_count <= 4);
    }
    #[test]
    fn shuffle_is_seeded_and_distinct() {
        let a = seeded_shuffle(20, 42);
        assert_eq!(a, seeded_shuffle(20, 42));
        let mut sorted = a;
        sorted.sort_unstable();
        assert_eq!(sorted, (0..20).collect::<Vec<_>>());
    }
    #[test]
    fn malformed_trace_does_not_panic() {
        let result = ResultData {
            positions: vec![0],
            statuses: vec![1],
            homes: vec![-1],
            termination_code: 0,
            rounds: 1,
            moves: 0,
            probes: 0,
            render_record_count: 1,
            render_truncated: false,
            render_bytes: vec![1, 2, 0, 0, 1],
            rendezvous: None,
            group_bytes: Vec::new(),
            outputs: Vec::new(),
            visible_ids: Vec::new(),
            walk_frames: Vec::new(),
        };
        assert_eq!(trace_frames(&result.render_bytes, &[0], &result).len(), 2);
    }

    #[test]
    fn an_unknown_trace_record_is_reported_not_skipped() {
        // Header: version 1, kind 2, one record; then a record of a type no page
        // knows. Playback must say it is incomplete rather than jump to the end.
        let result = ResultData {
            positions: vec![0],
            statuses: vec![0],
            homes: vec![0],
            termination_code: 0,
            rounds: 1,
            moves: 0,
            probes: 0,
            render_record_count: 1,
            render_truncated: false,
            render_bytes: vec![1, 2, 0, 0, 1, 0, 0, 0, 99, 1, 0, 0, 0, 0, 0, 0, 0],
            rendezvous: None,
            group_bytes: Vec::new(),
            outputs: Vec::new(),
            visible_ids: Vec::new(),
            walk_frames: Vec::new(),
        };
        let (frames, understood) = read_trace(&result.render_bytes, &[0], &result, "");
        assert!(!understood);
        assert_eq!(frames.len(), 2);
    }

    /// A semantic stream written the way `ccm-wasm` encodes one.
    struct Stream {
        bytes: Vec<u8>,
        records: u32,
    }

    impl Stream {
        fn new() -> Self {
            Self {
                bytes: vec![1, 2, 0, 0, 0, 0, 0, 0],
                records: 0,
            }
        }

        fn event(&mut self, step: u64, kind: u8, fields: &[u32]) {
            self.bytes.push(2);
            self.bytes.extend(step.to_le_bytes());
            self.bytes.push(kind);
            for field in fields {
                self.bytes.extend(field.to_le_bytes());
            }
            self.records += 1;
        }

        fn phase(&mut self, step: u64, code: u8) {
            self.bytes.push(2);
            self.bytes.extend(step.to_le_bytes());
            self.bytes.extend([0, code]);
            self.records += 1;
        }

        /// Kind 0, a leader-election output: is-leader, then the leader.
        fn output(&mut self, step: u64, agent: u32, leader: u32) {
            self.bytes.push(2);
            self.bytes.extend(step.to_le_bytes());
            self.bytes.push(8);
            self.bytes.extend(agent.to_le_bytes());
            self.bytes.extend([0, u8::from(agent == leader)]);
            self.bytes.extend(leader.to_le_bytes());
            self.records += 1;
        }

        /// A tree edge (event 5): parent, child, their nodes, then both
        /// ports, each written as present.
        fn tree_edge(&mut self, step: u64, edge: [u32; 4], ports: [u16; 2]) {
            self.bytes.push(2);
            self.bytes.extend(step.to_le_bytes());
            self.bytes.push(5);
            for field in edge {
                self.bytes.extend(field.to_le_bytes());
            }
            for port in ports {
                self.bytes.push(1);
                self.bytes.extend(port.to_le_bytes());
            }
            self.records += 1;
        }

        /// Kind 1, a BFS-tree output: depth, parent port or none, children.
        fn tree_output(&mut self, step: u64, agent: u32, depth: u32, children: u16) {
            self.bytes.push(2);
            self.bytes.extend(step.to_le_bytes());
            self.bytes.push(8);
            self.bytes.extend(agent.to_le_bytes());
            self.bytes.push(2);
            self.bytes.extend(depth.to_le_bytes());
            if depth == 0 {
                self.bytes.push(0);
            } else {
                self.bytes.push(1);
                self.bytes.extend(0_u16.to_le_bytes());
            }
            self.bytes.extend(children.to_le_bytes());
            self.records += 1;
        }

        /// Every agent at home: `homes[agent]` is where it stands.
        fn checkpoint(&mut self, step: u64, homes: &[u32]) {
            self.bytes.push(3);
            self.bytes.extend(step.to_le_bytes());
            self.bytes
                .extend(u32::try_from(homes.len()).unwrap().to_le_bytes());
            for home in homes {
                self.bytes.extend(home.to_le_bytes());
                self.bytes.extend([0, 1]);
                self.bytes.extend(home.to_le_bytes());
            }
            self.records += 1;
        }

        fn finish(mut self) -> Vec<u8> {
            self.bytes[4..8].copy_from_slice(&self.records.to_le_bytes());
            self.bytes
        }
    }

    /// The problem page's path, IDs 3, 2, 1 on nodes 0, 1, 2: rounds 6, 8 and
    /// 16 of the trace in `docs/leader-election.md`.
    fn election_stream() -> (Vec<u8>, ResultData) {
        let homes = [2, 1, 0];
        let mut stream = Stream::new();
        stream.phase(0, PHASE_START);
        stream.checkpoint(0, &homes);
        stream.phase(6, PHASE_VISIT_BACK);
        stream.event(6, 9, &[0, 1, 1]);
        stream.event(6, 9, &[2, 1, 1]);
        stream.checkpoint(6, &homes);
        stream.phase(8, PHASE_VISIT_BACK);
        stream.event(8, 10, &[1, 0]);
        stream.event(8, 10, &[2, 1]);
        stream.checkpoint(8, &homes);
        stream.phase(16, PHASE_VISIT_BACK);
        stream.event(16, 10, &[2, 0]);
        for agent in 0..3 {
            stream.output(16, agent, 0);
        }
        stream.checkpoint(16, &homes);
        let bytes = stream.finish();
        let result = ResultData {
            positions: homes.to_vec(),
            statuses: vec![0; 3],
            homes: vec![2, 1, 0],
            termination_code: 0,
            rounds: 16,
            moves: 20,
            probes: 10,
            render_record_count: 0,
            render_truncated: false,
            render_bytes: bytes.clone(),
            group_bytes: Vec::new(),
            outputs: vec![0, 0, 0],
            rendezvous: None,
            visible_ids: Vec::new(),
            walk_frames: Vec::new(),
        };
        (bytes, result)
    }

    /// MIS's stream for a path 0-1-2 cut short: the root is black at once,
    /// a tree edge is added to node 1, and ID 2 scans port 0 (the test's homes are the
    /// positions, so node 0 has one port).
    fn mis_stream() -> (Vec<u8>, ResultData) {
        let mut stream = Stream::new();
        stream.phase(0, PHASE_START);
        // Output kind 1: agent 0 is black.
        stream.event(0, 8, &[0]);
        stream.bytes.extend([1, 1]);
        stream.checkpoint(0, &[0, 0, 0]);
        stream.phase(1, PHASE_MOVEMENT);
        stream.event(1, 5, &[0, 1, 0, 1]);
        stream.bytes.extend([1, 0, 0, 1, 0, 0]);
        stream.checkpoint(1, &[0, 1, 0]);
        stream.phase(2, PHASE_SCAN_OUT);
        // Agent 1 steps from its home, node 1, to node 0 through port 0.
        stream.event(2, 1, &[1, 1, 0]);
        stream.bytes.extend([0, 0, 1, 0, 0]);
        stream.checkpoint(2, &[0, 0, 0]);
        let bytes = stream.finish();
        let result = ResultData {
            positions: vec![0, 0, 0],
            statuses: vec![0; 3],
            homes: vec![0, 0, 0],
            termination_code: 1,
            rounds: 2,
            moves: 2,
            probes: 1,
            render_record_count: 0,
            render_truncated: false,
            render_bytes: bytes.clone(),
            group_bytes: Vec::new(),
            outputs: Vec::new(),
            rendezvous: None,
            visible_ids: Vec::new(),
            walk_frames: Vec::new(),
        };
        (bytes, result)
    }

    #[test]
    fn an_mis_general_trace_takes_tree_edges_from_the_walk_only() {
        let (bytes, result) = mis_stream();
        let (frames, understood) = read_trace(&bytes, &[0, 0, 0], &result, mis_general_view::KEY);
        assert!(understood);
        let last = frames.last().unwrap();
        assert!(!last.tree_edges.is_empty());
        assert!(!last.colours.is_empty());
        assert!(frames
            .iter()
            .all(|frame| frame.depths.is_empty() && frame.parents.is_empty()));
    }

    #[test]
    fn mis_without_trace_still_colours_the_final_graph() {
        let (_, mut result) = mis_stream();
        result.outputs = vec![1, 0, 1];
        let (frames, understood) = read_trace(&[], &[0, 0, 0], &result, "mis");
        assert!(understood);
        let last = frames.last().unwrap();
        assert_eq!(last.colours, [1, 0, 1]);
        assert!(last.leaders.is_empty() && last.minimums.is_empty());
    }

    #[test]
    fn an_mis_trace_carries_colours_tree_edges_and_the_scanner() {
        let (bytes, result) = mis_stream();
        let (frames, understood) = read_trace(&bytes, &[0, 0, 0], &result, "mis");
        assert!(understood);
        let at = |step: u64| frames.iter().rev().find(|f| f.step == step).unwrap();
        assert_eq!(at(0).colours, vec![1, -1, -1]);
        assert!(at(0).tree_edges.is_empty());
        assert_eq!(at(1).tree_edges, vec![(0, 1)]);
        assert_eq!(at(2).tree_edges, vec![(0, 1)]);
        assert_eq!(at(2).scan, Some((1, 0)));
        // Without the MIS flag the colour output is not understood, and the
        // tree edge changes nothing (RootedDisp's playback is as it was).
        assert!(!read_trace(&bytes, &[0, 0, 0], &result, "").1);
        let graph = make_graph_params("path", 3, 3, 2, 0, 1);
        let notes = mis_notes(&frames, &graph);
        let note = |step: u64| {
            let index = frames.iter().rposition(|f| f.step == step).unwrap();
            notes[index].clone()
        };
        assert!(note(0).contains("ID 1 turns black"), "{}", note(0));
        // Frames with the homes a real run has: -1 until an agent settles.
        let walking = Frame {
            positions: vec![0, 0],
            statuses: vec![1, 1],
            homes: vec![-1, -1],
            ..Frame::default()
        };
        let settled = Frame {
            step: 1,
            positions: vec![1, 0],
            statuses: vec![0, 1],
            homes: vec![1, -1],
            phase: Some(PHASE_MOVEMENT),
            ..Frame::default()
        };
        let notes = mis_notes(&[walking, settled], &graph);
        assert_eq!(
            notes[1],
            "Round 1 \u{b7} movement \u{b7} ID 1 settles at node 1"
        );
        assert!(
            note(2).contains("ID 2 scans port 0 (port 1 of 1), out"),
            "{}",
            note(2)
        );
    }

    #[test]
    fn the_mis_round_bound_is_the_formula_of_the_module() {
        // A path of n nodes from an end: 8(n-1) - 2n + 2 - 2.
        let graph = make_graph_params("path", 5, 3, 2, 0, 1);
        assert_eq!(mis_round_bound(&graph, 0), 8 * 4 - 10 + 2 - 2);
        assert_eq!(mis_round_bound(&graph, 2), 8 * 4 - 10 + 2 - 4);
    }
    /// The BFS problem page's example, A–E = nodes 0–4 with ID 1 at A, 2 at
    /// C, 3 at E, 4 at B and 5 at D: the adoptions of rounds 2, 4 and 12 and
    /// the outputs of rounds 6, 12 and 18 in `docs/bfs-tree.md`.
    fn bfs_stream() -> (Vec<u8>, ResultData) {
        let homes = [0, 2, 4, 1, 3];
        let mut stream = Stream::new();
        stream.phase(0, PHASE_START);
        stream.checkpoint(0, &homes);
        stream.phase(2, PHASE_VISIT_BACK);
        stream.tree_edge(2, [0, 3, 0, 1], [0, 0]);
        stream.checkpoint(2, &homes);
        stream.phase(4, PHASE_VISIT_BACK);
        stream.tree_edge(4, [0, 1, 0, 2], [1, 0]);
        stream.checkpoint(4, &homes);
        stream.phase(6, PHASE_VISIT_BACK);
        stream.tree_output(6, 0, 0, 2);
        stream.checkpoint(6, &homes);
        stream.phase(12, PHASE_VISIT_BACK);
        stream.tree_edge(12, [1, 2, 2, 4], [2, 0]);
        stream.tree_edge(12, [3, 4, 1, 3], [2, 0]);
        stream.tree_output(12, 1, 1, 1);
        stream.tree_output(12, 3, 1, 1);
        stream.checkpoint(12, &homes);
        stream.phase(18, PHASE_VISIT_BACK);
        stream.tree_output(18, 2, 2, 0);
        stream.tree_output(18, 4, 2, 0);
        stream.checkpoint(18, &homes);
        let bytes = stream.finish();
        let result = ResultData {
            positions: homes.to_vec(),
            statuses: vec![0; 5],
            homes: vec![0, 2, 4, 1, 3],
            termination_code: 0,
            rounds: 18,
            moves: 24,
            probes: 12,
            render_record_count: 0,
            render_truncated: false,
            render_bytes: bytes.clone(),
            group_bytes: Vec::new(),
            outputs: vec![0, -1, 2, 1, 0, 1, 2, 0, 0, 1, 0, 1, 2, 0, 0],
            rendezvous: None,
            visible_ids: Vec::new(),
            walk_frames: Vec::new(),
        };
        (bytes, result)
    }

    #[test]
    fn a_bfs_trace_carries_depths_parents_and_adoptions() {
        let (bytes, result) = bfs_stream();
        let (frames, understood) = read_trace(&bytes, &[0, 2, 4, 1, 3], &result, "");
        assert!(understood);
        let at = |step: u64| {
            frames
                .iter()
                .rev()
                .find(|frame| frame.step == step)
                .expect("a frame for the step")
                .clone()
        };
        // Round 2: B's agent (3) takes depth 1 with parent A (node 0).
        assert_eq!(at(2).adoptions, vec![(0, 3)]);
        assert_eq!(at(2).depths, vec![0, -1, -1, 1, -1]);
        assert_eq!(at(2).parents, vec![-1, -1, -1, 0, -1]);
        // Round 12: E's agent (2) under C (node 2), D's agent (4) under B.
        assert_eq!(at(12).adoptions, vec![(1, 2), (3, 4)]);
        assert_eq!(at(12).depths, vec![0, 1, 2, 1, 2]);
        assert_eq!(at(12).parents, vec![-1, 0, 2, 0, 1]);
        assert!(at(6).adoptions.is_empty());
        // A tree edge in a visit-back round rides on its checkpoint.
        assert_eq!(frames.iter().filter(|frame| frame.step == 2).count(), 2);

        let schedule = bfs_view::BfsSchedule {
            max_degree: 3,
            offset: 0,
        };
        let notes = bfs_view::notes(&frames, schedule, None);
        let note = |step: u64| {
            let index = frames.iter().rposition(|frame| frame.step == step).unwrap();
            notes[index].clone()
        };
        assert!(notes[0].starts_with("Start"));
        assert_eq!(
            note(12),
            "Round 12 \u{b7} phase 1 \u{b7} port 2 back \u{b7} depth-1 agents visit: ID 2, \
             ID 4 \u{b7} they halt, their children known \u{b7} ID 3 takes depth 2, parent ID \
             2, ID 5 takes depth 2, parent ID 4"
        );
    }

    #[test]
    fn a_rooted_disp_tree_edge_keeps_its_own_frame() {
        // Outside a visit-back round a tree edge is RootedDisp's, decoded as
        // before: its own frame, and no BFS depths or parents.
        let mut stream = Stream::new();
        stream.phase(0, PHASE_START);
        stream.checkpoint(0, &[0, 0]);
        stream.phase(1, PHASE_MOVEMENT);
        stream.tree_edge(1, [1, 0, 0, 1], [0, 0]);
        stream.checkpoint(1, &[0, 1]);
        let bytes = stream.finish();
        let result = ResultData {
            positions: vec![0, 1],
            statuses: vec![0; 2],
            homes: vec![0, 1],
            termination_code: 0,
            rounds: 1,
            moves: 1,
            probes: 0,
            render_record_count: 0,
            render_truncated: false,
            render_bytes: bytes.clone(),
            group_bytes: Vec::new(),
            outputs: Vec::new(),
            rendezvous: None,
            visible_ids: Vec::new(),
            walk_frames: Vec::new(),
        };
        let (frames, understood) = read_trace(&bytes, &[0, 0], &result, "");
        assert!(understood);
        assert_eq!(frames.iter().filter(|frame| frame.step == 1).count(), 3);
        assert!(frames
            .iter()
            .all(|frame| frame.depths.is_empty() && frame.parents.is_empty()));
    }

    #[test]
    fn a_leader_election_trace_carries_meetings_minimums_and_the_leader() {
        let (bytes, result) = election_stream();
        let (frames, understood) = read_trace(&bytes, &[2, 1, 0], &result, "");
        assert!(understood);
        let at = |step: u64| {
            frames
                .iter()
                .rev()
                .find(|frame| frame.step == step)
                .expect("a frame for the step")
        };
        assert_eq!(at(6).meetings, vec![(0, 1), (2, 1)]);
        assert!(at(6).minimums.is_empty(), "nobody's minimum changed yet");
        assert!(at(8).meetings.is_empty());
        assert_eq!(at(8).minimums, vec![0, 0, 1]);
        assert_eq!(at(16).minimums, vec![0, 0, 0]);
        assert_eq!(at(16).leaders, vec![0, 0, 0]);
        // A frame made from an event does not repeat the last round's meetings.
        let phase_frame = frames
            .iter()
            .find(|frame| frame.step == 8 && frame.phase == Some(PHASE_VISIT_BACK))
            .unwrap();
        assert!(phase_frame.meetings.is_empty());
    }

    #[test]
    fn every_phase_code_the_engine_writes_has_a_name() {
        // ccm-wasm's phase_code writes 0..=12; this crate cannot import it.
        for code in PHASE_MACRO_ROUND..=PHASE_VISIT_BACK {
            assert_ne!(phase_name(code), "unknown phase", "phase code {code}");
        }
        assert_eq!(phase_name(PHASE_VISIT_OUT), "visit out");
        assert_eq!(phase_name(PHASE_VISIT_BACK), "visit back");
    }

    #[test]
    fn election_notes_place_each_round_in_the_schedule() {
        let schedule = ElectionSchedule::new(3, 2, 0);
        assert_eq!(schedule.bits(), 2);
        assert_eq!(schedule.length(), 16);
        assert_eq!(schedule.position(0), None);
        assert_eq!(schedule.position(1), Some((1, 0, 0, true)));
        assert_eq!(schedule.position(6), Some((1, 1, 0, false)));
        assert_eq!(schedule.position(16), Some((2, 1, 1, false)));
        assert_eq!(
            ElectionSchedule::new(3, 2, 13).position(19),
            Some((1, 1, 0, false))
        );

        let (bytes, result) = election_stream();
        let frames = trace_frames(&bytes, &[2, 1, 0], &result);
        let notes = election_notes(&frames, schedule);
        assert!(notes[0].starts_with("Start"));
        let note = |step: u64| {
            let index = frames.iter().rposition(|frame| frame.step == step).unwrap();
            notes[index].clone()
        };
        assert_eq!(
            note(6),
            "Round 6 \u{b7} simulated round 1 of 2 \u{b7} block 2 of 2 (bit 2) \u{b7} port 0 back \
             \u{b7} visiting this block: ID 1, ID 3 \u{b7} ID 1 meets ID 2, ID 3 meets ID 2"
        );
        assert!(note(16).contains("simulated round 2 of 2"));
        assert!(note(16).ends_with("leader: ID 1 (agent 0), known to every agent"));
    }

    #[test]
    fn the_run_message_names_the_leader() {
        let (_, result) = election_stream();
        assert_eq!(elected_leader(&result.outputs), Some(0));
        assert_eq!(
            election_summary(&result.outputs, &result.homes),
            "Leader: ID 1 (agent 0) at node 2; all 3 agents output ID 1. \
             The last frame rings its node."
        );
        assert_eq!(
            election_summary(&[0], &[4]),
            "Leader: ID 1 (agent 0) at node 4; it is the only agent. The last frame rings its node."
        );
        assert!(election_summary(&[], &[]).starts_with("The run stopped before"));
        assert_eq!(elected_leader(&[0, 1, 0]), None);
        assert_eq!(
            election_summary(&[0, 1, 0], &[0, 1, 2]),
            "The agents output different leaders."
        );
    }

    #[test]
    fn the_dispersed_placement_puts_one_agent_on_each_node() {
        let config = Config {
            algorithm: "leader_election".to_owned(),
            family: "grid".to_owned(),
            placement: "dispersed".to_owned(),
            node_count: 12,
            agent_count: 12,
            seed: 7,
            round_limit: 500,
            grid_columns: 4,
            tree_branching: 2,
            bipartite_left: 0,
            trace_mode: "full".to_owned(),
            max_trace_records: 600,
            sample_every: 4,
            groups: 3,
            labels: Vec::new(),
            model: ModelConfig::default(),
        };
        let starts = start_nodes(&config);
        let distinct: BTreeSet<u32> = starts.iter().copied().collect();
        assert_eq!(distinct.len(), 12);
        assert_eq!(starts, start_nodes(&config));
    }

    #[test]
    fn tree_layout_puts_each_parent_above_and_between_its_children() {
        for branching in 2..=4 {
            let graph = make_graph_full("tree", 22, 2, branching, 42);
            let points = layout_for(&graph, 900.0, 600.0);
            for child in 1..22 {
                let parent = (child - 1) / branching;
                assert!(
                    points[parent].1 < points[child].1,
                    "k={branching}: parent {parent} must sit above child {child}"
                );
            }
            let neighbors = sorted_neighbors(&graph);
            for parent in 0..22 {
                let kids: Vec<usize> = neighbors[parent]
                    .iter()
                    .copied()
                    .filter(|&c| c > parent)
                    .collect();
                if kids.is_empty() {
                    continue;
                }
                let midpoint = (points[kids[0]].0 + points[kids[kids.len() - 1]].0) / 2.0;
                assert!(
                    (points[parent].0 - midpoint).abs() < 0.5,
                    "k={branching}: parent {parent} is not centred over its children"
                );
            }
        }
    }

    #[test]
    fn tree_layout_reads_structure_from_edges_not_node_numbering() {
        // Same tree, node numbering permuted: 0-2, 2-1, 2-3.  An index-based
        // layout would put 1 and 3 on different levels; the real structure has
        // them as siblings under 2.
        let graph = Graph {
            family: "tree".to_owned(),
            node_count: 4,
            edges: vec![0, 2, 2, 1, 2, 3],
            grid_columns: 2,
            tree_branching: 2,
        };
        let points = layout_for(&graph, 900.0, 600.0);
        assert!(points[0].1 < points[2].1, "0 is the root, 2 is its child");
        assert!(
            (points[1].1 - points[3].1).abs() < 0.5,
            "1 and 3 are siblings"
        );
        assert!(points[2].1 < points[1].1);
        let midpoint = (points[1].0 + points[3].0) / 2.0;
        assert!((points[2].0 - midpoint).abs() < 0.5);
    }

    #[test]
    fn tree_layout_stays_inside_the_canvas_and_separates_levels() {
        let graph = make_graph_full("tree", 30, 2, 3, 42);
        let points = layout_for(&graph, 900.0, 600.0);
        for (i, point) in points.iter().enumerate() {
            assert!(
                point.0 >= 0.0 && point.0 <= 900.0 && point.1 >= 0.0 && point.1 <= 600.0,
                "node {i} at {point:?} escaped the canvas"
            );
        }
        let levels: std::collections::BTreeSet<i64> =
            points.iter().map(|p| (p.1 * 10.0) as i64).collect();
        assert_eq!(levels.len(), 4, "30 nodes at k=3 form four levels");
    }

    fn span(points: &[(f64, f64)]) -> (f64, f64) {
        let xs: Vec<f64> = points.iter().map(|p| p.0).collect();
        let ys: Vec<f64> = points.iter().map(|p| p.1).collect();
        let max_x = xs.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let min_x = xs.iter().copied().fold(f64::INFINITY, f64::min);
        let max_y = ys.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let min_y = ys.iter().copied().fold(f64::INFINITY, f64::min);
        (max_x - min_x, max_y - min_y)
    }

    #[test]
    fn layouts_use_the_width_of_a_wide_canvas() {
        // Regression: every ring was sized by the shorter axis, so on a 2:1
        // canvas the graph occupied barely half the width and sat marooned in
        // the middle with a quarter of the canvas blank on either side.
        let (w, h) = (1000.0, 500.0);
        for family in ["cycle", "complete", "star", "tree", "grid", "random"] {
            let graph = make_graph_full(family, 24, 6, 2, 7);
            let (span_x, span_y) = span(&layout_for(&graph, w, h));
            assert!(
                span_x > w * 0.6,
                "{family} uses only {:.0}% of the width",
                span_x / w * 100.0
            );
            assert!(
                span_y > h * 0.5,
                "{family} uses only {:.0}% of the height",
                span_y / h * 100.0
            );
        }
    }

    #[test]
    fn a_force_directed_fit_is_stretched_only_within_the_limit() {
        // Filling the width must not turn into misreporting distance.
        let graph = make_graph_full("random", 40, 6, 2, 5);
        let (wide_x, wide_y) = span(&layout_for(&graph, 1600.0, 400.0));
        let box_ratio = 1600.0 / 400.0;
        let layout_ratio = (wide_x / wide_y) / box_ratio;
        assert!(
            layout_ratio <= 1.0 + f64::EPSILON,
            "layout is wider than its box"
        );
        let (square_x, square_y) = span(&layout_for(&graph, 800.0, 800.0));
        let anisotropy = (wide_x / wide_y) / (square_x / square_y);
        assert!(
            anisotropy <= STRETCH_LIMIT * 1.6,
            "stretched {anisotropy:.2}x versus a square canvas"
        );
    }

    #[test]
    fn ring_layouts_leave_room_for_the_labels_drawn_outside_them() {
        let graph = make_graph("cycle", 16, 2);
        let points = layout_for(&graph, 900.0, 600.0);
        let margin = 30.0_f64.max(900.0_f64.min(600.0) * 0.08);
        for (i, point) in points.iter().enumerate() {
            assert!(
                point.0 >= margin && point.0 <= 900.0 - margin,
                "node {i} at x={} is outside the margin",
                point.0
            );
            assert!(point.1 >= margin && point.1 <= 600.0 - margin);
        }
    }

    /// How far each point sits along its ring, as a fraction of the ring.
    /// Exactly 1.0 for every point on a common ellipse centred on the canvas.
    fn ellipse_residuals(points: &[(f64, f64)], w: f64, h: f64) -> Vec<f64> {
        let (cx, cy) = (w / 2.0, h / 2.0);
        let rx = points
            .iter()
            .map(|p| (p.0 - cx).abs())
            .fold(0.0_f64, f64::max);
        let ry = points
            .iter()
            .map(|p| (p.1 - cy).abs())
            .fold(0.0_f64, f64::max);
        points
            .iter()
            .map(|p| ((p.0 - cx) / rx).hypot((p.1 - cy) / ry))
            .collect()
    }

    #[test]
    fn star_layout_puts_the_hub_at_the_centre() {
        let graph = make_graph("star", 9, 2);
        let points = layout_for(&graph, 800.0, 600.0);
        assert_eq!(points[0], (400.0, 300.0));
        // The leaves ring the hub. The ring is an ellipse so that it fills a
        // canvas of any aspect, so evenness is checked against the ellipse
        // rather than against one radius.
        for (i, residual) in ellipse_residuals(&points[1..], 800.0, 600.0)
            .into_iter()
            .enumerate()
        {
            assert!(
                (residual - 1.0).abs() < 0.01,
                "leaf {i} is off the ring at {residual}"
            );
        }
        for (i, leaf) in points[1..].iter().enumerate() {
            assert!(
                (leaf.0 - 400.0).hypot(leaf.1 - 300.0) > 100.0,
                "leaf {i} sits on top of the hub"
            );
        }
    }

    #[test]
    fn cycle_and_complete_stay_regular_rings() {
        for family in ["cycle", "complete"] {
            for (w, h) in [(800.0, 600.0), (1400.0, 500.0), (500.0, 900.0)] {
                let graph = make_graph(family, 8, 2);
                let points = layout_for(&graph, w, h);
                for (i, residual) in ellipse_residuals(&points, w, h).into_iter().enumerate() {
                    assert!(
                        (residual - 1.0).abs() < 0.01,
                        "{family} at {w}x{h}: node {i} is off the ring at {residual}"
                    );
                }
            }
        }
    }

    fn stub_measure(label: &str) -> f64 {
        label.len() as f64 * 6.0
    }

    #[test]
    fn every_port_of_a_path_is_labelled_exactly_once() {
        let graph = make_graph("path", 6, 2);
        let points: Vec<(f64, f64)> = (0..6).map(|i| (60.0 + i as f64 * 90.0, 200.0)).collect();
        let (chips, dropped) =
            resolve_port_overlaps(port_chips(&graph, &points, 9.0, &[0; 6], &stub_measure));
        // Two endpoints with one port, four interior nodes with two.
        assert_eq!(dropped, 0);
        assert_eq!(chips.len(), 10);
        let mut labels: Vec<&str> = chips.iter().map(|c| c.label.as_str()).collect();
        labels.sort_unstable();
        assert_eq!(labels.iter().filter(|l| **l == "0").count(), 6);
        assert_eq!(labels.iter().filter(|l| **l == "1").count(), 4);
    }

    #[test]
    fn opposing_chips_on_one_edge_sit_on_opposite_sides_of_it() {
        // Regression: placing both chips on the edge line made them collide
        // head-on, and the greedy pass then deleted one port number from every
        // gap on a path graph.
        let graph = make_graph("path", 2, 2);
        let points = vec![(0.0, 0.0), (80.0, 0.0)];
        let chips = port_chips(&graph, &points, 9.0, &[0, 0], &stub_measure);
        assert_eq!(chips.len(), 2);
        assert!(
            chips[0].y * chips[1].y < 0.0,
            "chips must straddle the edge: {chips:?}"
        );
    }

    #[test]
    fn kept_chips_never_overlap() {
        let graph = make_graph("complete", 6, 2);
        let points: Vec<(f64, f64)> = (0..6)
            .map(|i| {
                let a = f64::from(i) * std::f64::consts::TAU / 6.0;
                (200.0 + a.cos() * 70.0, 200.0 + a.sin() * 70.0)
            })
            .collect();
        let (chips, _) =
            resolve_port_overlaps(port_chips(&graph, &points, 9.0, &[0; 6], &stub_measure));
        for (i, a) in chips.iter().enumerate() {
            for b in &chips[i + 1..] {
                assert!(
                    (a.x - b.x).abs() >= a.half_width + b.half_width + 2.0
                        || (a.y - b.y).abs() >= PORT_CHIP_HEIGHT + 2.0,
                    "overlapping chips survived: {a:?} {b:?}"
                );
            }
        }
    }

    #[test]
    fn chips_clear_the_agent_markers_drawn_around_a_node() {
        let graph = make_graph("path", 3, 2);
        let points = vec![(0.0, 0.0), (300.0, 0.0), (600.0, 0.0)];
        let busy = port_chips(&graph, &points, 9.0, &[0, 4, 0], &stub_measure);
        let middle: Vec<&PortChip> = busy
            .iter()
            .filter(|c| (c.x - 300.0).abs() < 150.0 && c.x != 0.0)
            .collect();
        let reach = agent_ring_extent(4, 9.0);
        for chip in middle {
            let d = (chip.x - 300.0).hypot(chip.y);
            assert!(
                d > reach,
                "chip at {d} intrudes on markers reaching {reach}"
            );
        }
    }

    #[test]
    fn imported_graphs_reject_invalid_endpoints_and_frame_dimensions() {
        let text = include_str!("../../../fixtures/browser_import_v1.json");
        let mut payload: ImportPayload = serde_json::from_str(text).unwrap();
        assert!(validate_import(&payload).is_ok());
        payload.graph.edges[0] = payload.graph.node_count as u32;
        assert!(validate_import(&payload)
            .unwrap_err()
            .contains("endpoint is outside"));
        payload.graph.edges[0] = 0;
        payload.frames[0].statuses.pop();
        assert!(validate_import(&payload)
            .unwrap_err()
            .contains("dimensions"));
    }

    #[test]
    fn a_crowded_random_walk_export_reimports_and_a_classic_one_does_not() {
        let text = include_str!("../../../fixtures/browser_import_v1.json");
        let mut payload: ImportPayload = serde_json::from_str(text).unwrap();
        let nodes = payload.graph.node_count;
        // More agents than nodes: refused for a classic run...
        payload.config.agent_count = nodes + 2;
        payload.starts = vec![0; nodes + 2];
        payload.result.positions = vec![0; nodes + 2];
        payload.result.statuses = vec![1; nodes + 2];
        payload.result.homes = vec![-1; nodes + 2];
        for frame in &mut payload.frames {
            frame.positions = vec![0; nodes + 2];
            frame.statuses = vec![1; nodes + 2];
            frame.homes = vec![-1; nodes + 2];
        }
        assert!(validate_import(&payload)
            .unwrap_err()
            .contains("more agents than nodes only for"));
        // ...and accepted for a random-walk run that allowed it.
        payload.config.algorithm = "random_walk".to_owned();
        payload.config.model.crowded = true;
        assert_eq!(validate_import(&payload), Ok(()));
        // Still not without the opt-in, and never zero agents.
        payload.config.model.crowded = false;
        assert!(validate_import(&payload).is_err());
        payload.config.model.crowded = true;
        payload.config.agent_count = 0;
        assert!(validate_import(&payload).is_err());
    }

    #[test]
    fn dense_graphs_are_refused_before_their_edges_are_built() {
        // 10,000 bipartite nodes would be 25 million edges.
        assert_eq!(edge_bound("bipartite", 10_000, 0), 25_000_000);
        assert!(edge_bound("bipartite", 10_000, 0) > MAX_BROWSER_EDGES);
        let refused = make_graph_params("bipartite", 10_000, 5, 2, 0, 42);
        assert!(refused.edges.is_empty(), "no edge was materialized");
        assert!(make_graph_params("complete", 5_000, 5, 2, 0, 1)
            .edges
            .is_empty());
        // Within the budget, the same family builds.
        let ok = make_graph_params("bipartite", 40, 5, 2, 0, 42);
        assert_eq!(ok.edges.len() / 2, 20 * 20);
        assert_eq!(make_graph("complete", 100, 5).edges.len() / 2, 4_950);
        // Sparse families stay cheap at the largest size the page accepts.
        for family in ["path", "cycle", "star", "tree", "balanced_tree", "random"] {
            assert!(
                edge_bound(family, 10_000, 0) <= MAX_BROWSER_EDGES,
                "{family}"
            );
        }
        assert_eq!(edge_bound("hypercube", 8, 0), 12);
        assert_eq!(edge_bound("hypercube", 7, 0), 0);
    }

    #[test]
    fn the_bipartite_split_is_configurable_like_the_native_family() {
        // Even split by default (native `bipartite`): 5 + 5 is 25 edges.
        assert_eq!(
            make_graph_params("bipartite", 10, 5, 2, 0, 1).edges.len() / 2,
            25
        );
        // `bipartite:3`: 3 + 7 is 21 edges, the left side being nodes 0..3.
        let graph = make_graph_params("bipartite", 10, 5, 2, 3, 1);
        assert_eq!(graph.edges.len() / 2, 21);
        assert!(graph
            .edges
            .chunks_exact(2)
            .all(|edge| edge[0] < 3 && edge[1] >= 3));
        // Odd sizes split as native does: left = n / 2.
        assert_eq!(
            make_graph_params("bipartite", 7, 5, 2, 0, 1).edges.len() / 2,
            3 * 4
        );
    }

    #[test]
    fn a_balanced_tree_must_be_perfect_like_the_native_family() {
        // 1 + 2 + 4 + 8 = 15 is perfect for branching 2; 14 is not.
        assert!(is_perfect_tree_size(15, 2));
        assert!(!is_perfect_tree_size(14, 2));
        assert!(is_perfect_tree_size(13, 3));
        assert!(is_perfect_tree_size(1, 2));
        // 2^64 - 1 is perfect (1 + 2 + ... + 2^63); one less is not, and the walk
        // up to it must not overflow.
        assert!(is_perfect_tree_size(usize::MAX, 2));
        assert!(!is_perfect_tree_size(usize::MAX - 1, 2));
        assert_eq!(
            make_graph_params("balanced_tree", 15, 5, 2, 0, 1)
                .edges
                .len()
                / 2,
            14
        );
        assert!(
            make_graph_params("balanced_tree", 14, 5, 2, 0, 1)
                .edges
                .is_empty(),
            "an imperfect size builds nothing"
        );
        // `tree` still fills its last level partially, as native `tree:b`.
        assert_eq!(
            make_graph_params("tree", 14, 5, 2, 0, 1).edges.len() / 2,
            13
        );
        assert_eq!(perfect_tree_sizes(2), "3, 7, 15, 31, 63");
    }

    #[test]
    fn playback_keeps_records_that_do_not_change_positions() {
        let mut bytes = vec![1, 2, 0, 0];
        bytes.extend_from_slice(&2u32.to_le_bytes());
        for step in [1u64, 2] {
            bytes.push(2);
            bytes.extend_from_slice(&step.to_le_bytes());
            bytes.extend([0, 0]);
        }
        let result = ResultData {
            positions: vec![0],
            statuses: vec![1],
            homes: vec![-1],
            termination_code: 0,
            rounds: 2,
            moves: 0,
            probes: 0,
            render_record_count: 2,
            render_truncated: false,
            render_bytes: bytes,
            rendezvous: None,
            group_bytes: Vec::new(),
            outputs: Vec::new(),
            visible_ids: Vec::new(),
            walk_frames: Vec::new(),
        };
        let frames = trace_frames(&result.render_bytes, &[0], &result);
        assert_eq!(
            frames.iter().map(|frame| frame.step).collect::<Vec<_>>(),
            vec![0, 1, 2]
        );
    }

    #[test]
    fn decoded_frames_keep_the_phase_of_their_step() {
        // One PhaseStarted(helpers home = 10) event and one checkpoint, both at
        // step 1, for a single agent at node 0.
        let mut bytes = vec![1, 2, 0, 0];
        bytes.extend_from_slice(&2u32.to_le_bytes());
        bytes.push(2);
        bytes.extend_from_slice(&1u64.to_le_bytes());
        bytes.extend([0, 10]);
        bytes.push(3);
        bytes.extend_from_slice(&1u64.to_le_bytes());
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.extend([0, 1]);
        bytes.extend_from_slice(&0u32.to_le_bytes());
        let result = ResultData {
            positions: vec![0],
            statuses: vec![0],
            homes: vec![0],
            termination_code: 0,
            rounds: 1,
            moves: 0,
            probes: 0,
            render_record_count: 2,
            render_truncated: false,
            render_bytes: bytes,
            rendezvous: None,
            group_bytes: Vec::new(),
            outputs: Vec::new(),
            visible_ids: Vec::new(),
            walk_frames: Vec::new(),
        };
        let frames = trace_frames(&result.render_bytes, &[0], &result);
        let phases: Vec<Option<u8>> = frames.iter().map(|frame| frame.phase).collect();
        assert_eq!(phases, vec![None, Some(10), Some(10)]);
    }

    fn frame(step: u64, phase: u8, positions: &[u32], statuses: &[u8]) -> Frame {
        Frame {
            step,
            positions: positions.to_vec(),
            statuses: statuses.to_vec(),
            homes: vec![-1; positions.len()],
            label: None,
            phase: Some(phase),
            ..Frame::default()
        }
    }

    #[test]
    fn rooted_notes_number_probes_passes_and_moves() {
        // Agents 0 (settler at node 0), 1 (explorer), 2 (a_max).
        let frames = vec![
            frame(0, 9, &[0, 0, 0], &[0, 1, 1]),
            frame(1, 1, &[0, 1, 0], &[0, 1, 1]),
            frame(2, 2, &[0, 0, 0], &[0, 1, 1]),
            frame(3, 3, &[0, 1, 1], &[0, 0, 1]),
            frame(4, 1, &[0, 1, 0], &[0, 0, 1]),
            frame(5, 2, &[1, 1, 1], &[2, 0, 1]),
            frame(6, 1, &[1, 1, 2], &[2, 0, 1]),
            frame(7, 2, &[1, 1, 1], &[2, 0, 1]),
            frame(8, 10, &[0, 1, 1], &[0, 0, 1]),
            frame(9, 3, &[0, 1, 0], &[0, 0, 1]),
        ];
        let notes = frame_notes(&frames, "rooted");
        assert_eq!(notes[0], "Start");
        assert_eq!(
            notes[1],
            "Step 1 · Probe 1, pass 1 · probe out · no helpers"
        );
        assert_eq!(
            notes[3],
            "Step 3 · forward move · agent 1 settles at node 1"
        );
        assert_eq!(
            notes[4],
            "Step 4 · Probe 2, pass 1 · probe out · no helpers"
        );
        assert_eq!(
            notes[5],
            "Step 5 · Probe 2, pass 1 · probe back · 1 helper at node 1"
        );
        assert_eq!(
            notes[6],
            "Step 6 · Probe 2, pass 2 · probe out · 1 helper at node 1"
        );
        assert_eq!(notes[8], "Step 8 · Probe 2 · helpers home");
        assert_eq!(notes[9], "Step 9 · backward move to node 0");
        // Other algorithms get the phase name only.
        assert_eq!(frame_notes(&frames, "p1tree")[5], "Step 5 · probe back");
    }

    #[test]
    fn browser_v1_fixture_imports() {
        let payload: ImportPayload =
            serde_json::from_str(include_str!("../../../fixtures/browser_import_v1.json"))
                .expect("browser v1 fixture");
        assert_eq!(payload.schema, "ccm-browser-v1");
        assert_eq!(payload.graph.node_count, 2);
        assert_eq!(payload.frames.len(), 2);
        assert_eq!(payload.result.positions, vec![1]);
    }

    #[test]
    fn skipping_still_steps_keeps_moves_run_ends_and_marked_frames() {
        // Positions per frame: a move, three still frames, then a move.
        let frames: Vec<Frame> = [[0, 0], [1, 0], [1, 0], [1, 0], [1, 0], [1, 1]]
            .iter()
            .enumerate()
            .map(|(step, nodes)| Frame {
                step: step as u64,
                ..initial_frame(nodes)
            })
            .collect();
        let none = |_| false;
        let order: Vec<usize> = std::iter::successors(Some(0), |&i| {
            let next = next_frame(&frames, i, true, &none);
            (next != i).then_some(next)
        })
        .collect();
        assert_eq!(order, vec![0, 1, 4, 5]);
        assert_eq!(prev_frame(&frames, 5, true, &none), 4);
        assert_eq!(prev_frame(&frames, 4, true, &none), 1);
        assert_eq!(next_frame(&frames, 1, false, &none), 2);
        assert_eq!(prev_frame(&frames, 4, false, &none), 3);
        let at_three = |j| j == 3;
        assert_eq!(next_frame(&frames, 1, true, &at_three), 3);
        assert_eq!(prev_frame(&frames, 4, true, &at_three), 3);
        assert_eq!(next_frame(&frames, 5, true, &none), 5);
        assert_eq!(prev_frame(&frames, 0, true, &none), 0);
    }

    #[test]
    fn glides_ease_from_the_old_ring_to_the_new_one() {
        let glide = Glide {
            from: 0,
            started: 1000.0,
            duration: 200.0,
        };
        assert_eq!(glide_progress(&glide, 900.0), 0.0);
        assert_eq!(glide_progress(&glide, 1100.0), 0.5);
        assert_eq!(glide_progress(&glide, 5000.0), 1.0);
        assert_eq!(
            glide_progress(
                &Glide {
                    duration: 0.0,
                    ..glide
                },
                1000.0
            ),
            1.0
        );
        assert_eq!(ease(0.0), 0.0);
        assert_eq!(ease(0.5), 0.5);
        assert_eq!(ease(1.0), 1.0);
        assert!(ease(0.25) < 0.25 && ease(0.75) > 0.75);

        let points = [(0.0, 0.0), (100.0, 0.0)];
        let by_node = vec![vec![2], vec![0]];
        let ring = ring_positions(&by_node, &points, 4.0, 3);
        assert_eq!(ring[0], Some((110.0, 0.0)));
        assert_eq!(ring[1], None);
        assert_eq!(ring[2], Some((10.0, 0.0)));
        let pair = ring_positions(&[vec![0, 1], vec![]], &points, 4.0, 2);
        let (a, b) = (pair[0].unwrap(), pair[1].unwrap());
        assert!((a.0 - 11.0).abs() < 1e-9 && (b.0 + 11.0).abs() < 1e-9);
    }
}
