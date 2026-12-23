//! Read import scopes from the same revision log as the design, including older
//! imports that lack source symbols but have explicit instance IDs.
use crate::{Db, DbError, LOCAL_USER, sql};
use sheet_model::{
    Document, Operation, Transaction,
    ops::{FigmaMaster, FigmaSources},
};
use std::collections::{BTreeMap, BTreeSet, HashMap};

pub struct ImportBatch {
    pub revision: i64,
    pub sources: FigmaSources,
    pub definitions: Vec<String>,
    pub instances: Vec<String>,
}

impl Db {
    pub fn figma_imports(&self, design: &str, through: i64) -> Result<Vec<ImportBatch>, DbError> {
        let mut stmt = self
            .conn
            .prepare(
                r#"SELECT revision, "transaction" FROM canvas_transaction
            WHERE user_id=? AND design_id=? AND target_key='main' AND revision<=? AND author_user_id='editor'
            AND json_extract("transaction",'$.label')='Import from Figma' ORDER BY revision"#,
            )
            .map_err(sql("find Figma imports"))?;
        let mut rows = stmt
            .query(rusqlite::params![LOCAL_USER, design, through])
            .map_err(sql("read Figma imports"))?;
        let mut batches = vec![];
        while let Some(row) = rows.next().map_err(sql("read Figma revision"))? {
            let revision = row.get(0).map_err(sql("read revision"))?;
            let body: String = row.get(1).map_err(sql("read import"))?;
            let tx: Transaction =
                serde_json::from_str(&body).map_err(|err| DbError::Invalid(err.to_string()))?;
            let mut batch = ImportBatch {
                revision,
                sources: *tx.figma.unwrap_or_default(),
                definitions: vec![],
                instances: vec![],
            };
            for op in tx.operations {
                match op {
                    Operation::ComponentDefine { component, .. } => {
                        batch.definitions.push(component.id)
                    }
                    Operation::InstanceCreate { id: Some(id), .. } => batch.instances.push(id),
                    _ => {}
                }
            }
            batches.push(batch);
        }
        Ok(batches)
    }
}

#[derive(Default)]
pub struct Review {
    pub groups: BTreeMap<String, Vec<Operation>>,
    pub skipped: BTreeMap<String, usize>,
    pub total: usize,
    pub conflicts: BTreeSet<(String, String)>,
}

