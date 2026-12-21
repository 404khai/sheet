//! The editor and CI compare the same rendered frames. A shared variable can
//! change every screen without changing a single layer in the document.
use sheet_model::Document;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::sync::Arc;

use super::{BoxTransform, CaptureError, ImageFormat, PagePreview, PreviewOptions, draw_observed, page_preview};
use crate::Images;

pub struct Frame {
    pub label: String,
    pub png: Vec<u8>,
    pub region: [f32; 4],
}

pub struct Change {
    pub before: Option<Frame>,
    pub after: Option<Frame>,
}

impl Change {
    pub fn label(&self) -> &str {
        self.after.as_ref().or(self.before.as_ref()).map_or("Frame", |f| &f.label)
    }

    pub fn description(&self) -> String {
        let (Some(a), Some(b)) = (&self.before, &self.after) else { return self.label().to_owned() };
        let mut name = if a.label == b.label { b.label.clone() } else { format!("{} → {}", a.label, b.label) };
        if a.region != b.region {
            let geometry = |[x, y, w, h]: [f32; 4]| format!("({x:.1}, {y:.1}) {w:.1} × {h:.1}");
            name.push_str(&format!(" · {} → {}", geometry(a.region), geometry(b.region)));
        }
        name
    }

    pub fn kind(&self) -> &'static str {
        match (&self.before, &self.after) {
            (None, _) => "Added",
            (_, None) => "Removed",
            (Some(a), Some(b)) if a.png == b.png && a.region[2..] != b.region[2..] => "Resized",
            (Some(a), Some(b)) if a.png == b.png && a.region != b.region => "Moved",
            (Some(a), Some(b)) if a.png == b.png => "Renamed",
            _ => "Modified",
        }
    }
}

pub struct Comparison {
    pub changes: Vec<Change>,
    pub incomplete: bool,
}

struct Candidate {
    view: Rc<PagePreview>,
    index: usize,
    label: String,
    region: [f32; 4],
}

impl Candidate {
    /// Compare the final cascade and geometry, including anonymous text boxes.
    /// Authored nodes alone miss variables, sibling selectors and reflow.
    /// SVG subtrees and shaders have additional paint inputs, so render them.
    fn unchanged(&self, other: &Self) -> bool {
        let (a, b) = (&self.view.scene, &other.view.scene);
        if self.label != other.label
            || self.region != other.region
            || a.background != b.background
            || !self.view.surfaces.is_empty()
            || !other.view.surfaces.is_empty()
        {
            return false;
        }
        let mut stack = vec![(self.index, other.index)];
        while let Some((i, j)) = stack.pop() {
            let (x, y) = (&a.layout.boxes[i], &b.layout.boxes[j]);
            let (left, right) = (&a.styled.nodes[x.styled], &b.styled.nodes[y.styled]);
            if x.rect != y.rect
                || x.content_size != y.content_size
                || x.anonymous != y.anonymous
                || matches!(x.content, sheet_layout::Content::Svg)
                || x.content != y.content
                || left.source != right.source
                || left.attributes != right.attributes
                || left.style != right.style
                || x.children.len() != y.children.len()
            {
                return false;
            }
            stack.extend(x.children.iter().copied().zip(y.children.iter().copied()));
        }
        true
    }

    fn render(self, budget: &mut usize) -> Result<Frame, CaptureError> {
        let [_, _, w, h] = self.region;
        let (_, scale) = PreviewOptions::new(1., Some(900_000), None)?.fit(w, h, 2.)?;
        let mut scene = self.view.crop(self.region)?;
        scene.screen = Some(self.index);
        let (capture, ()) = draw_observed(scene, scale, ImageFormat::Png, true, |_, _| ())?;
        *budget = budget
            .checked_sub(capture.bytes.len())
            .ok_or(CaptureError::InvalidPreview("Comparison exceeds 128 MiB of previews. Split the design into smaller documents."))?;
        Ok(Frame { label: self.label, png: capture.bytes, region: self.region })
    }
}

fn frames(doc: Arc<Document>, images: &Images) -> BTreeMap<String, Candidate> {
    let mut out = BTreeMap::new();
    let index = doc.index();
    for page in doc.pages() {
        let roots = match &page.id {
            Some(id) if !doc.is_bounded_page(&page.id) => index.children(id).to_vec(),
            _ => doc.visible_roots(&page.id),
        };
        if roots.is_empty() {
            continue;
        }
        let view = Rc::new(page_preview(doc.clone(), &page.id, images));
        let s = &view.scene;
        for id in roots {
            let Some(&i) = s.layout.by_node.get(&id) else { continue };
            let b = &s.layout.boxes[i];
            let style = &s.styled.nodes[b.styled].style;
            if !style.visible || style.opacity <= 0. {
                continue;
            }
            let region = BoxTransform::new(b.rect, style).bounds(b.rect);
            let [_, _, w, h] = region;
            if w <= 0. || h <= 0. {
                continue;
            }
            out.insert(id.clone(), Candidate { label: format!("{} / {}", page.name, doc.layer_name(&id)), view: view.clone(), index: i, region });
        }
    }
    out
}

