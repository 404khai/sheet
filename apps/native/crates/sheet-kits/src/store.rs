//! Kits someone added, each one file beside the database: what it looks like, and its source for
//! JSX. The app and the MCP server read the same folder.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{DEFAULT, FETCH, Kit, Saved, unpack};

/// A kit's own source, as the reader takes it.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Sources {
    pub id: String,
    pub items: Vec<Value>,
    #[serde(default)]
    pub vars: Value,
    #[serde(default)]
    pub css: Value,
}

impl Sources {
    /// The kit's own example of `name` as JSX.
    pub fn example(&self, name: &str) -> Option<&str> {
        let demo = format!("{name}-demo");
        let item = self.items.iter().find(|i| i["name"] == demo.as_str())
            .or_else(|| self.items.iter().find(|i| i["type"] == "registry:example" && i["name"].as_str().is_some_and(|n| n.starts_with(name))))?;
        item["files"][0]["content"].as_str().filter(|c| c.len() < 12_000)
    }
}

pub fn shadcn_sources() -> Option<&'static Sources> {
    static SOURCES: OnceLock<Option<Sources>> = OnceLock::new();
    SOURCES.get_or_init(|| unpack(include_bytes!("../data/shadcn.src.json.z"))).as_ref()
}

pub fn pack<T: Serialize>(value: &T) -> Result<Vec<u8>, String> {
    Ok(miniz_oxide::deflate::compress_to_vec_zlib(&serde_json::to_vec(value).map_err(|e| e.to_string())?, 6))
}

fn damaged(id: &str) -> String {
    format!("The saved copy of {id} is damaged. Remove the kit and add it again.")
}

#[derive(Clone, Debug)]
pub struct Store {
    dir: PathBuf,
}

/// A saved kit: how long its first part is, what it looks like, and its source. One file, so
/// the two always belong together.
const KIT: &str = "kit";
const HEAD: usize = size_of::<u64>();

/// The two parts of a saved kit, each packed.
fn parts(bytes: &[u8]) -> Option<(&[u8], &[u8])> {
    let (head, rest) = bytes.split_first_chunk::<HEAD>()?;
    rest.split_at_checked(usize::try_from(u64::from_le_bytes(*head)).ok()?)
}

/// The kit saved in `file`.
pub fn read(file: &Path) -> Result<Kit, String> {
    let bytes = std::fs::read(file).map_err(|e| format!("{} could not be read ({e}).", file.display()))?;
    parts(&bytes).and_then(|(kit, _)| unpack(kit)).ok_or_else(|| format!("{} is not a saved UI kit.", file.display()))
}

impl Store {
    /// The kits of the library whose database is at `database`.
    pub fn beside(database: &Path) -> Store {
        Store { dir: database.with_file_name("ui-kits") }
    }

