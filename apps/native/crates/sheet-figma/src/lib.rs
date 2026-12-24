//! Figma clipboard selections, local design files, and REST snapshots. All sources produce
//! the same editable Sheet operations. Decoding never mutates a design.

#![forbid(unsafe_code)]
#![cfg_attr(test, recursion_limit = "256")]

mod mapping;
mod rest;

use std::collections::{BTreeMap, HashSet};
use std::io::{Cursor, Read};
use std::path::Path;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use grafta_model::SceneGraph;
use grafta_schema::{Field, Guid, StackMode, Wire as _};

pub use mapping::{ImportPlan, Placement};
pub use rest::{FileLink, fetch, file_link, from_rest};

const MAX_FILE: u64 = 512 * 1024 * 1024;
const MAX_CLIPBOARD: usize = 32 * 1024 * 1024;
const MAX_IMAGE: u64 = 64 * 1024 * 1024;

pub struct FigmaImport {
    graph: SceneGraph,
    history: BTreeMap<Guid, Vec<String>>,
    rest_symbols: BTreeMap<Guid, sheet_model::ops::FigmaMaster>,
    /// Grid auto layouts, which the scene graph can only hold as fixed frames.
    grids: HashSet<Guid>,
    warnings: Vec<String>,
    /// The Figma file's name, when the source carries one.
    name: Option<String>,
}

pub fn is_clipboard(html: &str) -> bool {
    clipboard_payload(html).is_some()
}

fn clipboard_payload(html: &str) -> Option<&str> {
    [("<!--(figma)", "(/figma)-->"), ("&lt;!--(figma)", "(/figma)--&gt;")].into_iter()
        .find_map(|(open, close)| html.split_once(open)?.1.split_once(close).map(|(payload, _)| payload))
}

pub fn from_clipboard(html: &str) -> Result<FigmaImport, String> {
    let payload = clipboard_payload(html)
        .ok_or("Sheet couldn't read the Figma clipboard. Copy the layers again or import a saved .fig file.")?;
    if payload.len() > MAX_CLIPBOARD {
        return Err("The Figma selection is too large to paste. Import a saved .fig file.".into());
    }
    let data = STANDARD.decode(payload.bytes().filter(|byte| !byte.is_ascii_whitespace()).collect::<Vec<_>>())
        .map_err(|_| "The Figma clipboard data is incomplete. Copy the layers again or import a saved .fig file.")?;
    decode_canvas(&data, Vec::new())
}

pub fn from_path(path: &Path) -> Result<FigmaImport, String> {
    let file = std::fs::File::open(path)
        .map_err(|err| format!("Couldn't open {} ({err}).", path.display()))?;
    let bytes = read_bounded(file, MAX_FILE, "The .fig file")?;
    from_named(&path.to_string_lossy(), &bytes)
}

/// Reads a `.fig` file that was opened as `name`.
pub fn from_named(name: &str, bytes: &[u8]) -> Result<FigmaImport, String> {
    let mut import = from_fig(bytes)?;
    import.name = Path::new(name)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .map(str::trim)
        .filter(|stem| !stem.is_empty())
        .map(str::to_owned);
    Ok(import)
}

pub fn from_fig(bytes: &[u8]) -> Result<FigmaImport, String> {
    if bytes.len() as u64 > MAX_FILE {
        return Err("The .fig file exceeds 512 MB. Save a smaller file and try again.".into());
    }
    if bytes.starts_with(b"fig-kiwi") {
        return decode_canvas(bytes, Vec::new());
    }
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|err| {
        format!(
            "Couldn't open the .fig archive ({err}). Save a local copy from Figma and try again."
        )
    })?;
    let mut canvas = None;
    let mut images = Vec::new();
    let mut warnings = Vec::new();
    let mut remaining = MAX_FILE;
    for index in 0..archive.len() {
        let entry = archive
            .by_index(index)
            .map_err(|err| format!("Couldn't read the .fig archive ({err})."))?;
        let name = entry.name().to_owned();
        if matches!(name.as_str(), "canvas.fig" | "canvas") {
            let bytes = read_bounded(entry, remaining, "The .fig archive")?;
            remaining -= bytes.len() as u64;
            canvas = Some(bytes);
        } else if let Some(hash) = name
            .strip_prefix("images/")
            .filter(|name| !name.is_empty() && !name.contains('/'))
        {
            if entry.size() > MAX_IMAGE {
                warnings.push(format!("Image {hash} exceeds 64 MB."));
                continue;
            }
            let bytes = read_bounded(entry, remaining.min(MAX_IMAGE), "An embedded Figma image")?;
            remaining -= bytes.len() as u64;
            if !bytes.is_empty() {
                images.push((hash.to_ascii_lowercase(), bytes));
            }
        }
    }
    let canvas = canvas
        .ok_or("This archive has no canvas.fig. Export a design file from Figma and try again.")?;
    let mut import = decode_canvas(&canvas, images)?;
    import.warnings.extend(warnings);
    Ok(import)
}

