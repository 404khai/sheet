use std::collections::HashSet;
use std::sync::Arc;

use sheet_css::cascade::{LiveInput, LiveStyles};
use sheet_css::{ComputedStyle, Source, StyledTree};
use sheet_layout::{Content, Layout};
use sheet_model::{Document, NodeId};

use super::{Editor, Prototype};

fn paint_only(old: &ComputedStyle, new: &ComputedStyle) -> bool {
    let mut paint = old.clone();
    paint.opacity = new.opacity;
    paint.color = new.color;
    paint.background_color = new.background_color;
    paint.background_images.clone_from(&new.background_images);
    paint.background_size.clone_from(&new.background_size);
    paint.shadows.clone_from(&new.shadows);
    paint.drop_shadows.clone_from(&new.drop_shadows);
    paint.transforms.clone_from(&new.transforms);
    paint.transform_origin = new.transform_origin;
    paint.radius = new.radius;
    paint.filter_blur = new.filter_blur;
    paint.backdrop_blur = new.backdrop_blur;
    paint.brightness = new.brightness;
    paint.border.top.color = new.border.top.color;
    paint.border.bottom.color = new.border.bottom.color;
    paint.border.left.color = new.border.left.color;
    paint.border.right.color = new.border.right.color;
    paint == *new
}

fn patch(
    styled: &mut Arc<StyledTree>,
    layout: &mut Arc<Layout>,
    ids: &HashSet<NodeId>,
    fresh: &StyledTree,
) -> Option<()> {
    for id in ids {
        let i = *styled.by_id.get(id)?;
        let old = &styled.nodes[i];
        let new = &fresh.nodes[*fresh.by_id.get(id)?];
        if old.style == new.style && old.container == new.container && old.attributes == new.attributes {
            continue;
        }
        if old.container != new.container || old.attributes != new.attributes || !paint_only(&old.style, &new.style) {
            return None;
        }
        if !matches!(old.source, Source::Text { .. }) {
            let b = &layout.boxes[*layout.by_node.get(id)?];
            if old.style.color != new.style.color {
                if matches!(b.content, Content::Field(_)) { return None; }
                for child in b.children.clone() {
                    if !layout.boxes[child].anonymous { continue; }
                    let entry = Arc::make_mut(&mut Arc::make_mut(layout).boxes[child]);
                    let Content::Text(run) = &mut entry.content else { return None };
                    if run.spans.iter().any(|span| span.node.as_deref() != Some(id)) || !run.boxes.is_empty() {
                        return None;
                    }
                    run.base.color = new.style.color;
                }
            }
        }
        let node = Arc::make_mut(&mut Arc::make_mut(styled).nodes[i]);
        node.style.clone_from(&new.style);
        node.uses.clone_from(&new.uses);
    }
    Some(())
}

impl Prototype {
    pub(super) fn restyle(
        &self,
        ed: &Editor,
        doc: &Document,
        subjects: HashSet<NodeId>,
        styled: &mut Arc<StyledTree>,
        layout: &mut Arc<Layout>,
    ) -> Option<LiveStyles> {
        let index = doc.index();
        let mut ids = HashSet::new();
        for id in subjects {
            ids.extend(doc.descendants(&index, &id));
            ids.insert(id);
        }
        let roots = if self.local { vec![self.current.clone()] } else { doc.visible_roots(&ed.page) };
        let env = sheet_css::Env { viewport: self.viewport(ed) };
        let sizes = sheet_render::container_sizes(styled, layout);
        let fresh = StyledTree::live_styles(doc, &roots, env, &sizes, self.state(), &ids);
        patch(styled, layout, &ids, &fresh.tree)?;
        Some(fresh)
    }

    pub(super) fn update_hover(
        &mut self,
        ed: &Editor,
        changed: impl Iterator<Item = NodeId>,
        clock: f64,
    ) -> Option<bool> {
        if self.canvas_version != ed.version || self.revision != ed.revision() || self.inputs.contains_key("") {
            return None;
        }
        let (_, basis, layout) = self.basis.as_ref()?;
        if basis.container_queries
            && let Some((_, rendered, sampled)) = &self.render
            && !Arc::ptr_eq(layout, sampled)
            && sheet_render::container_sizes(basis, layout) != sheet_render::container_sizes(rendered, sampled)
        {
            return None;
        }
        let subjects: HashSet<_> = changed
            .filter_map(|id| self.inputs.get(&id)?.get(&LiveInput::Hover))
            .flatten()
            .cloned()
            .collect();
        if subjects.is_empty() { return Some(false); }
        let (doc, mut styled, mut layout) = self.basis.clone()?;
        let fresh = self.restyle(ed, &doc, subjects, &mut styled, &mut layout)?;
        for (source, inputs) in fresh.inputs {
            let previous = self.inputs.entry(source).or_default();
            for (input, subjects) in inputs {
                previous.entry(input).or_default().extend(subjects);
            }
        }
        self.update_tracks(&doc, fresh.declarations, clock, self.viewport(ed), false);
        self.basis = Some((doc, styled, layout));
        self.sample(ed, clock);
        Some(true)
    }
}
