//! Sketch `.sketch` files: an archive of JSON describing pages, artboards, shapes, and text.
//! Decoding never mutates a design; mapping produces ordinary Sheet operations.

#![forbid(unsafe_code)]

mod mapping;
mod model;

use std::io::{Cursor, Read};
use std::path::Path;

use sheet_model::{Document, NodeId, Operation};
use zip::ZipArchive;

use model::{MetaFile, RawPage, SketchDocument};

pub use mapping::Placement;

const MAX_FILE: u64 = 512 * 1024 * 1024;
const MAX_JSON: u64 = 64 * 1024 * 1024;
const MAX_META: u64 = 4 * 1024 * 1024;

pub struct ImportPlan {
    pub operations: Vec<Operation>,
    pub roots: Vec<NodeId>,
    pub layer_count: usize,
    pub warnings: Vec<String>,
}

pub struct SketchImport {
    name: Option<String>,
    pages: Vec<RawPage>,
    warnings: Vec<String>,
}

/// Reads a `.sketch` file from disk.
pub fn from_path(path: &Path) -> Result<SketchImport, String> {
    let file = std::fs::File::open(path)
        .map_err(|err| format!("Couldn't open {} ({err}).", path.display()))?;
    let bytes = read_bounded(file, MAX_FILE, "The .sketch file")?;
    from_named(&path.to_string_lossy(), &bytes)
}

/// Reads a `.sketch` file that was opened as `name`.
pub fn from_named(name: &str, bytes: &[u8]) -> Result<SketchImport, String> {
    let mut import = from_sketch(bytes)?;
    import.name = Path::new(name)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .map(str::trim)
        .filter(|stem| !stem.is_empty())
        .map(str::to_owned);
    Ok(import)
}

/// Decodes an uncompressed `.sketch` zip archive.
pub fn from_sketch(bytes: &[u8]) -> Result<SketchImport, String> {
    if bytes.len() as u64 > MAX_FILE {
        return Err("The .sketch file exceeds 512 MB. Save a smaller file and try again.".into());
    }
    let mut archive = ZipArchive::new(Cursor::new(bytes)).map_err(|err| {
        format!("Couldn't open the .sketch archive ({err}). Save a local copy from Sketch and try again.")
    })?;
    // The archive is compressed, so cap the total uncompressed bytes across every entry as
    // well as each entry individually (a small zip can otherwise expand without bound).
    let mut budget = MAX_FILE;
    let meta: MetaFile = read_json(&mut archive, "meta.json", &mut budget, MAX_META)
        .ok()
        .flatten()
        .unwrap_or_default();
    let document: SketchDocument = read_json(&mut archive, "document.json", &mut budget, MAX_JSON)?
        .ok_or("This .sketch archive has no document.json. Export a design file from Sketch and try again.")?;
    let mut warnings = Vec::new();
    let mut pages = Vec::new();
    for reference in &document.pages {
        let path = page_path(&reference.reference).ok_or_else(|| {
            "The .sketch document lists an invalid page reference. Export the file again from Sketch.".to_owned()
        })?;
        let mut page: RawPage = read_json(&mut archive, &path, &mut budget, MAX_JSON)?
            .ok_or_else(|| format!("The .sketch archive is missing {path}. Export the file again from Sketch."))?;
        if page.name.trim().is_empty() {
            if let Some(meta_page) = meta.pages_and_artboards.get(&page.id) {
                page.name = meta_page.name.clone();
            }
        }
        if page.name.trim().is_empty() {
            page.name = format!("Page {}", pages.len() + 1);
        }
        pages.push(page);
    }
    if pages.is_empty() {
        return Err("This Sketch document has no pages. Add an artboard in Sketch and export again.".into());
    }
    // Keep page order: document.json lists the pages in Sketch's page order.
    if meta.pages_and_artboards.is_empty() {
        warnings.push("The Sketch file has no meta.json page index; page names were read from the page files.".into());
    }
    Ok(SketchImport { name: None, pages, warnings })
}

impl SketchImport {
    pub fn name(&self) -> Option<&str> {
        self.name.as_deref()
    }

    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }

    pub fn plan(&self, document: &Document, placement: Placement<'_>) -> Result<ImportPlan, String> {
        mapping::plan(self, document, placement)
    }

    fn pages(&self) -> &[RawPage] {
        &self.pages
    }
}

fn page_path(reference: &str) -> Option<String> {
    let reference = reference.trim().trim_start_matches('/');
    if reference.is_empty() || reference.contains("..") {
        return None;
    }
    if reference.ends_with(".json") {
        Some(reference.to_owned())
    } else {
        Some(format!("{reference}.json"))
    }
}

fn read_json<T: serde::de::DeserializeOwned>(
    archive: &mut ZipArchive<Cursor<&[u8]>>,
    name: &str,
    budget: &mut u64,
    cap: u64,
) -> Result<Option<T>, String> {
    let entry = match archive.by_name(name) {
        Ok(entry) => entry,
        Err(zip::result::ZipError::FileNotFound) => return Ok(None),
        Err(err) => return Err(format!("Couldn't read {name} from the .sketch archive ({err}).")),
    };
    let limit = cap.min(*budget);
    if entry.size() > limit {
        return Err(format!(
            "{name} exceeds the .sketch import size limit. Save a smaller file and try again."
        ));
    }
    let bytes = read_bounded(entry, limit, name)?;
    *budget -= bytes.len() as u64;
    let value = serde_json::from_slice(&bytes)
        .map_err(|err| format!("Couldn't read {name} in the .sketch archive ({err})."))?;
    Ok(Some(value))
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

#[cfg(test)]
mod tests;
