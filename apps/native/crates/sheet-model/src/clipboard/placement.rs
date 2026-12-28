use std::collections::{BTreeMap, HashMap, HashSet};

use super::Layers;
use crate::frames::{DeviceFrame, FRAME_GAP, px};
use crate::{Document, ElementNode, Instance, Namespace, Node, NodeId, Operation, Override, ops::NodePatch};

pub struct CopyPlan {
    pub operations: Vec<Operation>,
    pub roots: Vec<NodeId>,
    pub mapping: HashMap<NodeId, NodeId>,
    pub board_sources: Vec<NodeId>,
}

/// Used pixel offsets for a frame copy. Keep both edges of stretched frames.
pub struct CopyInsets {
    pub left: Option<f64>,
    pub top: Option<f64>,
    pub right: Option<f64>,
    pub bottom: Option<f64>,
}

pub fn layer_style_operation(instance: Option<&Instance>, id: &str, styles: crate::PropsPatch) -> Option<Operation> {
    let Some(instance) = instance else {
        return Some(Operation::NodePatch { id: id.into(), patch: NodePatch::Element { tag: None, attributes: BTreeMap::new(), styles } });
    };
    let mut value = instance.overrides.get(id).cloned().unwrap_or_else(|| Override::CustomProperties { properties: BTreeMap::new() });
    match &mut value {
        Override::Attributes { properties, .. } | Override::CustomProperties { properties } => {
            properties.extend(styles.into_iter().map(|(k, v)| (k.to_string(), v)));
        }
        Override::Text { .. } => return None,
    }
    Some(Operation::InstanceSetOverride { instance_id: instance.id.clone(), id: id.into(), value })
}

fn pixels(e: &ElementNode, key: &str) -> Option<f64> {
    let value = e.styles.get(key)?.trim();
    value.strip_suffix("px").unwrap_or(value).parse::<f64>().ok().filter(|v| v.is_finite())
}

struct Board<'a> {
    id: &'a str,
    left: f64,
    top: f64,
    width: f64,
    height: f64,
    outset: f64,
    upper: f64,
    lower: f64,
}

impl<'a> Board<'a> {
    fn of(node: &'a Node, container: bool) -> Option<Self> {
        let e = node.as_element()?;
        let device = DeviceFrame::of(node);
        let clipped = matches!(e.styles.get("overflow").map(String::as_str), Some("hidden" | "clip"));
        let painted_box = container && (e.styles.contains_key("background") || e.styles.contains_key("background-color"));
        if e.namespace != Namespace::Html || e.styles.get("position")?.trim() != "absolute" || !(device.is_some() || clipped || painted_box) {
            return None;
        }
        let width = pixels(e, "width").or_else(|| device.map(|d| d.preset.width))?;
        let height = pixels(e, "height").or_else(|| device.map(|d| d.preset.height))?;
        let [outset, upper, lower] = device.map_or([0.; 3], |d| d.outsets(width, height));
        (width > 0. && height > 0.).then(|| Self {
            id: &e.id,
            left: pixels(e, "left").unwrap_or_default(),
            top: pixels(e, "top").unwrap_or_default(),
            width,
            height,
            outset, upper, lower,
        })
    }
}

