//! Penpot `.penpot` files into Sheet's document model.
//!
//! Penpot's open format (`.penpot`, file format v3) is a ZIP archive of JSON metadata and
//! per-shape entries. This reader supports the verbose layout (`manifest.json` with
//! `version: 1`), which is what Penpot's official `@penpot/library` builder writes.
//! Penpot's compact layouts (manifest versions 2 and 3, with JSONL chunks) are rejected
//! with a message until they are supported.
//!
//! The imported subset is honest and bounded: boards (frames), groups, rectangles,
//! circles and text become editable Sheet layers positioned absolutely. Solid fills and
//! strokes, uniform corner radii, opacity and hidden layers are kept. Everything else
//! (paths, images, boolean operations, raw SVG, gradients, shadows, blur, prototype
//! links, grids, tokens and rotated or skewed shapes) is dropped with a warning on the
//! import plan.

#![forbid(unsafe_code)]

mod mapping;

use std::collections::BTreeMap;
use std::io::{Cursor, Read};

use serde::Deserialize;
use serde_json::Value;

pub use mapping::{ImportPlan, Placement};

/// Penpot's reserved id for the synthetic root frame of a page.
pub const ROOT_ID: &str = "00000000-0000-0000-0000-000000000000";
const MAX_FILE: u64 = 128 * 1024 * 1024;
const MAX_ENTRY: u64 = 32 * 1024 * 1024;
const MAX_ENTRIES: usize = 20_000;

pub struct PenpotImport {
    pub(crate) file_name: Option<String>,
    pub(crate) pages: Vec<PenpotPage>,
    pub(crate) warnings: Vec<String>,
}

impl PenpotImport {
    pub fn file_name(&self) -> Option<&str> {
        self.file_name.as_deref()
    }

    pub fn page_names(&self) -> Vec<&str> {
        self.pages.iter().map(|page| page.name.as_str()).collect()
    }

    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }

    pub fn plan(
        &self,
        doc: &sheet_model::Document,
        placement: Placement<'_>,
    ) -> Result<ImportPlan, String> {
        mapping::plan(self, doc, placement)
    }
}

pub(crate) struct PenpotPage {
    pub(crate) name: String,
    pub(crate) background: Option<String>,
    pub(crate) roots: Vec<String>,
    pub(crate) shapes: BTreeMap<String, Shape>,
}

#[derive(Clone, Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Shape {
    #[serde(rename = "type")]
    pub(crate) kind: String,
    pub(crate) name: Option<String>,
    pub(crate) x: Option<f64>,
    pub(crate) y: Option<f64>,
    pub(crate) width: Option<f64>,
    pub(crate) height: Option<f64>,
    pub(crate) selrect: Option<Rect>,
    pub(crate) transform: Option<Matrix>,
    pub(crate) rotation: Option<f64>,
    pub(crate) show_content: Option<bool>,
    pub(crate) parent_id: Option<String>,
    #[serde(default)]
    pub(crate) shapes: Vec<String>,
    #[serde(default)]
    pub(crate) fills: Vec<Fill>,
    #[serde(default)]
    pub(crate) strokes: Vec<Stroke>,
    pub(crate) opacity: Option<f64>,
    pub(crate) hidden: Option<bool>,
    pub(crate) r1: Option<f64>,
    pub(crate) r2: Option<f64>,
    pub(crate) r3: Option<f64>,
    pub(crate) r4: Option<f64>,
    pub(crate) content: Option<Value>,
    pub(crate) shadow: Option<Value>,
    pub(crate) blur: Option<Value>,
    pub(crate) interactions: Option<Value>,
    pub(crate) grids: Option<Value>,
    pub(crate) applied_tokens: Option<Value>,
}

impl Shape {
    pub(crate) fn label(&self) -> &str {
        self.name
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .unwrap_or(&self.kind)
    }

    pub(crate) fn position(&self) -> (f64, f64) {
        let x = self.x.or(self.selrect.as_ref().map(|r| r.x)).unwrap_or(0.0);
        let y = self.y.or(self.selrect.as_ref().map(|r| r.y)).unwrap_or(0.0);
        (x, y)
    }

    pub(crate) fn size(&self) -> (f64, f64) {
        let width = self
            .width
            .or(self.selrect.as_ref().map(|r| r.width))
            .unwrap_or(0.0);
        let height = self
            .height
            .or(self.selrect.as_ref().map(|r| r.height))
            .unwrap_or(0.0);
        (width, height)
    }

