//! Browser geometry is untrusted. Accept a flat, parent-first list of paint boxes,
//! never markup, source URLs, selectors, page-supplied ids or model operations.
mod chrome;
use crate::tools::{Out, ToolError, load, opt_str, str_arg};
use serde::Deserialize;
use serde_json::{Value, json};
use sheet_db::{Applied, Db, ImportAsset};
use sheet_model::{
    ApplyError, Document, ElementNode, NAME_ATTRIBUTE, Namespace, Node, NodeId, Operation, TextNode, Transaction,
    frames::{FrameSpec, frame_node, px},
    new_id,
    ops::NodePatch,
};
use std::collections::{BTreeMap, HashSet};

/// Source builds: Chrome derives this ID from `key` in the extension manifest.
pub(super) const ORIGIN: &str = "chrome-extension://ajploeopenkcmndaloiimakhbmdcbceg";
/// The Chrome Web Store signs its package with its own key, so its ID differs.
pub(super) const STORE_ORIGIN: &str = "chrome-extension://icmnokbonindkmpchfhdepkjoeahejjh";
pub(super) const LIMIT: usize = 32 * 1024 * 1024;

/// The reply, what was written and the lock taken for it. `changed` starts with the frame and ends with removed layers.
type Saved<L> = Result<(Value, Applied, L), ToolError>;

#[derive(Deserialize)]
pub(super) struct Snapshot {
    name: String,
    width: u32,
    height: u32,
    layers: Vec<Layer>,
    png: Option<String>,
}

#[derive(Deserialize)]
struct Layer {
    parent: Option<usize>,
    name: String,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    styles: sheet_model::Props,
    text: Option<String>,
    #[serde(default)]
    baseline: Option<f64>,
    raster: bool,
}

fn safe_style(key: &str, value: &str) -> bool {
    let allowed = matches!(
        key,
        "background-color"
            | "background-image"
            | "background-size"
            | "background-position"
            | "background-repeat"
            | "background-clip"
            | "mask-image"
            | "mask-size"
            | "mask-position"
            | "mask-repeat"
            | "clip-path"
            | "transform"
            | "transform-origin"
            | "filter"
            | "backdrop-filter"
            | "mix-blend-mode"
            | "outline-width"
            | "outline-style"
            | "outline-color"
            | "outline-offset"
            | "opacity"
            | "overflow"
            | "overflow-x"
            | "overflow-y"
            | "box-shadow"
            | "z-index"
            | "font-family"
            | "font-weight"
            | "font-style"
            | "font-size"
            | "letter-spacing"
            | "color"
            | "text-align"
            | "text-transform"
            | "text-decoration-line"
            | "text-decoration-color"
            | "text-decoration-style"
            | "text-decoration-thickness"
            | "text-underline-offset"
            | "word-spacing"
            | "font-variant-numeric"
            | "font-feature-settings"
            | "-webkit-text-stroke-width"
            | "-webkit-text-stroke-color"
            | "text-shadow"
            | "line-height"
            | "white-space"
            | "direction"
    ) || ["top", "right", "bottom", "left"].iter().any(|side| {
        key.strip_prefix("border-")
            .and_then(|k| k.strip_prefix(side))
            .is_some_and(|v| {
                matches!(
                    v,
                    "-width" | "-color" | "-style" | "-left-radius" | "-right-radius"
                )
            })
    });
    allowed
        && value.len() <= 2048
        && !value.contains([';', '{', '}', '<', '>', '\\', '@'])
        && !value.contains("/*")
        && !value.to_ascii_lowercase().contains("url")
        && (!matches!(key, "background-image" | "mask-image")
            || ["linear-gradient(", "radial-gradient(", "conic-gradient(", "repeating-linear-gradient(", "repeating-radial-gradient("]
                .iter().any(|prefix| value.starts_with(prefix))
                && !value.contains('"')
                && !value.contains('\''))
}

/// Scripts whose letters join or stack, so spacing them out breaks words.
fn joins(c: char) -> bool {
    matches!(c, '\u{0590}'..='\u{109F}' | '\u{1780}'..='\u{18AF}' | '\u{FB1D}'..='\u{FDFF}' | '\u{FE70}'..='\u{FEFF}')
}

/// Name the font Sheet will really draw first, keeping the page's own list behind it.
fn pick_font(styles: &mut sheet_model::Props) {
    let Some(list) = styles.get("font-family") else { return };
    let first = sheet_css::tokens::split_top(list, ',').first().map_or("", |f| f.trim().trim_matches(['"', '\'']));
    if let Some(family) = sheet_render::fonts::available(list).filter(|family| !family.eq_ignore_ascii_case(first)) {
        let named = if family.contains(' ') { format!("\"{family}\"") } else { family };
        styles.insert("font-family".into(), format!("{named}, {list}"));
    }
}