fn board_shift(doc: &Document, parent: &Option<NodeId>, boards: &[Board<'_>]) -> Result<(f64, f64), String> {
    let left = boards.iter().map(|b| b.left).fold(f64::INFINITY, f64::min);
    let top = boards.iter().map(|b| b.top).fold(f64::INFINITY, f64::min);
    let start = boards.iter().map(|b| b.left - b.outset).fold(left, f64::min);
    if let Some(page) = parent.as_deref().filter(|_| doc.is_bounded_page(parent)) {
        let upper = boards.iter().map(|b| b.top - b.upper).fold(top, f64::min);
        let right = boards.iter().map(|b| b.left + b.width + b.outset).fold(left, f64::max);
        let bottom = boards.iter().map(|b| b.top + b.height + b.lower).fold(top, f64::max);
        let (x, y) = doc.bounded_frame_spot(page, right - start, bottom - upper, None, None)?;
        return Ok((x - start, y - upper));
    }
    let outset = left - start;
    let (x, y) = doc.free_frame_spot_with_outset(parent.as_deref(), outset);
    let next = boards
        .iter()
        .filter(|b| doc.nodes.get(b.id).is_some_and(|n| n.parent_id() == parent.as_deref()))
        .map(|b| b.left + b.width + b.outset + FRAME_GAP + outset)
        .fold(x, f64::max);
    Ok((next - left, if next > x { 0. } else { y - top }))
}

impl Layers {
    pub fn plan_copy(&self, doc: &Document, parent: Option<NodeId>) -> Result<CopyPlan, String> {
        self.plan_copy_at(doc, parent, None)
    }

    /// A host with layout can supply the measured destination of a single frame,
    /// including one whose size comes from a stylesheet.
    pub fn plan_copy_at(&self, doc: &Document, parent: Option<NodeId>, at: Option<CopyInsets>) -> Result<CopyPlan, String> {
        let first = self.nodes.first().ok_or("Select a layer to copy.")?;
        let source = first.parent_id();
        let on_page = parent.as_deref().is_none_or(|p| doc.is_page_node(p));
        let into_slot = source != parent.as_deref() && parent.as_ref().is_some_and(|p| doc.live_slots().contains(p));
        let mapping = self.fresh_ids();
        let mut copy = self.remap(&mapping)?;
        let instances: HashMap<_, _> = copy.instances.iter().map(|i| (i.root_id.as_str(), i)).collect();
        let mut board_sources = Vec::new();
        let mut positions = HashMap::new();
        if let Some(at) = at {
            if !on_page || self.nodes.iter().skip(1).any(|n| n.parent_id() == source) {
                return Err("Choose one frame on a page for exact placement.".into());
            }
            positions.insert(&mapping[first.id()], at);
            board_sources.push(first.id().to_owned());
        } else if on_page {
            let containers: HashSet<_> = self.nodes.iter().filter_map(|n| n.as_element()?.parent_id.as_deref()).collect();
            let boards: Vec<_> = self
                .nodes
                .iter()
                .filter(|n| n.parent_id() == source)
                .filter(|n| !instances.contains_key(mapping[n.id()].as_str()) || DeviceFrame::of(n).is_some())
                .filter_map(|n| Board::of(n, containers.contains(n.id())))
                .collect();
            if !boards.is_empty() {
                let (dx, dy) = board_shift(doc, &parent, &boards)?;
                for board in boards {
                    positions.insert(&mapping[board.id], CopyInsets {
                        left: Some(board.left + dx), top: Some(board.top + dy), right: None, bottom: None,
                    });
                    board_sources.push(board.id.to_owned());
                }
            }
        }
        let mut order = doc.next_order(parent.as_deref());
        let mut roots = Vec::new();
        let mut placement = Vec::new();
        for node in copy.nodes.iter_mut().filter(|n| n.parent_id() == source) {
            roots.push(node.id().to_owned());
            node.set_place(parent.clone(), order);
            order += 1024.;
            let Some(e) = node.as_element() else { continue };
            let mut styles = crate::PropsPatch::new();
            if into_slot {
                for k in ["position", "left", "top", "right", "bottom", "inset"] {
                    if e.styles.contains_key(k) {
                        styles.insert(k.into(), None);
                    }
                }
            } else if let Some(at) = positions.get(&e.id) {
                for (key, offset) in [("left", at.left), ("top", at.top), ("right", at.right), ("bottom", at.bottom)] {
                    if let Some(value) = offset {
                        styles.insert(key.into(), Some(px(value)));
                    }
                }
            } else if matches!(e.styles.get("position").map(String::as_str), Some("absolute" | "fixed")) {
                for k in ["left", "top"] {
                    if let Some(v) = pixels(e, k) {
                        styles.insert(k.into(), Some(px(v + 16.)));
                    }
                }
            }
            if !styles.is_empty() {
                placement.push(
                    layer_style_operation(instances.get(e.id.as_str()).copied(), &e.id, styles)
                        .ok_or("This copy has a conflicting placement override. Reset its appearance first.")?,
                );
            }
        }
        let states = std::mem::take(&mut copy.layer_states);
        let mut operations = vec![copy.into_operation()];
        operations.extend(placement);
        operations.extend(states.into_iter().map(|(id, state)| Operation::LayerSetState { id, state }));
        Ok(CopyPlan { operations, roots, mapping, board_sources })
    }
}
