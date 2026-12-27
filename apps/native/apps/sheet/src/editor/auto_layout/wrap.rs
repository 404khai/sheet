use super::{Diagram, Editor, Preview};
use crate::editor::{fmt_px, style_operation};
use sheet_css::style::Position;
use sheet_model::{ElementNode, Namespace, Node, NodeId, Operation, Transaction};
use std::collections::BTreeMap;

const EPS: f32 = 0.05;
type Rect = [f32; 4];

struct Fit {
    bounds: Rect,
    direction: &'static str,
    gap: f32,
    alignment: &'static str,
    label: &'static str,
}

fn infer(boxes: &[Rect]) -> Result<Fit, String> {
    let [x, y, w, h] = *boxes.first().ok_or("Select one or more layers to wrap.")?;
    let mut bounds = [x, y, x + w, y + h];
    for &[x, y, w, h] in boxes {
        if ![x, y, w, h].iter().all(|v| v.is_finite()) || w <= 0.0 || h <= 0.0 {
            return Err("Select visible layers with a measurable width and height.".into());
        }
        bounds = [bounds[0].min(x), bounds[1].min(y), bounds[2].max(x + w), bounds[3].max(y + h)];
    }
    bounds[2] -= bounds[0];
    bounds[3] -= bounds[1];
    for axis in [0, 1] {
        let reverse = boxes[0][axis] > boxes[boxes.len() - 1][axis];
        let distance = |pair: &[Rect]| {
            let (a, b) = if reverse { (pair[1], pair[0]) } else { (pair[0], pair[1]) };
            b[axis] - a[axis] - a[axis + 2]
        };
        let gap = boxes.windows(2).next().map(distance).unwrap_or(0.0);
        if gap < -EPS || boxes.windows(2).any(|p| distance(p) < -EPS) { continue; }
        if boxes.windows(2).any(|p| (distance(p) - gap).abs() > EPS) {
            return Err("These gaps are uneven. Space the layers evenly or use Group to keep their offsets.".into());
        }
        let cross = 1 - axis;
        let Some(spot) = [0.0, 0.5, 1.0].into_iter().position(|at| {
            let line = bounds[cross] + bounds[cross + 2] * at;
            boxes.iter().all(|b| (b[cross] + b[cross + 2] * at - line).abs() <= EPS)
        }) else {
            return Err("Align the layers along one edge or their centres before wrapping, or use Group.".into());
        };
        let direction = [["row", "row-reverse"], ["column", "column-reverse"]][axis][usize::from(reverse)];
        return Ok(Fit {
            bounds, direction, gap: gap.max(0.0),
            alignment: ["flex-start", "center", "flex-end"][spot],
            label: [["top", "middle", "bottom"], ["left", "centre", "right"]][axis][spot],
        });
    }
    Err("The layers overlap or cross in reading order. Arrange them in one row or column, or use Group.".into())
}

fn same_box(a: Rect, b: Rect) -> bool {
    a.into_iter().zip(b).all(|(x, y)| (x - y).abs() <= EPS)
}

impl Editor {
    fn wrap_boxes(&self, ids: &[NodeId], first: &ElementNode) -> Result<(Vec<Rect>, bool), String> {
        let parent = first.parent_id.as_deref();
        if ids.iter().any(|id| self.doc.nodes.get(id).is_none_or(|n| n.parent_id() != parent)) {
            return Err("Select layers with the same parent to wrap them.".into());
        }
        let siblings = parent.map_or(self.doc.roots.as_slice(), |id| self.index.children(id));
        if !siblings.windows(ids.len()).any(|window| window == ids) {
            return Err("Select adjacent siblings in Layers so their reading order stays the same.".into());
        }
        let mut ancestor = parent;
        while let Some(id) = ancestor {
            if self.in_instance.contains(id) || self.doc.element(id).is_some_and(|e| e.namespace != Namespace::Html) {
                return Err("Choose layers outside components and SVGs to wrap them.".into());
            }
            if self.styled.by_id.get(id).is_some_and(|&i| !self.styled.nodes[i].style.transforms().is_empty()) {
                return Err("The parent is transformed. Remove its transform or use Group instead.".into());
            }
            ancestor = self.doc.nodes.get(id).and_then(Node::parent_id);
        }
        let mut boxes = Vec::with_capacity(ids.len());
        let mut free = false;
        for id in ids {
            if !self.can_move(id) || self.in_instance.contains(id) || self.doc.is_page_node(id) || self.doc.template_owner(id).is_some() {
                return Err("Select editable layers outside components and pages to wrap them.".into());
            }
            let Some(&i) = self.layout.by_node.get(id).filter(|_| self.doc.element(id).is_some()) else {
                return Err("Select visible boxes rather than hidden layers or individual text runs.".into());
            };
            let b = &self.layout.boxes[i];
            let s = &self.styled.nodes[b.styled].style;
            if !s.visible || !s.transforms().is_empty() || matches!(s.position, Position::Fixed | Position::Sticky) {
                return Err("Show the layers and remove transforms, fixed or sticky positioning before wrapping.".into());
            }
            if !boxes.is_empty() && free != (s.position == Position::Absolute) {
                return Err("Select only free layers or only layers in the flow, not a mix.".into());
            }
            free = s.position == Position::Absolute;
            boxes.push(b.rect);
        }
        Ok((boxes, free))
    }

