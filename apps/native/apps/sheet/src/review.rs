//! Describe the entire proposed draft, including edits outside comment crops.

use std::collections::BTreeSet;

use sheet_model::{Document, Node};

#[derive(Clone, Debug)]
pub struct Change {
    pub location: String,
    pub detail: String,
}

pub const PAGE_SIZE: usize = 24;

pub fn layer_label(doc: &Document, id: &str) -> String {
    let text = match doc.nodes.get(id) {
        Some(Node::Text(t)) => Some(&t.text),
        Some(Node::Element(e)) if !e.attributes.contains_key(sheet_model::NAME_ATTRIBUTE) => {
            match doc.index().children(id) {
                [only] => match doc.nodes.get(only) {
                    Some(Node::Text(t)) => Some(&t.text),
                    _ => None,
                },
                _ => None,
            }
        }
        _ => None,
    };
    match text.map(|s| s.trim()).filter(|s| !s.is_empty()) {
        Some(s) => s.chars().take(100).collect(),
        None => doc.layer_name(id),
    }
}

fn location(doc: &Document, id: &str) -> String {
    let mut root = id;
    while let Some(parent) = doc.nodes.get(root).and_then(Node::parent_id) {
        if doc.is_page_node(parent) {
            break;
        }
        root = parent;
    }
    let page = if doc.is_page_node(root) { Some(root) } else { doc.nodes.get(root).and_then(Node::parent_id) };
    let name = page
        .and_then(|p| doc.element(p)?.attributes.get(sheet_model::PAGE_ATTRIBUTE))
        .or(doc.metadata.page_one_name.as_ref())
        .map(String::as_str)
        .unwrap_or(sheet_model::pages::IMPLICIT_PAGE_NAME);
    if page == Some(root) { name.into() } else { format!("{name} / {}", layer_label(doc, root)) }
}

fn node_detail(old: Option<&Node>, new: Option<&Node>, label: &str) -> String {
    match (old, new) {
        (None, _) => format!("Added {label}"),
        (_, None) => format!("Removed {label}"),
        (Some(Node::Text(a)), Some(Node::Text(b))) if a.text != b.text => format!("“{}” → “{}”", a.text, b.text),
        (Some(Node::Element(a)), Some(Node::Element(b))) => {
            let mut fields = Vec::new();
            if a.tag != b.tag {
                fields.push(format!("{} → {}", a.tag, b.tag));
            }
            if a.parent_id != b.parent_id || a.order != b.order {
                fields.push("Layer position".into());
            }
            for (from, to) in [(&a.styles, &b.styles), (&a.attributes, &b.attributes)] {
                for k in from.keys().chain(to.keys()).collect::<BTreeSet<_>>() {
                    if from.get(k) != to.get(k) {
                        let show = |v: Option<&String>| {
                            v.map(|s| s.chars().take(120).collect::<String>()).unwrap_or_else(|| "unset".into())
                        };
                        fields.push(format!("{k} {} → {}", show(from.get(k)), show(to.get(k))));
                    }
                }
            }
            format!("{label} · {}", fields.join(" · "))
        }
        _ => format!("Moved or replaced {label}"),
    }
}

pub fn changes(base: &Document, draft: &Document) -> Vec<Change> {
    let mut rows = Vec::new();
    if base.name != draft.name {
        rows.push(Change { location: "Design name".into(), detail: format!("{} → {}", base.name, draft.name) });
    }
    for id in base.nodes.keys().chain(draft.nodes.keys()).collect::<BTreeSet<_>>() {
        let (from, to) = (base.nodes.get(id), draft.nodes.get(id));
        if from == to {
            continue;
        }
        let doc = if to.is_some() { draft } else { base };
        rows.push(Change { location: location(doc, id), detail: node_detail(from, to, &layer_label(doc, id)) });
    }
    for id in base.stylesheets.keys().chain(draft.stylesheets.keys()).collect::<BTreeSet<_>>() {
        let (a, b) = (base.stylesheets.get(id), draft.stylesheets.get(id));
        if a != b
            && let Some(sheet) = b.or(a)
        {
            let keys = a.into_iter().chain(b).flat_map(|s| s.rules.keys()).collect::<BTreeSet<_>>();
            let selectors: Vec<_> = keys
                .into_iter()
                .filter_map(|key| {
                    let (old, new) = (a.and_then(|s| s.rules.get(key)), b.and_then(|s| s.rules.get(key)));
                    if old == new {
                        return None;
                    }
                    Some(new.or(old)?.selector.as_str())
                })
                .collect();
            rows.push(Change {
                location: "Stylesheet".into(),
                detail: format!("{} {}", sheet.name, selectors.join(", ")),
            });
        }
    }
    for id in base.components.keys().chain(draft.components.keys()).collect::<BTreeSet<_>>() {
        let (a, b) = (base.components.get(id), draft.components.get(id));
        if a != b
            && let Some(c) = b.or(a)
        {
            rows.push(Change { location: "Component".into(), detail: c.name.clone() });
        }
    }
    for id in base.instances.keys().chain(draft.instances.keys()).collect::<BTreeSet<_>>() {
        let (a, b) = (base.instances.get(id), draft.instances.get(id));
        if a != b
            && let Some(instance) = b.or(a)
        {
            let doc = if b.is_some() { draft } else { base };
            rows.push(Change {
                location: location(doc, &instance.root_id),
                detail: format!("Instance · {}", layer_label(doc, &instance.root_id)),
            });
        }
    }
    let (a, b) = (&base.metadata, &draft.metadata);
    if a.page != b.page || a.page_one_name != b.page_one_name || a.stage_colors != b.stage_colors {
        rows.push(Change { location: "Page settings".into(), detail: "Page size, name or stage color".into() });
    }
    rows.sort_by(|a, b| a.location.cmp(&b.location));
    rows
}

