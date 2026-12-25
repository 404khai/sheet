//! Kits someone added, as files beside the database: what they look like, and their source for
//! JSX. The app and the MCP server read the same folder.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{DEFAULT, Kit, unpack};

/// A kit's own source, as the reader takes it.
#[derive(Clone, Debug, Serialize, Deserialize)]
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
    Ok(miniz_oxide::deflate::compress_to_vec_zlib(&serde_json::to_vec(value).map_err(|e| e.to_string())?, 9))
}

#[derive(Clone, Debug)]
pub struct Store {
    dir: PathBuf,
}

const KIT: &str = "kit.z";
const SOURCE: &str = "source.z";

impl Store {
    /// The kits of the library whose database is at `database`.
    pub fn beside(database: &Path) -> Store {
        Store { dir: database.with_file_name("ui-kits") }
    }

    fn file(&self, id: &str, end: &str) -> Result<PathBuf, String> {
        if id.is_empty() || !id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-') {
            return Err(format!("`{id}` is not a kit id."));
        }
        Ok(self.dir.join(format!("{id}.{end}")))
    }

    /// Changes when a kit is added, updated or removed.
    pub fn stamp(&self) -> Option<std::time::SystemTime> {
        std::fs::metadata(&self.dir).ok()?.modified().ok()
    }

    /// The ids of added kits, in order. shadcn is always there and not listed.
    pub fn ids(&self) -> Vec<String> {
        let mut ids: Vec<String> = std::fs::read_dir(&self.dir).into_iter().flatten().flatten()
            .filter_map(|e| Some(e.file_name().to_str()?.strip_suffix(&format!(".{KIT}"))?.to_owned())).collect();
        ids.sort();
        ids
    }

    pub fn get(&self, id: &str) -> Result<Kit, String> {
        if id == DEFAULT {
            return Ok(crate::shadcn().clone());
        }
        let bytes = std::fs::read(self.file(id, KIT)?).map_err(|_| format!("There is no UI kit called {id}. Added kits: {}.", std::iter::once(DEFAULT.to_owned()).chain(self.ids()).collect::<Vec<_>>().join(", ")))?;
        unpack(&bytes).ok_or_else(|| format!("The saved copy of {id} is damaged. Remove it and add it again."))
    }

    pub fn sources(&self, id: &str) -> Result<Sources, String> {
        if id == DEFAULT {
            return shadcn_sources().cloned().ok_or_else(|| "shadcn/ui is missing from this build of Sheet.".into());
        }
        let bytes = std::fs::read(self.file(id, SOURCE)?).map_err(|_| format!("The source of {id} is missing. Remove the kit and add it again."))?;
        unpack(&bytes).ok_or_else(|| format!("The saved source of {id} is damaged. Remove the kit and add it again."))
    }

    pub fn save(&self, kit: &Kit, sources: &Sources) -> Result<(), String> {
        let failed = |e: std::io::Error| format!("{} could not be saved ({e}). Check that the disk has room.", kit.name);
        std::fs::create_dir_all(&self.dir).map_err(failed)?;
        // The kit file goes last: it is what makes the kit appear.
        for (end, bytes) in [(SOURCE, pack(sources)?), (KIT, pack(kit)?)] {
            let path = self.file(&kit.id, end)?;
            let part = path.with_extension(format!("part-{}", std::process::id()));
            std::fs::write(&part, bytes).and_then(|()| std::fs::rename(&part, &path)).map_err(failed)?;
        }
        Ok(())
    }

    /// Forgets a kit. Designs keep what they already placed.
    pub fn remove(&self, id: &str) -> Result<(), String> {
        std::fs::remove_file(self.file(id, KIT)?).map_err(|e| format!("{id} could not be removed ({e})."))?;
        // Without its kit file the source is unreachable, so a leftover does no harm.
        let _ = std::fs::remove_file(self.file(id, SOURCE)?);
        Ok(())
    }

    /// Reads a kit from the web, draws it and saves it. `progress` hears a fraction of the
    /// whole and stops it with false.
    pub fn add(&self, input: &str, local: bool, progress: &(dyn Fn(f32) -> bool + Sync)) -> Result<Kit, String> {
        let part = |done: usize, total: usize| done as f32 / total.max(1) as f32;
        let (sources, kit) = crate::registry::fetch(input, local, &|d, t| progress(part(d, t) * 0.5))?;
        let kit = crate::engine::compile(&sources, kit, &mut |d, t| progress(0.5 + part(d, t) * 0.5))?;
        self.save(&kit, &sources)?;
        Ok(kit)
    }
}