/// Sheet may draw a page's font with a local one that is wider or narrower, which would run the line
/// into its neighbours or leave a gap. Space the letters, then shrink the type, until it fits the
/// measured width.
fn fit_text(styles: &mut sheet_model::Props, text: &str, width: f64) {
    use sheet_css::style::TextTransform;
    const LIMIT_EM: f32 = 0.04;
    const SMALLEST: f32 = 0.5;
    let px = |key: &str| styles.get(key).and_then(|v| v.strip_suffix("px")?.parse::<f32>().ok());
    let Some(size) = px("font-size").filter(|v| *v > 0.) else { return };
    let spacing = px("letter-spacing").unwrap_or(0.);
    let get = |key: &str| styles.get(key).map(String::as_str).unwrap_or_default();
    let text = sheet_layout::text::transform(text, match get("text-transform") {
        "uppercase" => TextTransform::Upper,
        "lowercase" => TextTransform::Lower,
        "capitalize" => TextTransform::Capitalize,
        _ => TextTransform::None,
    });
    let weight = get("font-weight").parse().unwrap_or(400.);
    let italic = get("font-style") == "italic";
    let width = width as f32;
    let words = px("word-spacing").unwrap_or(0.);
    let natural = sheet_render::fonts::line_width(&text, get("font-family"), weight, size, italic, spacing)
        + words * text.matches([' ', '\u{a0}']).count() as f32;
    if natural <= 0. || (natural - width).abs() <= 0.5 { return; }
    let count = text.chars().count() as f32;
    let limit = if text.chars().any(joins) { 0. } else { size * LIMIT_EM };
    let tighten = ((natural - width) / count).clamp(-limit, limit);
    let scale = (width / (natural - tighten * count)).min(1.);
    // A line this far off was rotated or scaled by a transform, not substituted.
    if scale < SMALLEST { return; }
    styles.insert("letter-spacing".into(), format!("{:.3}px", (spacing - tighten) * scale));
    if scale < 0.999 {
        styles.insert("font-size".into(), format!("{:.3}px", size * scale));
        if words != 0. { styles.insert("word-spacing".into(), format!("{:.3}px", words * scale)); }
    }
}

/// How far down to move a line so a substituted font stands where the page's font stood.
fn drop_to_baseline(styles: &sheet_model::Props, text: &str, height: f64, measured: Option<f64>) -> f64 {
    let px = |key: &str| styles.get(key).and_then(|v| v.strip_suffix("px")?.parse::<f32>().ok());
    let (Some(measured), Some(size)) = (measured, px("font-size")) else { return 0. };
    let weight = styles.get("font-weight").and_then(|w| w.parse().ok()).unwrap_or(400.);
    let family = styles.get("font-family").map_or("", String::as_str);
    let drawn = sheet_render::fonts::baseline(text, family, weight, size, px("line-height").unwrap_or(height as f32));
    let by = drawn.map_or(0., |drawn| measured - f64::from(drawn));
    if by.is_finite() && by.abs() >= 0.5 && by.abs() < height / 2. { by } else { 0. }
}

/// Where a capture is saved. It is checked before Chrome starts, so a bad destination fails at
/// once, and again on the document the capture is written to.
#[derive(Clone, Copy)]
struct Target<'a> {
    design: &'a str,
    page: Option<&'a str>,
    replace: Option<&'a str>,
    /// The only revision the capture may be written over. `None` adds it to the latest one.
    base: Option<i64>,
}

impl<'a> Target<'a> {
    fn open(db: &Db, args: &'a Value) -> Result<Self, ToolError> {
        let design = str_arg(args, "designId")?;
        let (doc, revision) = load(db, design)?;
        let replace = opt_str(args, "replaceId");
        // A replacement deletes layers, so it never lands on edits made while Chrome ran.
        let base = args["expectedRevision"].as_i64().or(replace.map(|_| revision));
        let target = Self { design, page: opt_str(args, "pageId"), replace, base };
        target.check(&doc, revision)?;
        Ok(target)
    }