    fn file(&self, id: &str) -> Result<PathBuf, String> {
        if id.is_empty() || !id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-') {
            return Err(format!("`{id}` is not a kit id."));
        }
        Ok(self.dir.join(format!("{id}.{KIT}")))
    }

    /// Changes when a kit is added, updated or removed.
    pub fn stamp(&self) -> Option<std::time::SystemTime> {
        std::fs::metadata(&self.dir).ok()?.modified().ok()
    }

    /// Added kits, by id. shadcn is always there and not listed.
    pub fn saved(&self) -> Vec<Saved> {
        let mut saved: Vec<Saved> = std::fs::read_dir(&self.dir).into_iter().flatten().flatten().filter_map(|e| {
            let id = e.file_name().to_str()?.strip_suffix(&format!(".{KIT}"))?.to_owned();
            let at = e.metadata().ok()?.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?;
            Some(Saved { id, at: at.as_millis() as u64 })
        }).collect();
        saved.sort_by(|a, b| a.id.cmp(&b.id));
        saved
    }

    pub fn ids(&self) -> Vec<String> {
        self.saved().into_iter().map(|s| s.id).collect()
    }

    fn load(&self, id: &str) -> Result<Vec<u8>, String> {
        std::fs::read(self.file(id)?).map_err(|_| format!("There is no UI kit called {id}. Added kits: {}.", std::iter::once(DEFAULT.to_owned()).chain(self.ids()).collect::<Vec<_>>().join(", ")))
    }

    pub fn get(&self, id: &str) -> Result<Kit, String> {
        if id == DEFAULT {
            return Ok(crate::shadcn().clone());
        }
        unpack(&self.packed(id)?).ok_or_else(|| damaged(id))
    }

    /// An added kit as [`Kit::unpack`] reads it, for a page elsewhere.
    pub fn packed(&self, id: &str) -> Result<Vec<u8>, String> {
        parts(&self.load(id)?).map(|(kit, _)| kit.to_vec()).ok_or_else(|| damaged(id))
    }

    pub fn sources(&self, id: &str) -> Result<Sources, String> {
        if id == DEFAULT {
            return shadcn_sources().cloned().ok_or_else(|| "shadcn/ui is missing from this build of Sheet.".into());
        }
        parts(&self.load(id)?).and_then(|(_, source)| unpack(source)).ok_or_else(|| damaged(id))
    }

    pub fn save(&self, kit: &Kit, sources: &Sources) -> Result<(), String> {
        static SAVES: AtomicUsize = AtomicUsize::new(0);
        let failed = |e: std::io::Error| format!("{} could not be saved ({e}). Check that the disk has room.", kit.name);
        let (looks, source) = (pack(kit)?, pack(sources)?);
        let mut bytes = (looks.len() as u64).to_le_bytes().to_vec();
        bytes.extend(looks);
        bytes.extend(source);
        std::fs::create_dir_all(&self.dir).map_err(failed)?;
        let path = self.file(&kit.id)?;
        // Nobody else writes this name, so two saves of one kit both finish and the last one stays.
        let part = path.with_extension(format!("part-{}-{}", std::process::id(), SAVES.fetch_add(1, Ordering::Relaxed)));
        std::fs::write(&part, bytes).and_then(|()| std::fs::rename(&part, &path)).map_err(|e| {
            let _ = std::fs::remove_file(&part);
            failed(e)
        })
    }

    /// Forgets a kit. Designs keep what they already placed.
    pub fn remove(&self, id: &str) -> Result<(), String> {
        if id == DEFAULT {
            return Err("shadcn/ui is built in and cannot be removed.".into());
        }
        std::fs::remove_file(self.file(id)?).map_err(|e| format!("{id} could not be removed ({e})."))
    }

    /// Draws a kit an older Sheet saved again, from the source kept with it. A kit that changed
    /// or went away meanwhile is left alone.
    pub fn redraw(&self, id: &str) -> Result<(), String> {
        let was = self.load(id)?;
        let old = self.get(id)?;
        if old.drawing >= crate::DRAWING {
            return Ok(());
        }
        let sources = self.sources(id)?;
        let blank = Kit { tokens: Default::default(), items: Vec::new(), atoms: Default::default(), skipped: Vec::new(), ..old };
        let kit = crate::engine::compile(&sources, blank, &mut |_, _| true)?;
        if self.load(id)? == was { self.save(&kit, &sources) } else { Ok(()) }
    }

    /// Reads a kit from the web, draws it and saves it. `progress` hears a fraction of the
    /// whole and stops it with false.
    pub fn add(&self, input: &str, local: bool, progress: &(dyn Fn(f32) -> bool + Sync)) -> Result<Kit, String> {
        let part = |done: usize, total: usize| done as f32 / total.max(1) as f32;
        let (sources, kit) = crate::registry::fetch(input, local, &|d, t| progress(part(d, t) * FETCH))?;
        let kit = crate::engine::compile(&sources, kit, &mut |d, t| progress(FETCH + part(d, t) * (1.0 - FETCH)))?;
        self.save(&kit, &sources)?;
        Ok(kit)
    }
}
