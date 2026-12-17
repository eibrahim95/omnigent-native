//! The Agents graph: one node per session, root at the top, each
//! sub-agent under its own parent, laid out as the official view lays it
//! out (`layoutTree`, `shell/subagentGraphLayout.ts:60-135`).

use std::collections::HashMap;

use super::model::{Activity, Child, MAX_DEPTH, Status, Tree};
use crate::server::wire::SessionStatus;

/// A node's size and the gaps between nodes (`NODE_WIDTH`, `NODE_HEIGHT`,
/// `HORIZONTAL_GAP`, `VERTICAL_GAP`, `subagentGraphLayout.ts:46-49`).
pub const NODE_WIDTH: f32 = 180.;
pub const NODE_HEIGHT: f32 = 60.;
const HORIZONTAL_GAP: f32 = 40.;
const VERTICAL_GAP: f32 = 30.;

/// The space kept around the graph when it is fitted (`fitViewOptions`,
/// `SubagentsGraphView.tsx:227`).
pub const FIT_PADDING: f32 = 0.3;
pub const MIN_ZOOM: f32 = 0.1;
pub const MAX_ZOOM: f32 = 3.;
/// One step of Zoom in or Zoom out (React Flow's `zoomIn`/`zoomOut`).
pub const ZOOM_STEP: f32 = 1.2;

const ERROR_CODE: &str = "omnigent.last_task_error_code";
const ERROR_MESSAGE: &str = "omnigent.last_task_error_message";

/// The root session as the graph's top node shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct Root {
    pub id: String,
    pub label: String,
    pub status: Status,
}

/// One placed node: its session, what it shows and where its top-left
/// corner sits, in graph units.
#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub id: String,
    pub label: String,
    pub status: Status,
    pub preview: Option<String>,
    /// The name of the node it hangs from; `None` for the root.
    pub parent: Option<String>,
    pub x: f32,
    pub y: f32,
}

/// A line from a parent's bottom to a child's top.
#[derive(Clone, Debug, PartialEq)]
pub struct Edge {
    pub parent: String,
    pub child: String,
    pub from: (f32, f32),
    pub to: (f32, f32),
    /// The child is working, which the line shows.
    pub working: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Graph {
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
}

/// The root's status from its snapshot (`sessionStatus`,
/// `shell/subagentStatus.ts:142-163`).
pub fn root_status(status: Option<SessionStatus>, labels: &HashMap<String, String>) -> Status {
    let plain = |activity| Status {
        activity,
        other: None,
        details: None,
    };
    match status {
        Some(SessionStatus::Running) => plain(Activity::Working),
        Some(SessionStatus::Failed) => {
            let code = labels.get(ERROR_CODE).map(String::as_str).unwrap_or("");
            if super::model::is_disconnect(code) {
                let details = labels
                    .get(ERROR_MESSAGE)
                    .and_then(|message| {
                        message.lines().map(str::trim).find(|line| !line.is_empty())
                    })
                    .map(str::to_owned);
                Status {
                    activity: Activity::Disconnected,
                    other: None,
                    details,
                }
            } else {
                plain(Activity::Failed)
            }
        }
        _ => plain(Activity::Idle),
    }
}

/// A sub-agent's name in the graph (`buildTree`,
/// `subagentGraphLayout.ts:160-176`): its task summary first.
pub fn label(child: &Child) -> String {
    if child.is_native() {
        return child.label();
    }
    child
        .task_summary
        .clone()
        .or_else(|| child.session_name.clone())
        .or_else(|| child.title.clone())
        .or_else(|| child.tool.clone())
        .unwrap_or_else(|| child.id.clone())
}

struct Branch {
    id: String,
    label: String,
    status: Status,
    preview: Option<String>,
    children: Vec<Branch>,
}

fn branch(tree: &Tree, child: &Child, depth: usize) -> Branch {
    let children = if depth >= MAX_DEPTH {
        Vec::new()
    } else {
        tree.children_of(&child.id)
            .map(|grandchild| branch(tree, grandchild, depth + 1))
            .collect()
    };
    Branch {
        id: child.id.clone(),
        label: label(child),
        status: child.status(),
        preview: child.last_message_preview.clone(),
        children,
    }
}

fn width(branch: &Branch) -> f32 {
    if branch.children.is_empty() {
        return NODE_WIDTH;
    }
    let total = branch.children.iter().map(width).sum::<f32>()
        + (branch.children.len() - 1) as f32 * HORIZONTAL_GAP;
    total.max(NODE_WIDTH)
}

fn place(branch: &Branch, parent: Option<&str>, center: f32, top: f32, graph: &mut Graph) {
    graph.nodes.push(Node {
        id: branch.id.clone(),
        label: branch.label.clone(),
        status: branch.status.clone(),
        preview: branch.preview.clone(),
        parent: parent.map(str::to_owned),
        x: center - NODE_WIDTH / 2.,
        y: top,
    });
    if branch.children.is_empty() {
        return;
    }
    let below = top + NODE_HEIGHT + VERTICAL_GAP;
    let total = branch.children.iter().map(width).sum::<f32>()
        + (branch.children.len() - 1) as f32 * HORIZONTAL_GAP;
    let mut start = center - total / 2.;
    for child in &branch.children {
        let child_width = width(child);
        let child_center = start + child_width / 2.;
        graph.edges.push(Edge {
            parent: branch.id.clone(),
            child: child.id.clone(),
            from: (center, top + NODE_HEIGHT),
            to: (child_center, below),
            working: child.status.activity == Activity::Working,
        });
        place(child, Some(&branch.label), child_center, below, graph);
        start += child_width + HORIZONTAL_GAP;
    }
}

/// The whole tree under `root`, laid out.
pub fn layout(tree: &Tree, root: &Root) -> Graph {
    let top = Branch {
        id: root.id.clone(),
        label: root.label.clone(),
        status: root.status.clone(),
        preview: None,
        children: tree
            .children_of(&tree.root)
            .map(|child| branch(tree, child, 1))
            .collect(),
    };
    let mut graph = Graph {
        nodes: Vec::new(),
        edges: Vec::new(),
    };
    place(&top, None, 0., 0., &mut graph);
    graph
}

impl Graph {
    /// The smallest rectangle holding every node: left, top, width,
    /// height.
    pub fn bounds(&self) -> (f32, f32, f32, f32) {
        let left = self
            .nodes
            .iter()
            .map(|node| node.x)
            .fold(f32::MAX, f32::min);
        let top = self
            .nodes
            .iter()
            .map(|node| node.y)
            .fold(f32::MAX, f32::min);
        let right = self
            .nodes
            .iter()
            .map(|node| node.x + NODE_WIDTH)
            .fold(f32::MIN, f32::max);
        let bottom = self
            .nodes
            .iter()
            .map(|node| node.y + NODE_HEIGHT)
            .fold(f32::MIN, f32::max);
        if self.nodes.is_empty() {
            return (0., 0., NODE_WIDTH, NODE_HEIGHT);
        }
        (left, top, right - left, bottom - top)
    }
}

/// How the graph sits in its viewport: a zoom and the screen offset of the
/// graph's origin.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub zoom: f32,
    pub x: f32,
    pub y: f32,
}