fn decode_canvas(bytes: &[u8], images: Vec<(String, Vec<u8>)>) -> Result<FigmaImport, String> {
    if !bytes.starts_with(b"fig-kiwi") {
        return Err("This file isn't a Figma Design canvas.".into());
    }
    let version = bytes
        .get(8..12)
        .and_then(|bytes| bytes.try_into().ok())
        .map(u32::from_le_bytes);
    let unreadable = |reason: &dyn std::fmt::Display| {
        let version = version.map_or_else(|| "unknown".into(), |version| version.to_string());
        format!(
            "Couldn't read Figma Design format version {version} ({reason}). Save a fresh .fig file or import a Figma link."
        )
    };
    // Keep embedded image bytes out of the graph builder, which otherwise clones them.
    let file = figfile::parse_canvas(bytes, Vec::new()).map_err(|err| unreadable(&err))?;
    let mut graph = grafta_model::build_scene_graph(&file).map_err(|err| unreadable(&err))?;
    graph.images = images;
    let grids = file
        .node_changes
        .array(Field::NodeChanges)
        .iter()
        .filter(|node| node.is(Field::StackMode, StackMode::Grid))
        .filter_map(|node| node.guid(Field::Guid))
        .collect();
    // Published components can move between libraries. The scene graph exposes
    // componentKey but not the source keys retained in the Kiwi move history.
    let mut history = BTreeMap::new();
    for change in file.node_changes.array(Field::NodeChanges) {
        let Some(id) = change.guid(Field::Guid) else { continue };
        if let Some(moves) = change.get("libraryMoveHistory").and_then(|v| v.as_array()) {
            let keys: Vec<_> = moves.iter()
                .filter_map(|v| v.get("sourceComponentKey")?.as_str())
                .filter(|key| key.len() == 40 && key.bytes().all(|b| b.is_ascii_hexdigit()))
                .map(str::to_owned).collect();
            if !keys.is_empty() { history.insert(id, keys); }
        }
    }
    Ok(FigmaImport {
        history,
        rest_symbols: BTreeMap::new(),
        graph,
        grids,
        warnings: Vec::new(),
        name: None,
    })
}

fn read_bounded(reader: impl Read, limit: u64, what: &str) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    reader
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|err| format!("Couldn't read {what} ({err})."))?;
    if bytes.len() as u64 > limit {
        return Err(format!("{what} exceeds the import size limit."));
    }
    Ok(bytes)
}

pub fn image_media(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(b"\xff\xd8\xff") {
        Some("image/jpeg")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        Some("image/webp")
    } else {
        None
    }
}

impl FigmaImport {
    pub fn name(&self) -> Option<&str> {
        self.name.as_deref()
    }

    pub fn images(&self) -> impl Iterator<Item = (&str, &[u8])> {
        self.graph
            .images
            .iter()
            .map(|(name, bytes)| (name.as_str(), bytes.as_slice()))
    }

    pub fn plan(
        &self,
        document: &sheet_model::Document,
        placement: Placement<'_>,
        image_sources: &BTreeMap<String, String>,
    ) -> Result<ImportPlan, String> {
        let mut plan = mapping::plan(
            &self.graph,
            &self.grids,
            document,
            placement,
            image_sources,
            self.warnings.clone(),
        )?;
        plan.sources.name = self.name.clone();
        for guid in plan.sources.definitions.values().chain(plan.sources.references.values()) {
            if plan.sources.masters.contains_key(guid) { continue; }
            let Ok(id) = guid.parse::<Guid>() else { continue };
            if let Some(symbol) = self.rest_symbols.get(&id) {
                plan.sources.masters.insert(guid.clone(), symbol.clone());
            } else if let Some(master) = self.graph.node(id) {
                plan.sources.masters.insert(guid.clone(), sheet_model::ops::FigmaMaster {
                    guid: guid.clone(), name: master.name.clone(),
                    key: master.component_key.clone().filter(|k| !k.is_empty()),
                    history: self.history.get(&id).cloned().unwrap_or_default(),
                });
            }
        }
        Ok(plan)
    }
}

#[cfg(test)]
mod tests;
