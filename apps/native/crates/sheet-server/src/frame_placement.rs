//! Page-level placement uses the same layout as the canvas. Inline declarations
//! alone miss class sizes, padding, intrinsic content and component instances.

#[cfg(not(target_arch = "wasm32"))]
use std::collections::BTreeMap;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::Arc;

use sheet_css::StyledTree;
#[cfg(not(target_arch = "wasm32"))]
use sheet_db::Db;
use sheet_layout::Layout;
#[cfg(not(target_arch = "wasm32"))]
use sheet_model::clipboard::{CopyInsets, layer_style_operation};
use sheet_model::frames::{DeviceFrame, FIRST_FRAME_ORIGIN, FRAME_GAP};
#[cfg(not(target_arch = "wasm32"))]
use sheet_model::frames::px;
use sheet_model::{Document, PageId};
#[cfg(not(target_arch = "wasm32"))]
use sheet_model::{Node, NodeId, Operation, Props, Transaction};

use crate::presence::FramePlacement;
#[cfg(not(target_arch = "wasm32"))]
use crate::tools::design_images;

#[cfg(not(target_arch = "wasm32"))]
fn measure_page(db: &Db, doc: &Arc<Document>, page: &PageId) -> (StyledTree, Layout) {
    // Placing a frame must not fetch URLs or open files referenced in markup.
    let images = sheet_render::Images::embedded(design_images(db, doc).asset_source());
    sheet_render::lay_out(doc, page, &images)
}

// Left, top, right, bottom, as in LaidBox::hit_bounds. Include visible
// overflow and transforms, but not the loose shadow bounds used for culling.
type Bounds = [f64; 4];

fn bounds(doc: &Document, styled: &StyledTree, layout: &Layout, id: &str) -> Option<Bounds> {
    let layer = &layout.boxes[*layout.by_node.get(id)?];
    let [x, y, right, bottom] = layer.hit_bounds.map(f64::from);
    // Give an empty shell an anchor before a later write supplies its content.
    // The minimum is for collision checks only. Its CSS size stays automatic.
    let hit = [x, y, right.max(x + 1.), bottom.max(y + 1.)];
    let Some(device) = DeviceFrame::of(doc.nodes.get(id)?) else { return Some(hit) };
    let style = &styled.nodes[layer.styled].style;
    if style.transforms().is_empty() {
        let [pad, upper, lower] = device.outsets(layer.rect[2].into(), layer.rect[3].into());
        return Some([x - pad, y - upper, hit[2] + pad, hit[3] + lower]);
    }
    // hit_bounds is already transformed. Project the case about the screen's
    // transform origin, then include any visible overflow outside the case.
    let case = device.bounds(layer.rect);
    let [l, t, w, h] = sheet_render::paint::BoxTransform::new(layer.rect, style).bounds(case).map(f64::from);
    Some([x.min(l), y.min(t), hit[2].max(l + w), hit[3].max(t + h)])
}

struct Space {
    limit: Option<(f64, f64)>,
    origin: Option<(f64, f64)>,
    occupied: Vec<Bounds>,
}

impl Space {
    fn new(doc: &Document, page: &PageId) -> Result<Self, String> {
        let limit = page.as_deref().filter(|_| doc.is_bounded_page(page))
            .map(|id| doc.bounded_page_size(id)).transpose()?;
        Ok(Self { limit, origin: None, occupied: Vec::new() })
    }

    fn measure(&mut self, doc: &Document, page: &PageId, styled: &StyledTree, layout: &Layout) {
        let index = doc.index();
        let ids = page.as_deref().map_or(doc.roots.as_slice(), |id| index.children(id));
        self.occupied.extend(ids.iter().filter(|id| !doc.is_page_node(id)).filter_map(|id| bounds(doc, styled, layout, id)));
        self.origin = self.occupied.first().map(|r| (r[0], r[1]));
        self.occupied.sort_by(|a, b| a[0].total_cmp(&b[0]));
    }

    fn reserve(&mut self, rect: Bounds) {
        self.origin.get_or_insert((rect[0], rect[1]));
        let at = self.occupied.partition_point(|r| r[0] <= rect[0]);
        self.occupied.insert(at, rect);
    }