    /// The frame to replace, if any.
    fn check<'d>(&self, doc: &'d Document, revision: i64) -> Result<Option<&'d ElementNode>, ToolError> {
        if self.base.is_some_and(|base| base != revision) {
            return Err(stale(revision));
        }
        if self.page.is_some_and(|id| !doc.is_page_node(id)) {
            return Err("Choose an existing page with listPages.".into());
        }
        let Some(id) = self.replace else { return Ok(None) };
        if !doc.nodes.contains_key(id) {
            return Err(format!("`{id}` is not in this design. Read the tree again for current ids. Nothing was changed.").into());
        }
        // Elements that draw no children (HTML void tags and replaced media/form controls) would hide the capture.
        let frame = doc.element(id).filter(|e| {
            crate::play::is_frame(doc, id)
                && e.namespace == Namespace::Html
                && !sheet_model::html::VOID.contains(&e.tag.as_str())
                && !matches!(e.tag.as_str(), "textarea" | "select" | "canvas" | "video" | "audio" | "iframe")
        });
        let Some(frame) = frame else {
            return Err(format!("`{id}` is not a top-level frame. Pass a frame on a page, not a page, an image or a layer inside a frame. Nothing was changed.").into());
        };
        let layers: Vec<_> = std::iter::once(id.to_owned()).chain(doc.descendants(&doc.index(), id)).collect();
        let inside: HashSet<&str> = layers.iter().map(String::as_str).collect();
        // A template is a parentless tree of its own, so only the frame itself can root one.
        if doc.template_owner(id).is_some()
            || doc.instances.values().any(|i| inside.contains(i.root_id.as_str()) || i.bindings.keys().any(|id| inside.contains(id.as_str())))
        {
            return Err(format!("`{id}` is a component or contains one, and a capture would remove it. Pass a frame without components. Nothing was changed.").into());
        }
        if let Some(id) = layers.into_iter().find(|id| doc.layer_state(id).locked) {
            return Err(ApplyError::Locked { id }.into());
        }
        Ok(Some(frame))
    }
}

fn stale(revision: i64) -> ToolError {
    format!("The design changed (now at revision {revision}) so the capture was not saved. Read it again and retry.").into()
}

/// Open review threads that point at a removed layer.
fn detached_comments(db: &Db, design: &str, removed: &[NodeId]) -> Result<usize, sheet_db::DbError> {
    let removed: HashSet<_> = removed.iter().collect();
    Ok(db.comments(design)?.iter()
        .filter(|c| c.resolved_at.is_none() && c.anchor.node_ids().iter().any(|id| removed.contains(id)))
        .count())
}

impl Snapshot {
    fn validate(&self) -> Result<(), ToolError> {
        if self.name.len() > 1024
            || self.width == 0
            || self.height == 0
            || self.width.saturating_mul(self.height) > 64_000_000
            || !(1..=6000).contains(&self.layers.len())
        {
            return Err("Empty or oversized capture. Try a smaller page.".into());
        }
        let mut depths = Vec::new();
        for l in &self.layers {
            let depth = match l.parent {
                None => 1,
                Some(p)
                    if p < depths.len()
                        && self.layers[p].text.is_none()
                        && !self.layers[p].raster =>
                {
                    depths[p] + 1
                }
                _ => return Err("Invalid capture parent.".into()),
            };
            if depth > 104
                || l.name.len() > 1024
                || l.text.as_ref().is_some_and(|s| s.len() > 65536 || l.raster)
                || l.baseline.is_some_and(|v| !v.is_finite())
                || l.width <= 0.
                || l.height <= 0.
                || [l.x, l.y, l.width, l.height]
                    .iter()
                    .any(|v| !v.is_finite() || v.abs() > 1e6)
            {
                return Err("Invalid browser layer size or depth.".into());
            }
            depths.push(depth);
        }
        Ok(())
    }

    // Decode once. Clip media to the screenshot before allocating crops, including at Retina scale.
    fn images(&self) -> Result<BTreeMap<usize, Vec<u8>>, ToolError> {
        use image::{ImageFormat, ImageReader};
        use std::io::Cursor;
        let mut images = BTreeMap::new();
        if !self.layers.iter().any(|l| l.raster) {
            return Ok(images);
        }
        let bytes = self
            .png
            .as_deref()
            .and_then(sheet_db::b64::decode)
            .ok_or("Missing capture pixels.")?;
        let reader = || ImageReader::with_format(Cursor::new(&bytes), ImageFormat::Png);
        let (w, h) = reader().into_dimensions()?;
        if w.saturating_mul(h) > 32_000_000 {
            return Err("Screenshot exceeds 32 megapixels.".into());
        }
        let image = reader().decode()?;
        let mut remaining = 48_000_000u32;
        for (i, l) in self.layers.iter().enumerate().filter(|(_, l)| l.raster) {
            let x = |v: f64| {
                (v * w as f64 / self.width as f64)
                    .round()
                    .clamp(0., w as f64) as u32
            };
            let y = |v: f64| {
                (v * h as f64 / self.height as f64)
                    .round()
                    .clamp(0., h as f64) as u32
            };
            let (left, top) = (x(l.x), y(l.y));
            let (cw, ch) = (x(l.x + l.width) - left, y(l.y + l.height) - top);
            if cw == 0 || ch == 0 {
                continue;
            }
            remaining = remaining
                .checked_sub(cw * ch)
                .ok_or("Too many overlapping images. Try a smaller capture.")?;
            let mut png = Cursor::new(Vec::new());
            image
                .crop_imm(left, top, cw, ch)
                .write_to(&mut png, ImageFormat::Png)?;
            images.insert(i, png.into_inner());
        }
        Ok(images)
    }

