//! Interactive Scene Studio — clickable hotspot state machine (`SceneNode`,
//! `HotspotRect`, `StateTransition`) plus standalone JSON and self-contained HTML5
//! showcase exporters.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

/// Action executed when the viewer clicks a scene hotspot.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum HotspotAction {
    GoToNode { target_id: String },
    OpenUrl { url: String },
    EmitEvent { name: String, payload: String },
    ToggleFlag { flag: String },
}

/// Normalized clickable hotspot rectangle (`0.0..=1.0`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HotspotRect {
    pub id: String,
    pub label: String,
    pub x_norm: f32,
    pub y_norm: f32,
    pub w_norm: f32,
    pub h_norm: f32,
    pub action: HotspotAction,
    #[serde(default)]
    pub tooltip: String,
}

impl HotspotRect {
    /// Returns true if normalized pointer coordinates `(x, y)` fall inside this hotspot.
    pub fn hit_test(&self, x: f32, y: f32) -> bool {
        x >= self.x_norm && x <= self.x_norm + self.w_norm && y >= self.y_norm && y <= self.y_norm + self.h_norm
    }
}

/// Interactive screen/scene node containing copy, backdrop color, and hotspots.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SceneNode {
    pub id: String,
    pub title: String,
    pub description: String,
    pub background_rgb: [u8; 3],
    pub hotspots: Vec<HotspotRect>,
    #[serde(default)]
    pub auto_advance_sec: Option<f32>,
    #[serde(default)]
    pub auto_advance_target: Option<String>,
}

/// Recorded transition executed by the runtime state machine.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StateTransition {
    pub from_node: String,
    pub hotspot_id: String,
    pub to_node: String,
    pub event_emitted: Option<String>,
    pub step: usize,
}

/// Full serializable interactive scene graph.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct InteractiveSceneGraph {
    pub title: String,
    pub start_node: String,
    pub nodes: Vec<SceneNode>,
}

impl Default for InteractiveSceneGraph {
    fn default() -> Self {
        Self {
            title: "CoCut Interactive Product Tour".into(),
            start_node: "intro".into(),
            nodes: vec![
                SceneNode {
                    id: "intro".into(),
                    title: "Welcome to CoCut 1.0".into(),
                    description: "Click a hotspot to explore the timeline engine or 3D commercial stage.".into(),
                    background_rgb: [0x14, 0x18, 0x22],
                    hotspots: vec![
                        HotspotRect {
                            id: "go_stage".into(),
                            label: "Open 3D Stage".into(),
                            x_norm: 0.14,
                            y_norm: 0.62,
                            w_norm: 0.30,
                            h_norm: 0.16,
                            action: HotspotAction::GoToNode { target_id: "stage".into() },
                            tooltip: "Jump to the glossy product showcase".into(),
                        },
                        HotspotRect {
                            id: "toggle_notes".into(),
                            label: "Toggle Notes".into(),
                            x_norm: 0.54,
                            y_norm: 0.62,
                            w_norm: 0.30,
                            h_norm: 0.16,
                            action: HotspotAction::ToggleFlag { flag: "notes_visible".into() },
                            tooltip: "Flip director annotations".into(),
                        },
                    ],
                    auto_advance_sec: None,
                    auto_advance_target: None,
                },
                SceneNode {
                    id: "stage".into(),
                    title: "3D Product Commercial Stage".into(),
                    description: "Orbital sweeps, dual rim lights, and glossy floor reflections ready for export.".into(),
                    background_rgb: [0x1B, 0x20, 0x2B],
                    hotspots: vec![HotspotRect {
                        id: "back_intro".into(),
                        label: "Back to Intro".into(),
                        x_norm: 0.32,
                        y_norm: 0.65,
                        w_norm: 0.36,
                        h_norm: 0.16,
                        action: HotspotAction::GoToNode { target_id: "intro".into() },
                        tooltip: "Return to tour start".into(),
                    }],
                    auto_advance_sec: None,
                    auto_advance_target: None,
                },
            ],
        }
    }
}

/// Deterministic runtime state machine executing an `InteractiveSceneGraph`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct InteractiveSceneRuntime {
    pub graph: InteractiveSceneGraph,
    pub current_node: String,
    pub elapsed_in_node_sec: f32,
    pub flags: BTreeMap<String, bool>,
    pub history: Vec<StateTransition>,
    pub back_stack: Vec<String>,
}