    fn fits(&self, frame: FramePlacement, x: f64, y: f64) -> bool {
        self.limit.is_none_or(|(w, h)| x >= 0. && y >= 0. && x + frame.width <= w && y + frame.height <= h)
    }

    fn place(&self, frame: FramePlacement) -> Result<(f64, f64), String> {
        let at = match (frame.left, frame.top) {
            // An explicit position can intentionally overlap another layer.
            (Some(x), Some(y)) => self.fits(frame, x, y).then_some((x, y)),
            _ => self.opening(frame, FRAME_GAP).or_else(|| self.opening(frame, 0.)),
        };
        at.ok_or_else(|| format!("A {} × {} frame won’t fit here. Use a smaller frame or createPage with open=true. Nothing was inserted.", frame.width, frame.height))
    }

    /// Sweep right across each row, advancing only to the next edge that
    /// could free space. Compare distances in frame widths and heights so
    /// equal-sized screens form a compact grid, preferring the right on ties.
    fn opening(&self, frame: FramePlacement, gap: f64) -> Option<(f64, f64)> {
        let FramePlacement { width, height, left, top, outset } = frame;
        let origin = match (self.limit, self.origin) {
            (Some(_), _) => (0., 0.),
            (_, Some((x, y))) => (x + outset, y + outset),
            _ => FIRST_FRAME_ORIGIN,
        };
        let (x0, y0) = (left.unwrap_or(origin.0), top.unwrap_or(origin.1));
        let clearance = gap + outset;
        let mut best = None;
        let mut distance = f64::INFINITY;
        let mut y = y0;
        while y.is_finite() {
            let dy = (y - y0) / (height + gap);
            if dy * dy >= distance || self.limit.is_some_and(|(_, h)| y + height > h) {
                break;
            }
            let mut x = x0;
            let mut next_row = f64::INFINITY;
            for &[l, t, r, b] in &self.occupied {
                if x + width + clearance <= l {
                    break;
                }
                if x >= r + clearance || y >= b + clearance || y + height + clearance <= t {
                    continue;
                }
                next_row = next_row.min(b + clearance);
                x = r + clearance;
                if left.is_some() {
                    break;
                }
            }
            let dx = (x - x0) / (width + gap);
            let score = dx * dx + dy * dy;
            if (left.is_none() || x == x0) && self.fits(frame, x, y) && score < distance {
                best = Some((x, y));
                distance = score;
            }
            if top.is_some() {
                break;
            }
            y = next_row;
        }
        best
    }
}