    /// Saves the capture as one undoable transaction, in a new design without a `target`. Takes
    /// `lock` just before it writes and hands it back, once the slow image work is done.
    fn import<L>(self, db: &Db, author: &str, target: Option<Target<'_>>, lock: impl FnOnce() -> L) -> Saved<L> {
        self.validate()?;
        let images = self.images()?;
        // Before a new design is made, so a refused capture leaves none behind.
        if self.layers.iter().enumerate().all(|(i, l)| l.raster && !images.contains_key(&i)) {
            return Err("No visible layers survived capture. Nothing was changed.".into());
        }
        let assets: BTreeMap<_, _> = images
            .iter()
            .map(|(&i, b)| {
                (
                    i,
                    ImportAsset::new(self.layers[i].name.clone(), "image/png", b),
                )
            })
            .collect();
        let created;
        let target = match target {
            Some(target) => target,
            None => {
                created = db.create_in_project(&self.name, db.current_project()?.as_ref().map(|p| p.root.as_path()))?.id;
                Target { design: &created, page: None, replace: None, base: None }
            }
        };
        let (doc, revision) = load(db, target.design)?;
        let (width, height) = (f64::from(self.width), f64::from(self.height));
        let mut ops = Vec::new();
        let mut removed = None;
        let mut reply = json!({"designId":target.design,"name":self.name,"width":self.width,"height":self.height});
        let frame_id = if let Some(frame) = target.check(&doc, revision)? {
            let index = doc.index();
            ops.extend(index.children(&frame.id).iter().map(|id| Operation::NodeDelete { id: id.clone() }));
            let mut attributes = BTreeMap::new();
            match frame.attributes.get(NAME_ATTRIBUTE).filter(|name| !name.trim().is_empty()) {
                Some(name) => reply["name"] = json!(name),
                None => { attributes.insert(NAME_ATTRIBUTE.to_owned(), Some(self.name.clone())); }
            }
            let styles = [("width", width), ("height", height)].map(|(k, v)| (k.to_owned(), Some(px(v)))).into();
            ops.push(Operation::NodePatch { id: frame.id.clone(), patch: NodePatch::Element { tag: None, attributes, styles } });
            // Null when the frame is not placed in pixels.
            for key in ["left", "top"] {
                reply[key] = json!(frame.styles.get(key).and_then(|v| v.strip_suffix("px")?.parse::<f64>().ok()));
            }
            reply["replaced"] = json!(true);
            removed = Some(doc.descendants(&index, &frame.id));
            frame.id.clone()
        } else {
            let (left, top) = crate::presence::FramePlacement {
                left: None, top: None, width, height, outset: 0.,
            }.resolve(db, &doc, &target.page.map(str::to_owned))?;
            let node = frame_node(FrameSpec {
                parent: target.page.map(String::from),
                order: doc.next_order(target.page),
                name: &self.name,
                width,
                height,
                left,
                top,
            });
            (reply["left"], reply["top"]) = (json!(left), json!(top));
            let id = node.id().to_owned();
            ops.push(Operation::NodeInsert { node });
            id
        };
        let mut origins: Vec<(String, f64, f64)> = Vec::new();
        let (mut layers, mut texts) = (0, 0);
        for (i, l) in self.layers.into_iter().enumerate() {
            let (parent, px, py) = l
                .parent
                .map(|p| origins[p].clone())
                .unwrap_or_else(|| (frame_id.clone(), 0., 0.));
            let id = new_id("element");
            let mut styles: sheet_model::Props = l
                .styles
                .into_iter()
                .filter(|(k, v)| safe_style(k, v))
                .map(|(k, v)| (k.into(), v))
                .collect();
            let border = |side: &str| {
                styles
                    .get(side)
                    .and_then(|v| v.strip_suffix("px")?.parse::<f64>().ok())
                    .unwrap_or(0.)
            };
            origins.push((
                id.clone(),
                l.x + border("border-left-width"),
                l.y + border("border-top-width"),
            ));
            let mut attributes = sheet_model::Props::new();
            attributes.insert(NAME_ATTRIBUTE.into(), l.name);
            let (x, y, w, h) = if l.raster {
                let Some(asset) = assets.get(&i) else {
                    continue;
                };
                attributes.insert("src".into(), format!("/api/asset/{}", asset.id()));
                let (x, y) = (l.x.max(0.), l.y.max(0.));
                (
                    x,
                    y,
                    (l.x + l.width).min(self.width.into()) - x,
                    (l.y + l.height).min(self.height.into()) - y,
                )
            } else {
                (l.x, l.y, l.width, l.height)
            };
            for (key, v) in [
                ("left", x - px),
                ("top", y - py),
                ("width", w),
                ("height", h),
            ] {
                styles.insert(key.into(), format!("{v}px"));
            }
            // Keep the measured anchor and let an edited line grow instead of ellipsizing.
            if let Some(text) = l.text.as_deref().filter(|_| !styles.contains_key("text-align")) {
                pick_font(&mut styles);
                fit_text(&mut styles, text, w);
                let by = drop_to_baseline(&styles, text, h, l.baseline);
                if by != 0. { styles.insert("top".into(), format!("{}px", y - py + by)); }
                styles.insert("min-width".into(), format!("{w}px"));
                styles.insert("width".into(), "max-content".into());
            }
            styles.insert("position".into(), "absolute".into());
            styles.insert("box-sizing".into(), "border-box".into());
            styles.insert("display".into(), "block".into());
            let node = Node::Element(ElementNode {
                id: id.clone(),
                parent_id: Some(parent),
                order: (i + 1) as f64 * 1024.,
                namespace: Namespace::Html,
                tag: if l.raster { "img" } else { "div" }.into(),
                attributes,
                styles,
            });
            layers += 1;
            ops.push(Operation::NodeInsert { node });
            if let Some(text) = l.text {
                texts += 1;
                ops.push(Operation::NodeInsert {
                    node: Node::Text(TextNode {
                        id: new_id("text"),
                        parent_id: Some(id),
                        order: 1024.,
                        text,
                    }),
                });
            }
        }
        let assets: Vec<_> = assets.into_values().collect();
        let tx = Transaction::new("Capture website", ops);
        let held = lock();
        let (mut applied, detached) = db.apply_import_then(target.design, revision, &tx, author, &assets, |db| {
            removed.map(|removed| detached_comments(db, target.design, &removed)).transpose()
        })?;
        if let Some(count) = detached {
            reply["detachedComments"] = json!(count);
        }
        match &mut applied {
            Applied::Applied { revision, changed, document, .. } => {
                changed.sort_by_key(|id| (*id != frame_id, !document.nodes.contains_key(id)));
                reply["revision"] = json!(revision);
            }
            Applied::Stale { revision } | Applied::Duplicate { revision } => return Err(stale(*revision)),
        }
        reply["frameId"] = json!(frame_id);
        reply["layers"] = json!(layers);
        reply["images"] = json!(images.len());
        reply["textRuns"] = json!(texts);
        Ok((reply, applied, held))
    }
}