    fn wrap_origin(&self, first: &ElementNode, fit: &Fit, ids: &[NodeId]) -> [f32; 2] {
        let [x, y] = first.parent_id.as_ref().and_then(|p| self.layout.by_node.get(p)).map_or([0.0, 0.0], |&i| {
            let parent = &self.layout.boxes[i];
            let border = self.styled.nodes[parent.styled].style.border;
            [parent.rect[0] + border.left.used_width(), parent.rect[1] + border.top.used_width()]
        });
        let mut origin = [fit.bounds[0] - x, fit.bounds[1] - y];
        for axis in [0, 1] {
            if let Some(offset) = ids.iter().find_map(|id| {
                let b = &self.layout.boxes[self.layout.by_node[id]];
                let inset = &self.styled.nodes[b.styled].style.inset;
                let offset = [&inset.left, &inset.top][axis].fixed()?;
                (b.rect[axis] == fit.bounds[axis] && (offset - origin[axis]).abs() <= 0.5).then_some(offset)
            }) {
                origin[axis] = offset;
            }
        }
        origin
    }

    pub(super) fn wrap_plan(&self) -> Result<Preview, String> {
        let ids = self.ordered_selection();
        let first = ids.first().and_then(|id| self.doc.element(id)).ok_or("Select one or more layer boxes to wrap.")?;
        let (boxes, free) = self.wrap_boxes(&ids, first)?;
        let fit = infer(&boxes)?;
        let gid = sheet_model::new_id("element");
        let mut styles = sheet_model::Props::from([
            ("display".into(), "flex".into()),
            ("flex-direction".into(), fit.direction.into()),
            ("align-items".into(), fit.alignment.into()),
            ("justify-content".into(), "flex-start".into()),
            ("gap".into(), fmt_px(fit.gap)),
            ("width".into(), "fit-content".into()),
            ("height".into(), "fit-content".into()),
            ("flex".into(), "none".into()),
        ]);
        if free {
            let [x, y] = self.wrap_origin(first, &fit, &ids);
            styles.extend([("position".into(), "absolute".into()), ("left".into(), fmt_px(x)), ("top".into(), fmt_px(y))]);
        }
        let group = ElementNode {
            id: gid.clone(), parent_id: first.parent_id.clone(), order: first.order,
            namespace: Namespace::Html, tag: "div".into(), styles,
            attributes: sheet_model::Props::from([(sheet_model::NAME_ATTRIBUTE.into(), "Auto layout".into())]),
        };
        let mut ops = vec![Operation::NodeInsert { node: Node::Element(group) }];
        for id in &ids {
            if free {
                let mut patch = BTreeMap::from([
                    ("position".to_owned(), Some("relative".to_owned())),
                    ("inset".to_owned(), Some("auto".to_owned())),
                ]);
                let element = self.doc.element(id).ok_or("Select a layer box to wrap.")?;
                for key in ["left", "top", "right", "bottom"] {
                    if element.styles.contains_key(key) { patch.insert(key.to_owned(), None); }
                }
                ops.push(style_operation(&self.doc, id, patch).ok_or("Clear the component override before wrapping.")?);
            }
            ops.push(Operation::NodeMove { id: id.clone(), parent_id: Some(gid.clone()), order: self.doc.nodes[id].order() });
        }
        let transaction = Transaction::new("Wrap in auto layout", ops);
        let next = self.doc.apply(&transaction).map_err(|e| e.to_string())?.document;
        let (styled, layout) = sheet_render::lay_out(&next, &self.page, &self.images);
        let after = Diagram::measure(&layout, &gid)?;
        if !same_box(after.bounds, fit.bounds) || self.layout.by_node.iter().any(|(id, &old)| {
            layout.by_node.get(id).is_none_or(|&new| !same_box(self.layout.boxes[old].rect, layout.boxes[new].rect))
        }) {
            return Err("Wrapping would move or resize layers. Check margins and sizing, or use Group to keep their positions.".into());
        }
        let wrapper = &styled.nodes[styled.by_id[&gid]].style;
        if !wrapper.display.is_flex() || !wrapper.transforms().is_empty() || !wrapper.visible || wrapper.opacity != 1.0
            || wrapper.background_color.a != 0.0 || !wrapper.background_images().is_empty()
            || !wrapper.shadows().is_empty() || !wrapper.drop_shadows().is_empty()
            || wrapper.filter_blur() != 0.0 || wrapper.backdrop_blur() != 0.0 || wrapper.brightness() != 1.0
        {
            return Err("A CSS rule changes the new frame. Check styles on divs before wrapping.".into());
        }
        for (id, &i) in self.styled.by_id.iter() {
            let Some(&j) = styled.by_id.get(id) else { continue };
            let (old, new) = (&self.styled.nodes[i], &styled.nodes[j]);
            let changed = if free && next.nodes[id].parent_id() == Some(&gid) {
                let mut expected = (*old.style).clone();
                expected.position = Position::Relative;
                expected.inset = Default::default();
                expected != *new.style
            } else {
                old.style != new.style
            };
            if changed || old.attributes != new.attributes {
                return Err(format!("Wrapping changes the CSS on {}. Check rules that depend on its parent.", self.doc.layer_name(id)));
            }
        }
        let [_, _, w, h] = after.bounds;
        let summary = tr!("Fit {{0}} × {{1}} · {{2}} · {{3}} gap · {{4}} aligned", w, h, crate::i18n::text(fit.direction), fmt_px(fit.gap), crate::i18n::text(fit.label));
        let detail = if free {
            tr!("The new frame stays in place. Its children switch from absolute offsets to flow, keeping their positions and reading order.")
        } else {
            tr!("The new frame stays in the parent flow. Children keep their positions and reading order.")
        };
        Ok(Preview {
            version: self.version, selection: ids, transaction, wrapper: Some(gid),
            summary, detail: detail.to_owned(), before: None, after,
        })
    }
}