impl InteractiveSceneRuntime {
    /// Construct a runtime positioned at `graph.start_node`.
    pub fn new(graph: InteractiveSceneGraph) -> Self {
        let current_node = graph.start_node.clone();
        Self {
            graph,
            current_node,
            elapsed_in_node_sec: 0.0,
            flags: BTreeMap::new(),
            history: Vec::new(),
            back_stack: Vec::new(),
        }
    }

    /// Look up the currently active `SceneNode`.
    pub fn active_node(&self) -> Option<&SceneNode> {
        self.graph.nodes.iter().find(|n| n.id == self.current_node)
    }

    /// Handle a normalized pointer click `(x_norm, y_norm)`.
    pub fn click_at(&mut self, x_norm: f32, y_norm: f32) -> Option<StateTransition> {
        let hit_id = self
            .active_node()?
            .hotspots
            .iter()
            .find(|h| h.hit_test(x_norm, y_norm))
            .map(|h| h.id.clone())?;
        self.trigger_hotspot(&hit_id)
    }

    /// Execute a hotspot action by id and append a `StateTransition`.
    pub fn trigger_hotspot(&mut self, hotspot_id: &str) -> Option<StateTransition> {
        let action = self
            .active_node()?
            .hotspots
            .iter()
            .find(|h| h.id == hotspot_id)?
            .action
            .clone();
        let from_node = self.current_node.clone();
        let mut to_node = from_node.clone();
        let mut event_emitted = None;

        match action {
            HotspotAction::GoToNode { target_id } => {
                if self.graph.nodes.iter().any(|n| n.id == target_id) {
                    self.back_stack.push(from_node.clone());
                    self.current_node = target_id.clone();
                    self.elapsed_in_node_sec = 0.0;
                    to_node = target_id;
                }
            }
            HotspotAction::OpenUrl { url } => {
                event_emitted = Some(format!("open_url:{url}"));
            }
            HotspotAction::EmitEvent { name, payload } => {
                event_emitted = Some(format!("{name}:{payload}"));
            }
            HotspotAction::ToggleFlag { flag } => {
                let next = !self.flags.get(&flag).copied().unwrap_or(false);
                self.flags.insert(flag.clone(), next);
                event_emitted = Some(format!("flag:{flag}={next}"));
            }
        }

        let transition = StateTransition {
            from_node,
            hotspot_id: hotspot_id.to_string(),
            to_node,
            event_emitted,
            step: self.history.len() + 1,
        };
        self.history.push(transition.clone());
        Some(transition)
    }

    /// Advance node timer and fire `auto_advance_target` when elapsed.
    pub fn tick(&mut self, dt_sec: f32) -> Option<StateTransition> {
        self.elapsed_in_node_sec += dt_sec.max(0.0);
        let node = self.active_node()?;
        let limit = node.auto_advance_sec?;
        let target = node.auto_advance_target.clone()?;
        if self.elapsed_in_node_sec < limit || !self.graph.nodes.iter().any(|n| n.id == target) {
            return None;
        }
        let from_node = self.current_node.clone();
        self.back_stack.push(from_node.clone());
        self.current_node = target.clone();
        self.elapsed_in_node_sec = 0.0;
        let tr = StateTransition {
            from_node,
            hotspot_id: "__auto__".into(),
            to_node: target,
            event_emitted: Some("auto_advance".into()),
            step: self.history.len() + 1,
        };
        self.history.push(tr.clone());
        Some(tr)
    }

    /// Return to the previous node if history exists.
    pub fn go_back(&mut self) -> bool {
        let Some(prev) = self.back_stack.pop() else { return false };
        self.current_node = prev;
        self.elapsed_in_node_sec = 0.0;
        true
    }

    /// Validate graph integrity (start exists, unique ids, valid GoTo targets).
    pub fn validate(&self) -> Vec<String> {
        validate_scene_graph(&self.graph)
    }
}