/// The view that fits `graph` in a `width` by `height` viewport, centred,
/// with [`FIT_PADDING`] around it (React Flow's `getViewportForBounds`).
pub fn fit(graph: &Graph, width: f32, height: f32) -> View {
    let (left, top, graph_width, graph_height) = graph.bounds();
    let zoom_x = width / (graph_width * (1. + FIT_PADDING));
    let zoom_y = height / (graph_height * (1. + FIT_PADDING));
    let zoom = zoom_x.min(zoom_y).clamp(MIN_ZOOM, MAX_ZOOM);
    View {
        zoom,
        x: width / 2. - (left + graph_width / 2.) * zoom,
        y: height / 2. - (top + graph_height / 2.) * zoom,
    }
}

/// `view` zoomed by `factor` about the viewport's centre.
pub fn zoomed(view: View, factor: f32, width: f32, height: f32) -> View {
    let zoom = (view.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
    let scale = zoom / view.zoom;
    let (cx, cy) = (width / 2., height / 2.);
    View {
        zoom,
        x: cx - (cx - view.x) * scale,
        y: cy - (cy - view.y) * scale,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn tree() -> Tree {
        let mut tree = Tree::new("root");
        tree.loaded(&[
            json!({"id": "a", "parent_session_id": "root", "task_summary": "A"}),
            json!({"id": "b", "parent_session_id": "root", "task_summary": "B", "busy": true}),
            json!({"id": "a1", "parent_session_id": "a", "task_summary": "A1"}),
            json!({"id": "a1x", "parent_session_id": "a1", "task_summary": "A1x"}),
        ]);
        tree
    }

    fn root() -> Root {
        Root {
            id: "root".into(),
            label: "main".into(),
            status: root_status(None, &HashMap::new()),
        }
    }

    #[test]
    fn each_edge_joins_a_child_to_its_own_parent() {
        let graph = layout(&tree(), &root());
        let edges: Vec<(&str, &str)> = graph
            .edges
            .iter()
            .map(|edge| (edge.parent.as_str(), edge.child.as_str()))
            .collect();
        assert_eq!(
            edges,
            [("root", "a"), ("a", "a1"), ("a1", "a1x"), ("root", "b")]
        );
        assert_eq!(graph.nodes.len(), 5);
        assert!(
            graph
                .edges
                .iter()
                .any(|edge| edge.child == "b" && edge.working)
        );
    }

    #[test]
    fn children_sit_one_level_below_their_parent_and_side_by_side() {
        let graph = layout(&tree(), &root());
        let at = |id: &str| graph.nodes.iter().find(|node| node.id == id).unwrap();
        assert_eq!(at("root").y, 0.);
        assert_eq!(at("a").y, NODE_HEIGHT + VERTICAL_GAP);
        assert_eq!(at("a1x").y, 3. * (NODE_HEIGHT + VERTICAL_GAP));
        assert_eq!(at("b").x - at("a").x, NODE_WIDTH + HORIZONTAL_GAP);
        assert_eq!(
            at("root").x + NODE_WIDTH / 2.,
            (at("a").x + at("b").x) / 2. + NODE_WIDTH / 2.
        );
    }

    #[test]
    fn a_root_alone_fits_at_most_three_times_its_size() {
        let mut empty = Tree::new("root");
        empty.loaded(&[]);
        let graph = layout(&empty, &root());
        assert_eq!(graph.nodes.len(), 1);
        let view = fit(&graph, 2000., 2000.);
        assert_eq!(view.zoom, MAX_ZOOM);
        let view = fit(&graph, 468., 800.);
        assert!((view.zoom - 2.).abs() < 0.01);
        let zoomed = zoomed(view, ZOOM_STEP, 468., 800.);
        assert!((zoomed.zoom - 2.4).abs() < 0.01);
    }
}
