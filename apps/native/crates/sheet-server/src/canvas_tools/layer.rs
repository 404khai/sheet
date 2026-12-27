use std::collections::BTreeMap;
use std::sync::Arc;

use serde_json::{Value, json};
use sheet_css::{Length, StyledTree, style::{Display, Position}};
use sheet_layout::Layout;
use sheet_model::clipboard::{Layers, layer_style_operation};
use sheet_model::{Document, Node, NodeId, Operation, Transaction, frames::px, pages::DropZone};

use crate::tools::{Call, Out, ToolError, design_images, str_arg};

#[cfg(test)]
mod tests;

const MAX_IDS: usize = 64;
type Plan = Result<(Transaction, Value), ToolError>;

impl Call<'_> {
    pub(crate) fn edit_layer(&self, args: &Value) -> Out {
        let id = str_arg(args, "nodeId")?;
        let action = str_arg(args, "action")?;
        if args["expectedRevision"].as_i64().is_none() {
            return Err(ToolError("Pass the target's expectedRevision. Nothing was changed.".into()));
        }
        let allowed = |key: &str| {
            matches!(key, "designId" | "expectedRevision" | "idempotencyKey" | "nodeId" | "action")
                || matches!((action, key), ("clone", "mapIds") | ("move", "targetId" | "position"))
        };
        if let Some(key) = args.as_object().and_then(|a| a.keys().find(|k| !allowed(k))) {
            return Err(ToolError(format!(
                "Unexpected `{key}` for `{action}`. Use mapIds only for clone, targetId and position only for move."
            )));
        }
        let requested = match args.get("mapIds") {
            None => &[][..],
            Some(v) => {
                v.as_array().filter(|ids| ids.len() <= MAX_IDS).ok_or("Pass mapIds as an array of at most 64 descendant IDs.")?.as_slice()
            }
        };
        let intent = ("editLayer", id, action, requested, &args["targetId"], &args["position"]);
        self.edit(args, intent, |doc| {
            let node = doc.nodes.get(id).ok_or("Read the design and pass an existing nodeId.")?;
            if let Some(owner) = doc.locked_by(id) {
                return Err(ToolError(format!("Layer `{owner}` is locked. Ask the designer to unlock it in Layers before cloning or moving it.")));
            }
            if doc.is_page_node(id) || doc.template_owner(id).is_some() {
                return Err(ToolError("Choose a live layer, not a page or component template.".into()));
            }
            if doc.is_bound(id) && (doc.instance_rooted_at(id).is_none() || node.parent_id().is_some_and(|p| !doc.accepts_children(p))) {
                return Err(ToolError("Choose the whole instance or a layer in one of its slots.".into()));
            }
            match action {
                "clone" => clone_layer(self.db, doc, node, requested),
                "move" => {
                    let zone = match str_arg(args, "position")? {
                        "before" => DropZone::Before,
                        "after" => DropZone::After,
                        "inside" => DropZone::Inside,
                        _ => return Err(ToolError("Choose before, after or inside.".into())),
                    };
                    self.move_layer(doc, node, str_arg(args, "targetId")?, zone)
                }
                _ => Err(ToolError("Choose clone or move.".into())),
            }
        })
    }

    fn move_layer(&self, doc: &Arc<Document>, node: &Node, target: &str, zone: DropZone) -> Plan {
        let id = node.id();
        if doc.template_owner(target).is_some() || doc.is_page_node(target) && zone != DropZone::Inside {
            return Err(ToolError("Choose a live layer as targetId, or use inside with a page.".into()));
        }
        let (parent, order) = doc
            .plan_layer_move(id, Some((target, zone)), &None)
            .ok_or("Choose an existing target outside the moved layer and its descendants. Only elements can contain layers.")?;
        let to = parent.as_deref();
        if let Some(p) = to
            && (!doc.accepts_children(p)
                || doc
                    .element(p)
                    .is_some_and(|e| matches!(e.tag.as_str(), "img" | "input" | "textarea" | "video" | "canvas" | "iframe" | "br" | "hr")))
        {
            return Err(ToolError("Choose a container that accepts layers, or a live component slot.".into()));
        }
        let from = node.parent_id();
        let original = children(doc, from);
        let mut tx = Transaction::new("Move layer", vec![Operation::NodeMove { id: id.into(), parent_id: parent.clone(), order }]);
        let mut result = json!({ "nodeId": id, "flowChanged": false });
        let after = if from != to && node.as_element().is_some() {
            let images = design_images(self.db, doc);
            rebase(doc, id, to, &images, &mut tx, &mut result)?
        } else {
            doc.apply(&tx)?.document
        };
        let ordered = children(&after, to);
        let at = ordered.iter().position(|n| n == id).ok_or("The moved layer would not be visible here.")?;
        let placed = match zone {
            DropZone::Inside => at + 1 == ordered.len(),
            DropZone::Before => ordered.get(at + 1).is_some_and(|s| s == target),
            DropZone::After => at > 0 && ordered[at - 1] == target,
        };
        if !placed || !order.is_finite() {
            return Err(ToolError("These siblings have indistinguishable order values. Give them distinct orders before moving.".into()));
        }
        let mut parents = Vec::new();
        if from != to {
            let old = original.iter().position(|n| n == id).unwrap_or_default();
            parents.push(parent_order(from, &children(&after, from), old));
        } else if original == ordered {
            tx.operations.clear();
        }
        parents.push(parent_order(to, &ordered, at));
        result["parents"] = json!(parents);
        Ok((tx, result))
    }
}