/// Validate a scene graph and return human-readable issues (empty when clean).
pub fn validate_scene_graph(graph: &InteractiveSceneGraph) -> Vec<String> {
    let mut issues = Vec::new();
    let mut ids = BTreeSet::new();
    for node in &graph.nodes {
        if !ids.insert(node.id.as_str()) {
            issues.push(format!("duplicate node id `{}`", node.id));
        }
    }
    if !ids.contains(graph.start_node.as_str()) {
        issues.push(format!("start_node `{}` does not exist", graph.start_node));
    }
    for node in &graph.nodes {
        for hs in &node.hotspots {
            if let HotspotAction::GoToNode { target_id } = &hs.action
                && !ids.contains(target_id.as_str())
            {
                issues.push(format!("hotspot `{}` in `{}` points to missing node `{target_id}`", hs.id, node.id));
            }
        }
        if let Some(target) = &node.auto_advance_target
            && !ids.contains(target.as_str())
        {
            issues.push(format!("node `{}` auto_advance_target `{target}` missing", node.id));
        }
    }
    issues
}

/// Export an interactive scene graph as formatted standalone JSON.
pub fn export_scene_json(graph: &InteractiveSceneGraph) -> Result<String, String> {
    serde_json::to_string_pretty(graph).map_err(|e| e.to_string())
}

/// Export a self-contained single-file HTML5 showcase with clickable hotspots.
pub fn export_scene_html5(graph: &InteractiveSceneGraph) -> String {
    let safe_title = escape_html(&graph.title);
    let data_json = serde_json::to_string(graph)
        .unwrap_or_else(|_| "{}".into())
        .replace("</", "<\\/");
    let template = r##"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width,initial-scale=1" />
<title>__TITLE__</title>
<style>
  body { margin:0; background:#0D0F14; color:#ECEFF4; font-family:system-ui,-apple-system,sans-serif; display:grid; place-items:center; min-height:100vh; }
  .stage { position:relative; width:min(92vw,960px); aspect-ratio:16/9; border-radius:16px; border:1px solid #2A303C; overflow:hidden; box-shadow:0 24px 64px rgba(0,0,0,.55); padding:32px; box-sizing:border-box; transition:background .25s ease; }
  .hs { position:absolute; border:1px solid #4C82C9; background:rgba(76,130,201,.22); color:#F4F7FB; border-radius:10px; font-weight:600; cursor:pointer; }
  .hs:hover { background:rgba(76,130,201,.38); }
  .meta { position:absolute; bottom:16px; left:24px; font-size:12px; color:#95A0B2; }
</style>
</head>
<body>
<div id="stage" class="stage"></div>
<script id="scene-data" type="application/json">__JSON__</script>
<script>
const graph = JSON.parse(document.getElementById('scene-data').textContent);
let current = graph.start_node;
const flags = {};
function render() {
  const node = graph.nodes.find(n => n.id === current) || graph.nodes[0];
  const stage = document.getElementById('stage');
  if (!node) return;
  const [r,g,b] = node.background_rgb;
  stage.style.background = `rgb(${r},${g},${b})`;
  stage.replaceChildren();
  const h = document.createElement('h1'); h.textContent = node.title; stage.appendChild(h);
  const p = document.createElement('p'); p.textContent = node.description; stage.appendChild(p);
  for (const hs of node.hotspots) {
    const btn = document.createElement('button');
    btn.className = 'hs';
    btn.textContent = hs.label;
    btn.title = hs.tooltip || hs.label;
    btn.style.left = (hs.x_norm * 100) + '%';
    btn.style.top = (hs.y_norm * 100) + '%';
    btn.style.width = (hs.w_norm * 100) + '%';
    btn.style.height = (hs.h_norm * 100) + '%';
    btn.onclick = () => {
      if (hs.action.type === 'go-to-node') { current = hs.action.target_id; render(); }
      else if (hs.action.type === 'toggle-flag') { flags[hs.action.flag] = !flags[hs.action.flag]; render(); }
      else if (hs.action.type === 'open-url') { window.open(hs.action.url, '_blank', 'noopener'); }
    };
    stage.appendChild(btn);
  }
  const meta = document.createElement('div');
  meta.className = 'meta';
  meta.textContent = `Node: ${node.id} | Flags: ${JSON.stringify(flags)}`;
  stage.appendChild(meta);
}
render();
</script>
</body>
</html>"##;
    template
        .replace("__TITLE__", &safe_title)
        .replace("__JSON__", &data_json)
}

fn escape_html(raw: &str) -> String {
    raw.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}