/// A person clicked the extension, so the capture is theirs, not an agent's.
/// `into_open` adds the capture to the design open in the editor, if there is one.
pub(super) fn extension(db: &Db, body: &[u8], into_open: bool) -> Out {
    let snapshot = serde_json::from_slice::<Snapshot>(body)?;
    let Some((focus, _)) = into_open.then(|| db.editor_focus()).transpose()?.flatten() else {
        return snapshot.import(db, "editor", None, || ()).map(|(reply, ..)| reply);
    };
    let target = Target {
        design: &focus.design_id,
        page: focus.page_id.as_deref(),
        replace: None,
        base: None,
    };
    let (mut saved, ..) = snapshot.import(db, "editor", Some(target), || ())?;
    saved["addedTo"] = json!(db.design_name(&focus.design_id)?);
    Ok(saved)
}

pub(super) fn capture<L>(db: &Db, author: &str, args: &Value, lock: impl FnOnce() -> L) -> Saved<L> {
    capture_with(db, author, args, lock, chrome::capture)
}

/// Chrome takes seconds to `measure` a page, and other people can edit the design meanwhile.
pub(super) fn capture_with<L>(
    db: &Db,
    author: &str,
    args: &Value,
    lock: impl FnOnce() -> L,
    measure: impl FnOnce(&Value) -> Result<Snapshot, ToolError>,
) -> Saved<L> {
    let target = Target::open(db, args)?;
    measure(args)?.import(db, author, Some(target), lock)
}