impl FramePlacement {
    /// Also used by the editor to preview the agent's pending insertion.
    pub fn position(self, doc: &Document, page: &PageId, styled: &StyledTree, layout: &Layout) -> Result<(f64, f64), String> {
        let mut space = Space::new(doc, page)?;
        space.measure(doc, page, styled, layout);
        space.place(self)
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn resolve(self, db: &Db, doc: &Arc<Document>, page: &PageId) -> Result<(f64, f64), String> {
        if (self.left.is_some() && self.top.is_some()) || doc.nodes.is_empty() {
            return Space::new(doc, page)?.place(self);
        }
        let (styled, layout) = measure_page(db, doc, page);
        self.position(doc, page, &styled, &layout)
    }
}

#[cfg(not(target_arch = "wasm32"))]
/// A page-level clone needs a whole frame's worth of room. Nested layers
/// keep the clipboard's usual offset or flow placement.
pub(crate) fn copy_position(db: &Db, doc: &Arc<Document>, node: &Node) -> Result<Option<CopyInsets>, String> {
    if node.as_element().is_none() || node.parent_id().is_some_and(|id| !doc.is_page_node(id)) {
        return Ok(None);
    }
    let page = node.parent_id().map(str::to_owned);
    let (styled, layout) = measure_page(db, doc, &page);
    let Some([x, y, r, b]) = bounds(doc, &styled, &layout, node.id()) else { return Ok(None) };
    let style = &styled.nodes[layout.boxes[layout.by_node[node.id()]].styled].style;
    if !sheet_render::anchored_root(style) {
        return Ok(None);
    }
    let frame = FramePlacement { left: None, top: None, width: r - x, height: b - y, outset: 0. };
    let (left, top) = frame.position(doc, &page, &styled, &layout)?;
    let (dx, dy) = (left - x, top - y);
    let (w, h) = layout.size;
    let inset = &style.inset;
    Ok(Some(CopyInsets {
        left: inset.left.resolve(w).map(|v| f64::from(v) + dx),
        top: inset.top.resolve(h).map(|v| f64::from(v) + dy),
        right: inset.right.resolve(w).map(|v| f64::from(v) - dx),
        bottom: inset.bottom.resolve(h).map(|v| f64::from(v) - dy),
    }))
}

#[cfg(not(target_arch = "wasm32"))]
/// Measure all new roots together, with their new CSS and instances resolved.
/// Adjust only automatic axes in the same undoable transaction as the import.
pub(crate) fn place_import(db: &Db, doc: &Document, page: &PageId, tx: &mut Transaction, roots: &[NodeId]) -> Result<(), crate::tools::ToolError> {
    // A single unanchored frame on a blank canvas needs no extra layout
    // before its preview. Leave any possible stylesheet coordinates to CSS.
    let has_inset = |styles: &Props| ["left", "top", "right", "bottom", "inset"].iter().any(|&key| styles.contains_key(key));
    if let [id] = roots && doc.nodes.is_empty() && doc.stylesheets.is_empty()
        && !tx.operations.iter().any(|op| matches!(op, Operation::RuleInsert { rule, .. } if has_inset(&rule.declarations)))
        && let Some(element) = tx.operations.iter_mut().find_map(|op| match op {
            Operation::NodeInsert { node: Node::Element(e) } if e.id == *id => Some(e),
            _ => None,
        })
        && element.styles.get("position").is_some_and(|v| v == "absolute")
        && !has_inset(&element.styles)
    {
        element.styles.insert("left".into(), px(FIRST_FRAME_ORIGIN.0));
        element.styles.insert("top".into(), px(FIRST_FRAME_ORIGIN.1));
        return Ok(());
    }
    let after = Arc::new(doc.apply(tx)?.document);
    let (styled, layout) = measure_page(db, &after, page);
    let mut space = Space::new(&after, page)?;
    space.measure(doc, page, &styled, &layout);
    let mut frames = Vec::new();
    for id in roots {
        let Some(rect @ [x, y, r, b]) = bounds(&after, &styled, &layout, id) else { continue };
        let layer = &layout.boxes[layout.by_node[id]];
        let style = &styled.nodes[layer.styled].style;
        if !matches!(style.position, sheet_css::style::Position::Absolute | sheet_css::style::Position::Fixed)
            || sheet_render::anchored_root(style)
        {
            space.reserve(rect);
            continue;
        }
        let inset = &style.inset;
        let frame = FramePlacement {
            left: (!inset.left.is_auto() || !inset.right.is_auto()).then_some(x),
            top: (!inset.top.is_auto() || !inset.bottom.is_auto()).then_some(y),
            width: r - x, height: b - y, outset: 0.,
        };
        // Explicit insets replace the static position after in-flow siblings.
        // Only margins and the visual offset from the border box remain.
        let margin = |v: &sheet_css::Length| f64::from(v.resolve(layout.size.0).unwrap_or_default());
        let offset_x = x - f64::from(layer.rect[0]) + margin(&style.margin.left);
        let offset_y = y - f64::from(layer.rect[1]) + margin(&style.margin.top);
        frames.push((id, frame, offset_x, offset_y));
    }
    // Reserve partially pinned frames first so a flexible sibling cannot
    // consume the only opening on their row or column.
    frames.sort_by_key(|(_, frame, ..)| frame.left.is_none() && frame.top.is_none());
    for (id, frame, offset_x, offset_y) in frames {
        let (left, top) = space.place(frame)?;
        space.reserve([left, top, left + frame.width, top + frame.height]);
        let mut styles = BTreeMap::new();
        if frame.left.is_none() {
            styles.insert("left".into(), Some(px(left - offset_x)));
        }
        if frame.top.is_none() {
            styles.insert("top".into(), Some(px(top - offset_y)));
        }
        if !styles.is_empty() {
            tx.operations.push(layer_style_operation(after.instance_rooted_at(id), id, styles)
                .ok_or("Could not place the new instance. Check its placement override. Nothing was imported.")?);
        }
    }
    Ok(())
}