pub fn compare(before: Arc<Document>, left: &Images, after: Arc<Document>, right: &Images) -> Result<Comparison, CaptureError> {
    let (changes, incomplete) = Images::failing(|| compare_frames(before, left, after, right));
    Ok(Comparison { changes: changes?, incomplete })
}

fn compare_frames(before: Arc<Document>, left: &Images, after: Arc<Document>, right: &Images) -> Result<Vec<Change>, CaptureError> {
    let mut budget = 128 * 1024 * 1024;
    // Separate commits can contain different image bytes under the same ID.
    let shared_assets =
        std::ptr::eq(left, right) || (sheet_model::assets::references(&before).is_empty() && sheet_model::assets::references(&after).is_empty());
    let mut a = frames(before, left);
    let mut b = frames(after, right);
    let ids: BTreeSet<_> = a.keys().chain(b.keys()).cloned().collect();
    let mut changes = Vec::new();
    for id in ids {
        let before = a.remove(&id);
        let after = b.remove(&id);
        if shared_assets
            && let (Some(x), Some(y)) = (&before, &after)
            && x.unchanged(y)
        {
            continue;
        }
        let before = before.map(|f| f.render(&mut budget)).transpose()?;
        let after = after.map(|f| f.render(&mut budget)).transpose()?;
        if let (Some(x), Some(y)) = (&before, &after)
            && x.png == y.png
            && x.region == y.region
            && x.label == y.label
        {
            continue;
        }
        changes.push(Change { before, after });
    }
    changes.sort_by(|a, b| a.label().cmp(b.label()));
    Ok(changes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sheet_model::{
        Operation, Transaction,
        frames::{FrameSpec, frame_node},
    };

    #[test]
    fn denied_images_make_even_identical_pixels_incomplete() {
        let node = frame_node(FrameSpec { parent: None, order: 1., name: "Logo", width: 64., height: 48., left: 0., top: 0. });
        let image = |mut node: sheet_model::Node, src: &str| {
            if let sheet_model::Node::Element(e) = &mut node {
                e.tag = "img".into();
                e.attributes.insert("src".into(), src.into());
            }
            Arc::new(Document::empty("demo", "Checkout", 0.).apply(&Transaction::new("Logo", vec![Operation::NodeInsert { node }])).expect("insert").document)
        };
        let images = Images::embedded(Arc::new(|_| panic!("external images must stay blocked")));
        let left = image(node.clone(), "https://example.invalid/logo.png");
        let right = image(node, "file:///private/logo.png");
        let result = compare(left, &images, right, &images).expect("comparison");
        assert!(result.incomplete);
        assert!(images.is_empty());
    }

    #[test]
    fn shared_color_changes_only_consuming_frames() {
        let mut doc = Document::empty("demo", "Checkout", 0.);
        let mut ops = doc.variable_ops(&[("brand".into(), Some("#1474de".into()))].into()).expect("color");
        for (n, name) in ["Pay", "Cart", "Other"].iter().enumerate() {
            let mut node = frame_node(FrameSpec { parent: None, order: n as f64, name, width: 64., height: 48., left: n as f64 * 80., top: 0. });
            if n < 2
                && let sheet_model::Node::Element(e) = &mut node
            {
                e.styles.insert("background".into(), "var(--brand)".into());
            }
            ops.push(Operation::NodeInsert { node });
        }
        doc = doc.apply(&Transaction::new("Add", ops)).expect("insert").document;
        let ops = doc.variable_ops(&[("brand".into(), Some("#ff6900".into()))].into()).expect("color");
        let next = doc.apply(&Transaction::new("Recolor", ops)).expect("recolor").document;
        assert_eq!(next.nodes, doc.nodes);
        let images = Images::embedded(Arc::new(|_| None));
        let result = compare(Arc::new(doc), &images, Arc::new(next), &images).expect("comparison");
        assert_eq!(result.changes.iter().map(Change::label).collect::<Vec<_>>(), ["Page 1 / Cart", "Page 1 / Pay"]);
    }
}