impl Review {
    // A parent swap replaces the bindings needed to link a nested copy.
    // Keep both options available, but require a choice before applying.
    fn check_overlap(&mut self) {
        let mut claimed: HashMap<String, Vec<&String>> = HashMap::new();
        for (name, ops) in &self.groups {
            for op in ops {
                let mut claim = |instance: &sheet_model::Instance| {
                    for node in instance.bindings.keys() {
                        let owners = claimed.entry(node.clone()).or_default();
                        for &previous in owners.iter() {
                            self.conflicts.insert((previous.clone(), name.clone()));
                        }
                        owners.push(name);
                    }
                };
                match op {
                    Operation::InstanceRelink { before, .. } => claim(before),
                    Operation::InstanceBindLayers { records, .. } => {
                        for record in records {
                            claim(&record.instance);
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    pub fn conflict(&self, excluded: &BTreeSet<String>) -> Option<&(String, String)> {
        self.conflicts
            .iter()
            .find(|(a, b)| !excluded.contains(a) && !excluded.contains(b))
    }
}

/// Check both directions, restricted to pairs involving a newly successful import.
/// Results are separate choices: competing directions are never combined.
pub fn discover(
    doc: &Document,
    batches: &[ImportBatch],
    revisions: &[i64],
) -> Vec<(usize, usize, Review)> {
    discover_while(doc, batches, revisions, || true)
}

pub fn discover_while(
    doc: &Document,
    batches: &[ImportBatch],
    revisions: &[i64],
    mut active: impl FnMut() -> bool,
) -> Vec<(usize, usize, Review)> {
    let mut found = Vec::new();
    for (kit, source) in batches.iter().enumerate() {
        for (lib, library) in batches.iter().enumerate() {
            if kit == lib
                || library.definitions.is_empty()
                || !(revisions.contains(&source.revision) || revisions.contains(&library.revision))
            {
                continue;
            }
            if !active() {
                return Vec::new();
            }
            let report = source.review_while(doc, library, |_, _| active());
            if !report.groups.is_empty() {
                found.push((lib, kit, report));
            }
        }
    }
    found
}

fn shared(a: &FigmaMaster, b: &FigmaMaster) -> bool {
    a.key
        .iter()
        .chain(&a.history)
        .any(|k| !k.is_empty() && b.key.iter().chain(&b.history).any(|other| other == k))
}

impl ImportBatch {
    pub fn title(&self) -> String {
        format!(
            "{} · revision {} · {} components",
            self.sources.name.as_deref().unwrap_or("Figma import"),
            self.revision,
            self.definitions.len()
        )
    }

    /// An import can predate provenance tracking. In that case only existing
    /// Sheet instances (never loose layers) can use structural matching.
    pub fn review(
        &self,
        doc: &Document,
        library: &Self,
        mut progress: impl FnMut(usize, usize),
    ) -> Review {
        self.review_while(doc, library, |i, n| {
            progress(i, n);
            true
        })
    }

    pub fn review_while(
        &self,
        doc: &Document,
        library: &Self,
        mut progress: impl FnMut(usize, usize) -> bool,
    ) -> Review {
        let mut report = Review::default();
        let links = sheet_model::relink::LayerIndex::new(doc);
        let mut candidates: HashMap<&str, Vec<&String>> = HashMap::new();
        for id in &library.definitions {
            if let Some(c) = doc.components.get(id) {
                candidates.entry(&c.name).or_default().push(id);
            }
        }
        let roots: HashMap<_, _> = self
            .instances
            .iter()
            .filter_map(|id| doc.instances.get(id).map(|i| (i.root_id.as_str(), i)))
            .collect();
        let mut refs: BTreeMap<&str, Option<&FigmaMaster>> = self
            .sources
            .references
            .iter()
            .map(|(root, guid)| (root.as_str(), self.sources.masters.get(guid)))
            .collect();
        for root in roots.keys() {
            refs.entry(root).or_default();
        }
        report.total = refs.len();
        let mut available =
            sheet_model::components::MAX_INSTANCES.saturating_sub(doc.instances.len());
        for (index, (root, source)) in refs.into_iter().enumerate() {
            if index % 32 == 0 && !progress(index, report.total) {
                return Review::default();
            }
            let old = roots.get(root);
            let result = (|| -> Result<_, String> {
                let name = source
                    .map(|s| s.name.as_str())
                    .or_else(|| {
                        old.and_then(|i| doc.components.get(&i.component_id))
                            .map(|c| c.name.as_str())
                    })
                    .ok_or("Missing original symbol")?;
                let named = candidates.get(name).ok_or("No matching library name")?;
                let matches: Vec<_> = named
                    .iter()
                    .copied()
                    .filter(|id| {
                        let target = library
                            .sources
                            .definitions
                            .get(*id)
                            .and_then(|g| library.sources.masters.get(g));
                        source.zip(target).is_some_and(|(a, b)| shared(a, b))
                    })
                    .collect();
                let target = match matches.as_slice() {
                    [id] => *id,
                    [] if old.is_some() && named.len() == 1 => {
                        let dest = library
                            .sources
                            .definitions
                            .get(named[0])
                            .and_then(|g| library.sources.masters.get(g));
                        if source.zip(dest).is_some_and(|(a, b)| {
                            (a.key.is_some() || !a.history.is_empty())
                                && (b.key.is_some() || !b.history.is_empty())
                        }) {
                            return Err("Conflicting library identities".into());
                        }
                        named[0]
                    }
                    [] if named.len() == 1 => return Err("No shared published identity".into()),
                    _ => return Err("Ambiguous library match".into()),
                };
                let op = if let Some(instance) = old {
                    if !self.definitions.contains(&instance.component_id) {
                        return Err("Already linked or changed".into());
                    }
                    doc.plan_relink(&instance.id, std::slice::from_ref(target))?
                } else {
                    links.plan(doc, root, target)?
                };
                if let Operation::InstanceBindLayers { records, .. } = &op {
                    available = available
                        .checked_sub(records.len())
                        .ok_or("Instance limit")?;
                }
                Ok((name.to_string(), op))
            })();
            match result {
                Ok((name, op)) => report.groups.entry(name).or_default().push(op),
                Err(reason) => *report.skipped.entry(reason).or_default() += 1,
            }
        }
        report.check_overlap();
        progress(report.total, report.total);
        report
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlapping_parent_and_child_require_a_choice() {
        let instance = |root: &str| sheet_model::Instance {
            id: root.into(),
            root_id: root.into(),
            component_id: "component".into(),
            bindings: [("icon".into(), "template".into())].into(),
            overrides: Default::default(),
            props: Default::default(),
            source: None,
            populated: false,
        };
        let mut review = Review::default();
        review.groups.insert(
            "Row".into(),
            vec![Operation::InstanceRelink {
                before: Box::new(instance("row")),
                after: Box::new(instance("row")),
            }],
        );
        review.groups.insert(
            "Icon".into(),
            vec![Operation::InstanceBindLayers {
                records: vec![sheet_model::relink::LayerLink {
                    instance: instance("icon"),
                    parent: Some("row".into()),
                    moved: Default::default(),
                }],
                detach: false,
            }],
        );
        review.check_overlap();
        assert!(review.conflict(&BTreeSet::new()).is_some());
        for name in ["Row", "Icon"] {
            assert!(review.conflict(&[name.to_owned()].into()).is_none());
        }
    }

    #[test]
    fn local_ids_do_not_establish_identity_and_move_history_does() {
        let mut a = FigmaMaster {
            guid: "1:2".into(),
            name: "Icon".into(),
            key: None,
            history: vec![],
        };
        let mut b = a.clone();
        assert!(!shared(&a, &b));
        a.key = Some("first".into());
        b.key = Some("second".into());
        assert!(!shared(&a, &b));
        b.guid = "9:99".into();
        b.history.push("first".into());
        assert!(shared(&a, &b));
        a.history.push("original".into());
        b.history = vec!["original".into()];
        assert!(shared(&a, &b));
    }
}
