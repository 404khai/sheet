//! Motion outside the editable first track of the selected element. Keep its
//! owner and trigger so inspecting a frame never writes a child's CSS to it.

use super::{Layer, Motion};
use crate::editor::Editor;
use sheet_css::{ContainerSizes, Env, StyledTree, cascade::{DynamicState, LiveInput, MotionHint}};
use sheet_model::{NodeId, interactions::{Action, Interaction, Transition}};
use std::collections::{BTreeMap, HashMap, HashSet};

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
    Css(Layer, Option<LiveInput>),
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

    fn css(&mut self, id: &str, values: &BTreeMap<String, String>, selected: bool,
        state: Option<(LiveInput, &BTreeMap<String, String>)>) {
        for (motion, list) in [(Motion::Transition, &mut self.transitions), (Motion::Animation, &mut self.animations)] {
            let layers = motion.effective_layers(values);
            if layers.is_empty() { continue; }
            let rest = state.map(|(_, base)| motion.effective_layers(base)).unwrap_or_default();
            // The first resting track already has editable controls.
            let skip = usize::from(selected && state.is_none());
            for layer in layers.into_iter().skip(skip) {
                if rest.contains(&layer) { continue; }
                list.push(Track { owner: id.to_owned(), effect: Effect::Css(layer, state.map(|(input, _)| input)) });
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
            related.css(target, &ed.inspection.declared, true, None);
            return related;
        }
        let ids = candidates.iter().map(|id| (*id).to_owned()).collect();
        let rest = StyledTree::live_styles(&ed.doc, roots, env, sizes, DynamicState::default(), &ids);
        for &id in &candidates {
            if let Some(values) = rest.declarations.get(id) {
                related.css(id, values, id == target, None);
            }
        }
        // A rule such as .card:hover .badge can be triggered by an ancestor.
        // Probe only inputs that the cascade actually read for these targets.
        let mut inputs = Vec::new();
        for (source, events) in &rest.inputs {
            for (&input, subjects) in events {
                let affected: HashSet<_> = subjects.iter().filter_map(|id| affected_by.get(id.as_str()))
                    .flatten().map(|id| (*id).to_owned()).collect();
                if !affected.is_empty() { inputs.push((source, input, affected)); }
            }
        }
        inputs.sort_by_key(|(source, input, _)| (rest.tree.by_id.get(*source).copied(), *input as u8));
        for (source, input, affected) in inputs {
            let source = if source.is_empty() { target } else { source.as_str() };
            let mut state = DynamicState::default();
            match input {
                LiveInput::Hover => state.hovered = Some(source),
                LiveInput::Active => state.active = Some(source),
                LiveInput::Focus | LiveInput::FocusWithin | LiveInput::FocusVisible => {
                    state.focus = Some(source);
                    state.focus_visible = input == LiveInput::FocusVisible;
                }
            }
            let active = StyledTree::live_declarations(&ed.doc, roots, env, sizes, state, &affected);
            let mut order: Vec<_> = affected.iter().collect();
            order.sort_by_key(|id| rest.tree.by_id.get(*id));
            for id in order {
                if let (Some(values), Some(base)) = (active.get(id), rest.declarations.get(id)) {
                    related.css(id, values, id == target, Some((input, base)));
                }
            }
        }
        related
    }
}
