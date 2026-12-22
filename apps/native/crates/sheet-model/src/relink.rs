//! Match local definitions without replacing live nodes or their external references.
use crate::{Document, Instance, Node, Operation, Override};
use std::collections::HashMap;

impl Document {
    /// Restrict candidates to a library selected by the caller. Never break ties by order.
    pub fn plan_relink(&self, id: &str, library: &[String]) -> Result<Operation, String> {
        let old = self.instances.get(id).ok_or("missing instance")?;
        let source = self
            .components
            .get(&old.component_id)
            .ok_or("missing definition")?;
        let mut candidates = library.iter().filter(|key| {
            self.components
                .get(*key)
                .is_some_and(|c| c.name == source.name)
        });
        let target = candidates.next().ok_or("no matching name")?;
        if candidates.next().is_some() {
            return Err("ambiguous library name".into());
        }
        let after = self.relinked(old, target)?;
        Ok(Operation::InstanceRelink {
            before: Box::new(old.clone()),
            after: Box::new(after),
        })
    }

    pub(crate) fn relinked(&self, old: &Instance, target: &str) -> Result<Instance, String> {
        let a = self
            .components
            .get(&old.component_id)
            .ok_or("missing source")?;
        let b = self.components.get(target).ok_or("missing target")?;
        if a.id == b.id {
            return Err("already linked".into());
        }
        if a.name.trim().is_empty()
            || a.name != b.name
            || a.props != b.props
            || a.stylesheet_id != b.stylesheet_id
            || a.program.is_some()
            || b.program.is_some()
            || old.source.is_some()
            || old.populated
            || a.slot_targets().next().is_some()
        {
            return Err("incompatible interface, slot or code usage".into());
        }
        if self.template_owner(&old.root_id).is_some() || self.parent_instance(old).is_some() {
            return Err("nested usage".into());
        }
        let ([left], [right]) = (&a.template_root_ids[..], &b.template_root_ids[..]) else {
            return Err("unsupported roots".into());
        };
        let live: HashMap<_, _> = old.bindings.iter().map(|(k, v)| (v, k)).collect();
        if live.len() != old.bindings.len()
            || live.get(left) != Some(&&old.root_id)
            || old.overrides.keys().any(|k| !old.bindings.contains_key(k))
        {
            return Err("unsupported bindings".into());
        }
        let mut next = old.clone();
        next.component_id = b.id.clone();
        let index = self.index();
        let mut stack = vec![(left, right)];
        let mut count = 0;
        while let Some((x, y)) = stack.pop() {
            count += 1;
            let id = *live.get(x).ok_or("partial bindings")?;
            if count > live.len()
                || self.is_bound(x)
                || self.is_bound(y)
                || (id != &old.root_id && self.instance_rooted_at(id).is_some())
            {
                return Err("nested template or instance".into());
            }
            let mut source = self.nodes.get(x).ok_or("missing template")?.clone();
            let dest = self.nodes.get(y).ok_or("missing template")?;
            source.set_id(y.clone());
            source.set_place(dest.parent_id().map(str::to_owned), dest.order());
            // Allow only paint color and root flex participation to differ. Journal the
            // old values (including absence), retaining explicit instance overrides.
            if let (Node::Element(s), Node::Element(t)) = (&mut source, dest) {
                for key in ["color", "flex-shrink"] {
                    if key == "flex-shrink" && x != left {
                        continue;
                    }
                    if s.styles.get(key) != t.styles.get(key) {
                        let Override::Attributes { properties, .. } = next
                            .overrides
                            .entry(id.clone())
                            .or_insert_with(|| Override::Attributes {
                                attributes: Default::default(),
                                properties: Default::default(),
                            })
                        else {
                            return Err("unsupported style override".into());
                        };
                        properties
                            .entry(key.into())
                            .or_insert_with(|| s.styles.get(key).cloned());
                        s.styles.remove(key);
                        if let Some(value) = t.styles.get(key) {
                            s.styles.insert(key.into(), value.clone());
                        }
                    }
                }
            }
            if source != *dest || index.children(x).len() != index.children(y).len() {
                return Err("different template content or geometry".into());
            }
            stack.extend(index.children(x).iter().zip(index.children(y)));
            next.bindings.insert(id.clone(), y.clone());
        }
        if count != live.len() {
            return Err("extra bindings".into());
        }
        for id in next.bindings.keys() {
            let node = self.nodes.get(id).ok_or("missing live node")?;
            for inst in [old, &next] {
                if self.render_live(inst, id)?.as_ref() != Some(node) {
                    return Err("live appearance would change".into());
                }
            }
        }
        Ok(next)
    }
}
