//! What a page of the web version is sent: a design, then what changed in it.

use serde::{Deserialize, Serialize};

use crate::{Document, ElementNode, Metadata, Namespace, Node, NodeId};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Guest {
    pub name: String,
    pub color: usize,
}

/// Where the design stands in Git. All empty outside a repository.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Git {
    /// `None` when Git has no branch checked out.
    pub branch: Option<String>,
    pub uncommitted: bool,
    /// Commits that touched the design, newest first.
    pub commits: Vec<Commit>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Commit {
    pub id: String,
    pub subject: String,
    pub author: String,
    pub at_ms: i64,
}

/// One message to a page. Only what changed since the last one is present.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Update {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub document: Option<Box<Document>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub change: Option<Change>,
    /// Moves when a stored image changes, so one that was missing is asked for again.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub assets: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub git: Option<Git>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub guests: Option<Vec<Guest>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub you: Option<String>,
    /// Moves with every state sent, so the page knows which of its edits
    /// this one has.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub turn: Option<u64>,
    /// The comments, grids and assets, as the library writes them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub beside: Option<serde_json::Value>,
}

/// The difference between two documents.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Change {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub nodes: Vec<Node>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub gone: Vec<NodeId>,
    /// Everything but the nodes, when any of it changed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rest: Option<Box<Document>>,
}

impl Change {
    pub fn between(old: &Document, new: &Document) -> Option<Change> {
        let mut change = Change::default();
        if !old.nodes.shares_storage(&new.nodes) {
            change.nodes = new.nodes.iter().filter(|(id, node)| {
                old.nodes.get(id).is_none_or(|before| !std::ptr::eq(before, *node) && before != *node)
            }).map(|(_, node)| node.clone()).collect();
            change.gone = old.nodes.keys().filter(|id| !new.nodes.contains_key(id)).cloned().collect();
        }
        if old.name != new.name || old.roots != new.roots || old.metadata != new.metadata || old.instances != new.instances
            || old.components != new.components
            || old.stylesheet_order != new.stylesheet_order || old.stylesheets != new.stylesheets
        {
            // A projection keeps no state for the layers it leaves out, and this one leaves out all.
            change.rest = Some(Box::new(Document { metadata: new.metadata.clone(), ..new.project(new.roots.clone(), []) }));
        }
        (change != Change::default()).then_some(change)
    }

    pub fn apply(self, doc: &mut Document) {
        if let Some(rest) = self.rest {
            let nodes = std::mem::take(&mut doc.nodes);
            *doc = Document { nodes, ..*rest };
        }
        for id in &self.gone {
            doc.nodes.remove(id);
        }
        for node in self.nodes {
            // Keeping the child index lets an edit inside one frame redraw that frame alone.
            let stays = doc.nodes.get(node.id()).is_some_and(|b| b.parent_id() == node.parent_id() && b.order() == node.order());
            if stays && let Some(slot) = doc.nodes.content_mut(node.id()) {
                *slot = node;
            } else {
                doc.nodes.insert(node.id().to_owned(), node);
            }
        }
    }
}

fn picture(src: &str) -> bool {
    let src = src.trim();
    crate::assets::id(src).is_some() || src.starts_with("data:image/")
        || src.starts_with("https://") || src.starts_with("http://") || src.starts_with('#')
}

fn draws(e: &ElementNode, key: &str, value: &str) -> bool {
    match key {
        "src" => e.tag == "img" && picture(value),
        "poster" => e.tag == "video" && picture(value),
        "href" | "xlink:href" => e.namespace == Namespace::Svg && (value.starts_with('#') || e.tag == "image" && picture(value)),
        "id" | "class" | "width" | "height" | "colspan" | "rowspan" | "dir" | "lang" | "type" | "checked" | "disabled"
        | "data-name" | "data-sheet-page" | "data-sheet-device" | "data-theme" | "data-tailwind"
        | "data-shader" | "data-shader-params" => true,
        crate::three::ATTRIBUTE => crate::three::Scene::parse(value).is_ok(),
        _ if crate::frames::status::attribute(key) => {
            crate::frames::DeviceFrame::phone_from_attributes(&e.attributes).is_some() && crate::frames::status::valid(key, value)
        }
        _ if key.starts_with("data-scope_") => true,
        _ => e.namespace == Namespace::Svg && !key.starts_with("data-") && !key.starts_with("aria-")
            && !key.to_ascii_lowercase().starts_with("on") && !matches!(key, "title" | "alt" | "style"),
    }
}

impl Document {
    pub fn for_guests(&self) -> Document {
        let index = self.index();
        let visible = |id: &str| !self.layer_state(id).hidden && self.nodes.get(id).is_some_and(|node| {
            node.as_element().is_none_or(|e| !matches!(e.tag.as_str(), "script" | "style" | "template" | "metadata")
                && !e.attributes.contains_key("hidden") && !e.styles.get("display").is_some_and(|s| s.trim().eq_ignore_ascii_case("none")))
        });
        let roots: Vec<NodeId> = self.roots.iter().filter(|id| visible(id)).cloned().collect();
        let mut stack: Vec<&str> = roots.iter().map(String::as_str).collect();
        let mut keep = Vec::with_capacity(self.nodes.len());
        while let Some(id) = stack.pop() {
            keep.push(id.to_owned());
            stack.extend(index.children(id).iter().map(String::as_str).filter(|id| visible(id)));
        }
        let mut nodes = self.nodes.subset(keep);
        let safe = |value: &str| crate::assets::urls(value).all(|(_, src)| picture(src));
        for (id, node) in nodes.iter_mut() {
            let Node::Element(e) = node else { continue };
            if let Some(original) = self.element(id) {
                e.attributes.retain(|key, value| draws(original, key, value));
            }
            e.styles.retain(|_, value| safe(value));
        }
        let mut stylesheets = self.stylesheets.clone();
        for sheet in stylesheets.values_mut() {
            if sheet.name != crate::tailwind::STYLESHEET { sheet.name.clear(); }
            for rule in sheet.rules.values_mut() {
                rule.declarations.retain(|_, value| safe(value));
            }
        }
        let mut stage_colors = self.metadata.stage_colors.clone();
        if let Some(colors) = &mut stage_colors {
            colors.retain(|id, _| id == crate::STAGE_MAIN_KEY || nodes.contains_key(id) && self.is_page_node(id));
        }
        Document {
            model: self.model.clone(), schema_version: self.schema_version, id: String::new(), name: self.name.clone(),
            nodes, roots, stylesheets, stylesheet_order: self.stylesheet_order.clone(),
            components: Default::default(), instances: Default::default(),
            metadata: Metadata {
                page: self.metadata.page, page_one_name: self.metadata.page_one_name.clone(), stage_colors,
                declarations_ordered: self.metadata.declarations_ordered, ..Metadata::default()
            },
        }
    }
}
