//! Versions and branch reviews count nodes, stylesheets and rules, components and instances by
//! id, plus the design's name and page settings. Bound instance nodes follow the template and
//! the override journal, which are counted where they change.

use std::collections::{BTreeMap, HashSet};

use serde::Serialize;

use crate::Document;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Diff {
    pub added: i64,
    pub removed: i64,
    pub changed: i64,
}

impl Diff {
    pub fn is_empty(&self) -> bool {
        self.added == 0 && self.removed == 0 && self.changed == 0
    }

    fn records<T: PartialEq>(&mut self, before: &BTreeMap<String, T>, after: &BTreeMap<String, T>) {
        for (id, a) in after {
            match before.get(id) {
                None => self.added += 1,
                Some(b) if b != a => self.changed += 1,
                Some(_) => {}
            }
        }
        self.removed += before.keys().filter(|id| !after.contains_key(*id)).count() as i64;
    }
}

impl Document {
    /// Whether `id` is an instance root whose canvas/slot `parent_id` and `order` are authored
    /// directly (rather than derived from an enclosing component template).
    fn has_authored_placement(&self, id: &str) -> bool {
        self.instances.values().any(|i| i.root_id == id)
            && !self.instances.values().any(|other| other.root_id != id && other.bindings.contains_key(id))
    }

    /// The editor only needs to know whether Commit should be enabled. Match
    /// `diff`'s treatment of derived bindings and ordering, stopping at the first change.
    pub fn differs(&self, next: &Document) -> bool {
        self.name != next.name
            || self.nodes.len() != next.nodes.len()
            || self.stylesheets.len() != next.stylesheets.len()
            || self.components != next.components
            || self.instances != next.instances
            || self.metadata.layer_states != next.metadata.layer_states
            || self.metadata.stage_colors != next.metadata.stage_colors
            || self.metadata.page != next.metadata.page
            || self.metadata.page_one_name != next.metadata.page_one_name
            || self.stylesheets.iter().any(|(id, before)| next.stylesheets.get(id).is_none_or(|after| {
                before.name != after.name || before.order != after.order || before.rules != after.rules
            }))
            || self.nodes.iter().any(|(id, before)| next.nodes.get(id).is_none_or(|after| {
                // Equal instance records above imply equal binding sets.
                !std::ptr::eq(before, after) && before != after && (
                    !self.is_bound(id)
                        || (self.has_authored_placement(id)
                            && (before.parent_id() != after.parent_id() || before.order() != after.order()))
                )
            }))
    }

    pub fn diff(&self, next: &Document) -> Diff {
        let mut d = Diff::default();
        d.changed += i64::from(self.name != next.name);
        d.changed += i64::from(self.metadata.stage_colors != next.metadata.stage_colors);
        d.changed += i64::from(self.metadata.page != next.metadata.page);
        d.changed += i64::from(self.metadata.page_one_name != next.metadata.page_one_name);
        let bound_before: HashSet<String> = self.bound_index().into_keys().collect();
        let bound_after: HashSet<String> = next.bound_index().into_keys().collect();
        let mut authored_roots: HashSet<&str> = next.instances.values().map(|i| i.root_id.as_str()).collect();
        for inst in next.instances.values() {
            for live in inst.bindings.keys() {
                if live != &inst.root_id {
                    authored_roots.remove(live.as_str());
                }
            }
        }
        for (id, after) in next.nodes.iter() {
            match self.nodes.get(id) {
                None => d.added += 1,
                Some(_) if self.layer_state(id) != next.layer_state(id) => d.changed += 1,
                Some(before) if bound_before.contains(id) && bound_after.contains(id) => {
                    if authored_roots.contains(id.as_str())
                        && (before.parent_id() != after.parent_id() || before.order() != after.order())
                    {
                        d.changed += 1;
                    }
                }
                Some(before) if before != after => d.changed += 1,
                Some(_) => {}
            }
        }
        d.removed += self.nodes.keys().filter(|id| !next.nodes.contains_key(*id)).count() as i64;
        for (id, after) in &next.stylesheets {
            let Some(before) = self.stylesheets.get(id) else {
                d.added += 1;
                continue;
            };
            if before.name != after.name || before.order != after.order {
                d.changed += 1;
            }
            let (b, a): (BTreeMap<_, _>, BTreeMap<_, _>) = (before.rules.iter().map(|(k, v)| (k.clone(), v)).collect(), after.rules.iter().map(|(k, v)| (k.clone(), v)).collect());
            d.records(&b, &a);
        }
        d.removed += self.stylesheets.keys().filter(|id| !next.stylesheets.contains_key(*id)).count() as i64;
        d.records(&self.components, &next.components);
        d.records(&self.instances, &next.instances);
        d
    }
}