    pub(crate) fn rotated(&self) -> bool {
        if self.rotation.unwrap_or(0.0).abs() > 1e-6 {
            return true;
        }
        match &self.transform {
            Some(t) => {
                (t.a - 1.0).abs() > 1e-6
                    || t.b.abs() > 1e-6
                    || t.c.abs() > 1e-6
                    || (t.d - 1.0).abs() > 1e-6
            }
            None => false,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Rect {
    pub(crate) x: f64,
    pub(crate) y: f64,
    pub(crate) width: f64,
    pub(crate) height: f64,
}

#[derive(Clone, Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Matrix {
    pub(crate) a: f64,
    pub(crate) b: f64,
    pub(crate) c: f64,
    pub(crate) d: f64,
}

#[derive(Clone, Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Fill {
    pub(crate) fill_color: Option<String>,
    pub(crate) fill_opacity: Option<f64>,
    pub(crate) fill_color_gradient: Option<Value>,
    pub(crate) fill_image: Option<Value>,
    pub(crate) fill_opacity_gradient: Option<Value>,
}

#[derive(Clone, Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Stroke {
    pub(crate) stroke_color: Option<String>,
    pub(crate) stroke_opacity: Option<f64>,
    pub(crate) stroke_width: Option<f64>,
    pub(crate) stroke_style: Option<String>,
    pub(crate) stroke_alignment: Option<String>,
    pub(crate) stroke_color_gradient: Option<Value>,
    pub(crate) stroke_image: Option<Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Manifest {
    #[serde(rename = "type")]
    kind: String,
    version: Option<u32>,
    #[serde(default)]
    files: Vec<ManifestFile>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ManifestFile {
    id: String,
    name: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct FileMeta {
    name: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PageMeta {
    name: Option<String>,
    index: Option<i64>,
    background: Option<String>,
}

pub fn from_path(path: &std::path::Path) -> Result<PenpotImport, String> {
    let file = std::fs::File::open(path)
        .map_err(|err| format!("Couldn't open {} ({err}).", path.display()))?;
    let bytes = read_bounded(file, MAX_FILE, "The .penpot file")?;
    from_named(&path.to_string_lossy(), &bytes)
}

/// Reads a `.penpot` file that was opened as `name`.
pub fn from_named(name: &str, bytes: &[u8]) -> Result<PenpotImport, String> {
    let mut import = from_bytes(bytes)?;
    import.file_name = std::path::Path::new(name)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .map(str::trim)
        .filter(|stem| !stem.is_empty())
        .map(str::to_owned)
        .or(import.file_name);
    Ok(import)
}

pub fn from_bytes(bytes: &[u8]) -> Result<PenpotImport, String> {
    if bytes.len() as u64 > MAX_FILE {
        return Err("The .penpot file exceeds 128 MB. Save a smaller file and try again.".into());
    }
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_| {
        "This isn't a Penpot .penpot archive. Export the file from Penpot and import it again."
            .to_string()
    })?;
    if archive.len() > MAX_ENTRIES {
        return Err(format!(
            "The .penpot archive has more than {MAX_ENTRIES} entries. Export a smaller file."
        ));
    }

    let mut entries = BTreeMap::<String, Vec<u8>>::new();
    let mut remaining = MAX_FILE;
    for index in 0..archive.len() {
        let mut entry = archive
            .by_index(index)
            .map_err(|err| format!("Couldn't read the .penpot archive ({err})."))?;
        if !entry.is_file() || !entry.name().ends_with(".json") {
            continue;
        }
        let name = entry.name().to_owned();
        if entry.size() > MAX_ENTRY {
            return Err(format!(
                "{name} is larger than 32 MB. Export a smaller file."
            ));
        }
        let content = read_bounded(&mut entry, remaining.min(MAX_ENTRY), &name)?;
        remaining -= content.len() as u64;
        entries.insert(name, content);
    }

    let manifest_bytes = entries.remove("manifest.json").ok_or(
        "This archive has no manifest.json. Export the file from Penpot with its full metadata.",
    )?;
    let manifest: Manifest = serde_json::from_slice(&manifest_bytes)
        .map_err(|err| format!("The Penpot manifest is not valid JSON ({err})."))?;
    if manifest.kind != "penpot/export-files" {
        return Err(format!(
            "This archive isn't a Penpot export (manifest type \"{}\").",
            manifest.kind
        ));
    }
    match manifest.version.unwrap_or(1) {
        1 => {}
        version => {
            return Err(format!(
                "This .penpot archive uses Penpot's compact layout (manifest version {version}), which Sheet doesn't read yet. Export it from Penpot as a verbose layout and try again."
            ));
        }
    }
    let Some(file) = manifest.files.first() else {
        return Err("The Penpot archive lists no files to import.".into());
    };
    let mut warnings = Vec::new();
    if manifest.files.len() > 1 {
        warnings.push(format!(
            "Only the first of {} Penpot files in this archive was imported ({}).",
            manifest.files.len(),
            file.name.as_deref().unwrap_or(&file.id)
        ));
    }

    let mut file_name = file.name.clone();
    if let Some(bytes) = entries.remove(&format!("files/{}.json", file.id))
        && let Ok(meta) = serde_json::from_slice::<FileMeta>(&bytes)
        && meta.name.is_some()
    {
        file_name = meta.name;
    }

    let page_prefix = format!("files/{}/pages/", file.id);
    let mut page_metas: Vec<(PageMeta, String)> = Vec::new();
    for name in entries.keys() {
        let Some(rest) = name.strip_prefix(&page_prefix) else {
            continue;
        };
        let Some(id) = rest.strip_suffix(".json") else {
            continue;
        };
        if id.contains('/') || id.is_empty() {
            continue;
        }
        let bytes = entries.get(name).expect("entry exists");
        let meta: PageMeta = serde_json::from_slice(bytes)
            .map_err(|err| format!("The Penpot page {id} is not valid JSON ({err})."))?;
        page_metas.push((meta, id.to_owned()));
    }
    page_metas.sort_by(|(a, a_id), (b, b_id)| {
        a.index
            .unwrap_or(i64::MAX)
            .cmp(&b.index.unwrap_or(i64::MAX))
            .then_with(|| a_id.cmp(b_id))
    });
    if page_metas.is_empty() {
        return Err("The Penpot file has no pages to import.".into());
    }

    let mut pages = Vec::new();
    for (meta, id) in page_metas {
        let shape_prefix = format!("{page_prefix}{id}/");
        let mut shapes = BTreeMap::new();
        for (name, bytes) in entries.range(shape_prefix.clone()..) {
            let Some(rest) = name.strip_prefix(&shape_prefix) else {
                break;
            };
            let Some(stem) = rest.strip_suffix(".json") else {
                continue;
            };
            if stem.is_empty() || stem.contains('/') {
                continue;
            }
            let value: Value = serde_json::from_slice(bytes)
                .map_err(|err| format!("The Penpot shape {stem} is not valid JSON ({err})."))?;
            let mut shape: Shape = serde_json::from_value(value.clone()).map_err(|err| {
                format!("The Penpot shape {stem} doesn't match the format ({err}).")
            })?;
            if shape.kind.is_empty() {
                shape.kind = value
                    .get("type")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
            }
            shapes.insert(stem.to_owned(), shape);
        }
        let roots = page_roots(&shapes);
        pages.push(PenpotPage {
            name: meta.name.unwrap_or_else(|| "Page 1".into()),
            background: meta.background,
            roots,
            shapes,
        });
    }

    Ok(PenpotImport {
        file_name,
        pages,
        warnings,
    })
}

/// The top-level shapes of a page: the children of Penpot's reserved root frame, or the
/// shapes whose parent is absent when an exporter omitted that frame.
fn page_roots(shapes: &BTreeMap<String, Shape>) -> Vec<String> {
    if let Some(root) = shapes.get(ROOT_ID) {
        let listed: Vec<String> = root
            .shapes
            .iter()
            .filter(|id| *id != ROOT_ID && shapes.contains_key(*id))
            .cloned()
            .collect();
        if !listed.is_empty() {
            return listed;
        }
    }
    let children_of = |parent: &str| -> Vec<String> {
        let mut ids: Vec<String> = shapes
            .iter()
            .filter(|(id, shape)| *id != ROOT_ID && shape.parent_id.as_deref() == Some(parent))
            .map(|(id, _)| id.clone())
            .collect();
        ids.sort();
        ids
    };
    let orphan = children_of(ROOT_ID);
    if !orphan.is_empty() {
        return orphan;
    }
    shapes
        .keys()
        .filter(|id| *id != ROOT_ID)
        .filter(|id| {
            shapes
                .get(*id)
                .and_then(|shape| shape.parent_id.as_deref())
                .is_none_or(|parent| !shapes.contains_key(parent))
        })
        .cloned()
        .collect()
}

fn read_bounded(mut reader: impl Read, limit: u64, what: &str) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    reader
        .by_ref()
        .take(limit.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|err| format!("Couldn't read {what} ({err})."))?;
    if bytes.len() as u64 > limit {
        return Err(format!(
            "{what} is larger than the {MAX_FILE} byte import limit."
        ));
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests;
