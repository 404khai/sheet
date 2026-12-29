//! Motion outside the editable first track of the selected element. Keep its
//! owner and trigger so inspecting a frame never writes a child's CSS to it.

use super::{Layer, Motion};
use crate::editor::Editor;
use sheet_css::{ContainerSizes, Env, cascade::{InputSet, MotionHint, StyleProbes}};
use sheet_model::{NodeId, interactions::{Action, Interaction, Transition}};
use std::collections::{BTreeMap, HashMap, HashSet};

type Declarations = BTreeMap<String, String>;

#[derive(Default)]
pub(crate) struct Related {
    pub transitions: Vec<Track>,
    pub animations: Vec<Track>,
}

pub(crate) struct Track {
    pub owner: NodeId,
    pub effect: Effect,
}

pub(crate) enum Effect {
    Css(Layer, Option<InputSet>),
    Interaction(Interaction),
    Spin,
}

impl Related {
    pub fn tracks(&self, motion: Motion) -> &[Track] {
        match motion {
            Motion::Transition => &self.transitions,
            Motion::Animation => &self.animations,
        }
    }

    fn css(&mut self, id: &str, values: &Declarations, selected: bool, input: Option<InputSet>, bases: &[&Declarations]) {
        for (motion, list) in [(Motion::Transition, &mut self.transitions), (Motion::Animation, &mut self.animations)] {
            let layers = motion.effective_layers(values);
            if layers.is_empty() { continue; }
            let known: Vec<_> = bases.iter().flat_map(|base| motion.effective_layers(base)).collect();
            // The first resting track already has editable controls.
            let skip = usize::from(selected && input.is_none());
            for layer in layers.into_iter().skip(skip) {
                if known.contains(&layer) { continue; }
                list.push(Track { owner: id.to_owned(), effect: Effect::Css(layer, input) });
            }
        }
    }

    /// Resolve candidates together in the same scope as the inspector, including
    /// inherited variables, media/container conditions and longhand overrides.
    pub fn inspect(ed: &Editor, target: &str, roots: &[NodeId], env: Env, sizes: &ContainerSizes) -> Self {
        let mut related = Self::default();
        let Some(&start) = ed.styled.by_id.get(target) else { return related };
        let mut candidates = Vec::new();
        let mut affected_by = HashMap::<&str, Vec<&str>>::new();
        let mut stack = vec![start];
        while let Some(i) = stack.pop() {
            let node = &ed.styled.nodes[i];
            stack.extend(node.children.iter().rev());
            let Some(id) = node.node_id() else { continue };
            if node.motion != MotionHint::None { candidates.push(id); }
            if node.motion == MotionHint::Interactive {
                affected_by.entry(id).or_default().push(id);
                // A state on an ancestor can change an inherited custom property
                // even when the motion declaration itself stays on this layer.
                if !node.uses.is_empty() {
                    for parent in std::iter::successors(node.parent, |&i| ed.styled.nodes[i].parent) {
                        let source = ed.styled.nodes[parent].node_id().unwrap_or_default();
                        affected_by.entry(source).or_default().push(id);
                    }
                }
            }
            if node.attributes.get(sheet_model::three::ATTRIBUTE)
                .is_some_and(|data| sheet_model::three::Scene::parse(data).is_ok_and(|scene| scene.animated()))
            {
                related.animations.push(Track { owner: id.to_owned(), effect: Effect::Spin });
            }
            if node.attributes.contains_key(sheet_model::interactions::ATTRIBUTE) {
                for interaction in ed.doc.interactions(id) {
                    let list = match interaction.action {
                        Action::Navigate { transition, .. } if transition != Transition::Instant => &mut related.transitions,
                        Action::PlayAnimation { .. } => &mut related.animations,
                        _ => continue,
                    };
                    list.push(Track { owner: id.to_owned(), effect: Effect::Interaction(interaction) });
                }
            }
        }
        if candidates.is_empty() { return related; }
        if affected_by.is_empty() && candidates == [target] {
            related.css(target, &ed.inspection.declared, true, None, &[]);
            return related;
        }
        let ids = candidates.iter().map(|id| (*id).to_owned()).collect();
        let mut rest = StyleProbes::new(&ed.doc, roots, env, sizes, &ids);
        for &id in &candidates {
            if let Some(values) = rest.declarations.get(id) {
                related.css(id, values, id == target, None, &[]);
            }
        }
        // A rule such as .card:hover .badge can be triggered by an ancestor.
        // Keep a compound's inputs together even if one of them failed at rest.
        let mut sources: Vec<_> = std::mem::take(&mut rest.inputs).into_iter().collect();
        sources.sort_by_key(|(source, _)| rest.position(source));
        for (source, events) in sources {
            let source = if source.is_empty() { target } else { source.as_str() };
            // Smaller sets come first. A hover transition that continues while
            // pressing should appear only once, under hover.
            let mut events: Vec<_> = events.into_iter().collect();
            events.sort_by_key(|(input, _)| *input);
            let mut previous: Vec<(InputSet, HashMap<NodeId, Declarations>)> = Vec::new();
            for (input, subjects) in events {
                let affected: HashSet<_> = subjects.iter().filter_map(|id| affected_by.get(id.as_str()))
                    .flatten().map(|id| (*id).to_owned()).collect();
                if affected.is_empty() { continue; }
                let active = rest.probe(source, input, &affected);
                let mut order: Vec<_> = active.keys().collect();
                order.sort_by_key(|id| rest.position(id));
                for id in order {
                    let Some(base) = rest.declarations.get(id) else { continue };
                    let mut bases = vec![base];
                    bases.extend(previous.iter().filter(|(prior, _)| prior.is_subset(input)).filter_map(|(_, styles)| styles.get(id)));
                    related.css(id, &active[id], id == target, Some(input), &bases);
                }
                previous.push((input, active));
            }
        }
        related
    }
}