fn clone_layer(db: &sheet_db::Db, doc: &Arc<Document>, node: &Node, requested: &[Value]) -> Plan {
    let parent = node.parent_id();
    let clip = Layers::standalone(doc, &[node.id().into()], None)?;
    let at = crate::frame_placement::copy_position(db, doc, node)?;
    let plan = clip.plan_copy_at(doc, parent.map(str::to_owned), at)?;
    let mut mapping = BTreeMap::new();
    for id in requested {
        let id = id.as_str().ok_or("Use string IDs in mapIds.")?;
        let copy = plan.mapping.get(id).ok_or("Every mapIds entry must belong to the copied subtree.")?;
        if mapping.insert(id, copy).is_some() {
            return Err(ToolError("List each requested ID only once in mapIds.".into()));
        }
    }
    let tx = Transaction::new("Duplicate layer", plan.operations);
    let after = doc.apply(&tx)?.document;
    let root = &plan.mapping[node.id()];
    let ordered = children(&after, parent);
    let at = ordered.iter().position(|n| n == root).unwrap_or(ordered.len());
    let mut result = json!({
        "rootIds": plan.roots, "idMap": mapping,
        "parents": [parent_order(parent, &ordered, at)],
    });
    if let Some(e) = after.element(root)
        && let (Some(x), Some(y)) = (e.styles.get("left"), e.styles.get("top"))
    {
        result["position"] = json!({ "left": x, "top": y });
    }
    if let Some(instance) = after.instance_rooted_at(root) {
        result["instanceId"] = json!(instance.id);
    }
    Ok((tx, result))
}

fn children(doc: &Document, parent: Option<&str>) -> Vec<NodeId> {
    parent.map_or_else(|| doc.visible_roots(&None), |id| doc.index().children(id).to_vec())
}

fn parent_order(parent: Option<&str>, ids: &[NodeId], at: usize) -> Value {
    let offset = at.saturating_sub(MAX_IDS / 2).min(ids.len().saturating_sub(MAX_IDS));
    let mut order = json!({ "parentId": parent, "childIds": &ids[offset..ids.len().min(offset + MAX_IDS)] });
    if ids.len() > MAX_IDS {
        order["offset"] = json!(offset);
        order["total"] = json!(ids.len());
    }
    order
}

fn rebase(
    doc: &Document,
    id: &str,
    parent: Option<&str>,
    images: &sheet_render::Images,
    tx: &mut Transaction,
    result: &mut Value,
) -> Result<Document, ToolError> {
    let page = sheet_render::page_of(doc, id);
    let destination = parent.and_then(|p| sheet_render::page_of(doc, p));
    let (styled, layout) = sheet_render::lay_out(doc, &page, images);
    let style = &styled.nodes[*styled.by_id.get(id).ok_or("The source layer is not laid out on its page.")?].style;
    if !matches!(style.position, Position::Absolute | Position::Fixed) {
        let after = doc.apply(tx)?.document;
        let (styled, layout) = sheet_render::lay_out(&after, &destination, images);
        rendered(&styled, &layout, id)?;
        let in_flow = in_flow(&styled, id)?;
        result["inFlow"] = json!(in_flow);
        result["flowChanged"] = json!(!in_flow);
        return Ok(after);
    }
    let other = (destination != page).then(|| sheet_render::lay_out(doc, &destination, images));
    let (target_styles, target_layout) = other.as_ref().map_or((&styled, &layout), |(s, l)| (s, l));
    let mut styles = sheet_model::PropsPatch::new();
    let mut origin = [0., 0.];
    let mut flow = false;
    if let Some(p) = parent {
        let dest = &target_styles.nodes[*target_styles.by_id.get(p).ok_or("Choose a visible destination container.")?].style;
        flow = dest.display.is_flex() || dest.display.is_grid() || doc.live_slots().contains(p);
        if !flow {
            let [x, y] = world(target_styles, target_layout, p)?;
            origin = [x + dest.border.left.used_width(), y + dest.border.top.used_width()];
        }
    }
    for key in ["inset", "right", "bottom"] {
        styles.insert(key.into(), None);
    }
    let freeze = [
        ("width", &style.width, [&style.inset.left, &style.inset.right], false),
        ("height", &style.height, [&style.inset.top, &style.inset.bottom], true),
    ];
    if freeze.iter().any(|(_, size, insets, _)| matches!(size, Length::Auto) && insets.iter().all(|inset| !matches!(inset, Length::Auto))) {
        if let Some(&b) = layout.by_node.get(id) {
            let laid = &layout.boxes[b];
            for (key, size, insets, vertical) in freeze {
                if matches!(size, Length::Auto) && insets.iter().all(|inset| !matches!(inset, Length::Auto)) {
                    let used = match (style.box_sizing_border, vertical) {
                        (true, false) => laid.rect[2],
                        (true, true) => laid.rect[3],
                        (false, false) => laid.content_size.0,
                        (false, true) => laid.content_size.1,
                    };
                    styles.insert(key.into(), Some(px(used.into())));
                }
            }
        } else if style.display != Display::None {
            return Err(ToolError("Make the layer and its parent visible before moving.".into()));
        }
    }
    let expected = if flow {
        styles.insert("position".into(), Some("static".into()));
        styles.insert("left".into(), None);
        styles.insert("top".into(), None);
        None
    } else {
        let [x, y] = world(&styled, &layout, id)?;
        let left = px((x - origin[0] - style.margin.left.fixed().unwrap_or_default()).into());
        let top = px((y - origin[1] - style.margin.top.fixed().unwrap_or_default()).into());
        result["position"] = json!({ "left": left, "top": top });
        let position = if style.position == Position::Fixed { "fixed" } else { "absolute" };
        styles.insert("position".into(), Some(position.into()));
        styles.insert("left".into(), Some(left));
        styles.insert("top".into(), Some(top));
        Some([x, y])
    };
    tx.operations.push(
        layer_style_operation(doc.instance_rooted_at(id), id, styles)
            .ok_or("Reset the conflicting placement override before moving this instance.")?,
    );
    let after = doc.apply(tx)?.document;
    let (styled, layout) = sheet_render::lay_out(&after, &destination, images);
    rendered(&styled, &layout, id)?;
    if flow != in_flow(&styled, id)? {
        return Err(ToolError("CSS overrides this placement. Check position on the layer and destination before moving.".into()));
    }
    if let Some([x, y]) = expected {
        let [a, b] = world(&styled, &layout, id)?;
        if (x - a).abs() > 0.01 || (y - b).abs() > 0.01 {
            return Err(ToolError("The destination's styles would shift this layer. Check its insets and margins before moving.".into()));
        }
    }
    result["flowChanged"] = json!(flow);
    result["inFlow"] = json!(flow);
    Ok(after)
}