pub fn summary(changes: &[Change]) -> String {
    let areas = changes.iter().map(|c| &c.location).collect::<BTreeSet<_>>().len();
    let records = if changes.len() == 1 { "change" } else { "changes" };
    let places = if areas == 1 { "area" } else { "areas" };
    format!("{} {records} in {areas} {places}", changes.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use sheet_model::{Operation, Transaction, ops::NodePatch};

    #[test]
    fn a_review_lists_both_frames_and_requires_an_explicit_conflict_choice() {
        let mut app = crate::App::init_at(":memory:".into(), true);
        app.create();
        let mut draft = String::new();
        app.with_editor(|ed, db| {
            for (name, text) in [("Departures", "My journey"), ("Ticket", "Your ticket")] {
                ed.add_frame(db, 360.0, 720.0, name);
                ed.transact(
                    db,
                    Transaction::new(
                        "Label",
                        vec![Operation::NodeInsert {
                            node: Node::Text(sheet_model::TextNode {
                                id: name.into(),
                                parent_id: ed.selected.clone(),
                                text: text.into(),
                                order: 1.0,
                            }),
                        }],
                    ),
                );
            }
            draft = db.create_draft(&ed.design.id, "Update booking").expect("draft").id;
            let title = |id: &str, text: &str| Operation::NodePatch {
                id: id.into(),
                patch: NodePatch::Text { text: text.into() },
            };
            let tx = Transaction::new(
                "Two screens",
                vec![title("Departures", "Travel"), title("Ticket", "Booking confirmed")],
            );
            db.apply_draft_tx(&ed.design.id, &draft, 0, &tx).expect("proposal");
            ed.transact(db, Transaction::new("Edit on Main", vec![title("Departures", "Schedule")]));
            ed.review_branch(db, &draft, None);
            let review = ed.review.as_ref().expect("review");
            assert_eq!(review.changes.len(), 2);
            assert!(
                review.changes.iter().any(|c| c.location.contains("Ticket") && c.detail.contains("Booking confirmed"))
            );
            assert_eq!(review.comparison.unresolved.len(), 1);
            ed.apply_branch(db);
            assert!(ed.review.is_some());
            assert!(ed.branch.is_none());
        });
        let mut rt = rune::Runtime::new(app, crate::view, (640.0, 413.0), rune::Env::default());
        rt.on_key = Some(crate::on_key);
        rt.frame(0.0);
        assert!(rt.find("review/apply").is_none());
        rt.click("review/cancel");
        assert!(rt.state.editor().expect("editor").review.is_none());
        rt.state.with_editor(|ed, db| ed.review_branch(db, &draft, None));
        rt.frame(0.5);
        rt.update(|_, tx| tx.focus("review/all-branch", true));
        rt.frame(0.52);
        rt.key(rune::KeyEvent { key: rune::Key::Tab, mods: rune::Mods::default() });
        rt.frame(0.54);
        let focus = rt.elements().into_iter().find(|e| e.focused).and_then(|e| e.key);
        assert_eq!(focus.as_deref(), Some("review/main/node:Departures:text"));
        rt.key(rune::KeyEvent { key: rune::Key::Text(" ".into()), mods: rune::Mods::default() });
        rt.frame(0.56);
        let review = rt.state.editor().expect("editor").review.as_ref().expect("review");
        assert_eq!(review.picks.get("node:Departures:text"), Some(&sheet_model::merge::Side::Main));
        assert!(rt.find("review/apply").is_some());
        rt.click("review/branch/node:Departures:text");
        rt.click("review/apply");
        let ed = rt.state.editor().expect("editor");
        assert!(ed.review.is_none() && ed.branch.is_none());
        assert!(matches!(ed.doc.nodes.get("Ticket"), Some(Node::Text(t)) if t.text == "Booking confirmed"));
        assert!(matches!(ed.doc.nodes.get("Departures"), Some(Node::Text(t)) if t.text == "Travel"));
    }
}
