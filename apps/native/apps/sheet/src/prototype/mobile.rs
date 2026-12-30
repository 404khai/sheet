//! A touch belongs to the control, even if it starts on an icon and
//! finishes on its label. Keep the visual response out of layout and hit testing.
use rune::{El, Spring};
use sheet_model::{NodeId, controls::is_control};

use super::{Editor, Prototype, parent_chain, targets};

impl Prototype {
    fn mobile_control(&self, hit: Option<&str>) -> Option<NodeId> {
        let (doc, styled, _) = self.render.as_ref()?;
        let mut glass = None;
        for id in parent_chain(doc, hit, &self.current) {
            let Some(e) = doc.element(&id) else { continue };
            if matches!(e.tag.as_str(), "input" | "textarea" | "select") { return None; }
            if matches!(e.tag.as_str(), "button" | "label" | "summary") || targets::link(e).is_some()
                || is_control(e) || e.attributes.get("role").is_some_and(|r| r == "button")
                || !doc.interactions(&id).is_empty()
            {
                return Some(id);
            }
            if glass.is_none() && id != self.current && let Some(&i) = styled.by_id.get(&id)
                && styled.nodes[i].style.material().is_some_and(|m| m.kind.glass())
            {
                glass = Some(id);
            }
        }
        glass
    }

    pub(super) fn same_mobile_control(&self, ed: &Editor, hit: Option<&str>) -> bool {
        self.active.is_some() && ed.is_mobile_screen(&self.current)
            && self.mobile_control(self.active.as_deref()).is_some_and(|id| self.mobile_control(hit) == Some(id))
    }

    /// Settings rows often wrap a small switch, or refer to it with `for`.
    /// Resolve within the playing frame, never in another copy beside it.
    pub(super) fn labelled_input(&self, hit: &str) -> Option<NodeId> {
        let (doc, _, layout) = self.render.as_ref()?;
        for id in parent_chain(doc, Some(hit), &self.current) {
            let Some(e) = doc.element(&id) else { continue };
            if matches!(e.tag.as_str(), "input" | "textarea" | "button" | "select" | "a") || is_control(e) {
                return None;
            }
            if e.tag != "label" { continue; }
            let name = e.attributes.get("for");
            let root = if name.is_some() { &self.current } else { &id };
            return doc.descendants(&doc.index(), root).into_iter().find(|child| {
                layout.by_node.contains_key(child) && doc.element(child).is_some_and(|input| {
                    targets::toggle(input) && name.is_none_or(|name| input.attributes.get("id") == Some(name))
                })
            });
        }
        None
    }

    pub(crate) fn mobile_press(&self, ed: &Editor) -> Option<NodeId> {
        let hit = self.active.as_deref()?;
        if ed.agent_motion.reduced.get() || !ed.is_mobile_screen(&self.current) || !self.can_activate(&ed.doc, hit) {
            return None;
        }
        self.mobile_control(Some(hit))
    }
}

/// Keep the glass on the real backdrop. The compositor scales its lens,
/// children and rim together, without changing the saved transform.
pub(crate) fn press_feedback(pressed: Option<&str>, id: &str, [x, y, width, height]: [f32; 4], content: El) -> El {
    if pressed != Some(id) { return content; }
    let scale = 1. - (6. / width.max(1.)).min(0.065);
    rune::el().absolute(x, y).size(width.max(0.), height.max(0.)).child(
        content.absolute(0., 0.).scale(scale).scale_motion(Spring::new(0.13, 0.)).animated_changes()
    )
}