fn in_flow(styled: &StyledTree, id: &str) -> Result<bool, ToolError> {
    let &index = styled.by_id.get(id).ok_or("Choose a layer on the canvas.")?;
    Ok(!matches!(styled.nodes[index].style.position, Position::Absolute | Position::Fixed))
}

/// Fails unless layout renders `id` at its destination: no `display:none` ancestor, no
/// leaf ancestor such as `select`, and a laid-out box for it or its nearest boxed ancestor.
/// A layer that hides itself never renders, so moving it changes nothing visible.
fn rendered(styled: &StyledTree, layout: &Layout, id: &str) -> Result<(), ToolError> {
    let hidden = || ToolError("The destination would not render this layer (display:none or a leaf such as select). Choose a visible container.".into());
    let start = *styled.by_id.get(id).ok_or("Choose a layer on the canvas.")?;
    if styled.nodes[start].style.display == Display::None { return Ok(()); }
    let mut boxed = false;
    let mut at = Some(start);
    while let Some(index) = at {
        let node = &styled.nodes[index];
        if index != start
            && (node.style.display == Display::None
                || (node.style.display != Display::Contents
                    && matches!(node.tag(), Some("img" | "svg" | "input" | "textarea" | "select" | "canvas" | "video" | "iframe" | "hr"))))
        {
            return Err(hidden());
        }
        boxed |= node.node_id().is_some_and(|n| layout.by_node.contains_key(n));
        at = node.parent;
    }
    if boxed { Ok(()) } else { Err(hidden()) }
}

fn world(styled: &StyledTree, layout: &Layout, id: &str) -> Result<[f32; 2], ToolError> {
    let mut index = *styled.by_id.get(id).ok_or("Choose a layer on the canvas.")?;
    let mut point = [0., 0.];
    while let Some(id) = styled.nodes[index].node_id() {
        let node = &styled.nodes[index];
        let s = &node.style;
        let &b = layout.by_node.get(id).ok_or("Make the layer and its parent visible before moving.")?;
        if !s.transforms().is_empty() {
            return Err(ToolError("Move between untransformed containers to preserve page position.".into()));
        }
        let Some(parent) = node.parent else { break };
        if matches!(s.position, Position::Absolute | Position::Fixed)
            && let (Some(x), Some(y), Some(mx), Some(my)) =
                (s.inset.left.fixed(), s.inset.top.fixed(), s.margin.left.fixed(), s.margin.top.fixed())
        {
            let border = &styled.nodes[parent].style.border;
            point[0] += x + border.left.used_width() + mx;
            point[1] += y + border.top.used_width() + my;
            index = parent;
        } else {
            point[0] += layout.boxes[b].rect[0];
            point[1] += layout.boxes[b].rect[1];
            break;
        }
    }
    let mut above = styled.nodes[index].parent;
    while let Some(at) = above {
        if !styled.nodes[at].style.transforms().is_empty() {
            return Err(ToolError("Move between untransformed containers to preserve page position.".into()));
        }
        above = styled.nodes[at].parent;
    }
    Ok(point)
}
