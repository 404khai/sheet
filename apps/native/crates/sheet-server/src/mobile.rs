//! One-way mobile export. The editor keeps one document. Only an export
//! builds these measured screens and emits React Native components.

mod layer;
mod model;
mod scope;
mod states;
mod tsx;

use model::{Design, Screen, Scene};
pub use scope::{available, mobile_frame};
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::{Cursor, Write};
use std::sync::Arc;

use serde::Serialize;
use sheet_css::StyledTree;
use sheet_layout::Layout;
use sheet_model::{Document, NodeId, PageId, frames::DeviceFrame};
use sheet_render::Images;
use zip::{ZipWriter, write::SimpleFileOptions};

// Limit the cost of following a graph and laying out its finite visual states.
const MAX_SCREENS: usize = 24;
const MAX_STATES: usize = 24;
const MAX_LAYERS: usize = 4096;
const STATE_LIMIT: &str = "One mobile screen has more than 24 visual states. Split the flow into separate frames or use native switches.";
const LAYER_LIMIT: &str = "The mobile project exceeds 4,096 laid-out layers across its states. Export a smaller flow.";
const MAX_CODE: usize = 3 * 1024 * 1024;
const MAX_ART: usize = 6 * 1024 * 1024;
const MAX_ART_PIXELS: u64 = 2_500_000;

#[derive(Debug)]
pub struct Project {
    pub bytes: Vec<u8>,
    pub report: Report,
}

#[derive(Serialize, Debug)]
pub struct Report {
    pub screens: usize,
    pub states: usize,
    pub controls: usize,
    pub artwork: usize,
    pub warnings: BTreeSet<&'static str>,
}

pub struct Source {
    pub code: String,
    pub report: Report,
}

pub(crate) struct Prepared {
    design: Design,
    report: Report,
    art: BTreeMap<String, Vec<u8>>,
}

enum Toggles { Infer, Used, Static }

struct Builder<'a> {
    toggles: Toggles,
    source: &'a Arc<Document>,
    images: Images,
    measure: Images,
    page: PageId,
    eligible: &'a dyn Fn(&str) -> bool,
    frames: Vec<NodeId>,
    keys: HashMap<NodeId, String>,
    art: BTreeMap<String, Vec<u8>>,
    pictures: HashMap<(String, u32), String>,
    pixels: u64,
    bytes: usize,
    layers: usize,
    controls: HashSet<String>,
    warnings: BTreeSet<&'static str>,
}

/// A selected frame includes only mobile screens linked from it on the same
/// page. Exporting a page gives each of its mobile frames an entry in a picker.
pub(crate) fn prepare(
    doc: &Arc<Document>, root: Option<&str>, images: &Images, measured: Option<(&StyledTree, &Layout)>,
) -> Result<Prepared, String> {
    if let Some(id) = root && !doc.nodes.contains_key(id) {
        return Err("The selected frame is no longer available. Select a mobile frame and try again.".into());
    }
    let page = root.and_then(|id| sheet_render::page_of(doc, id));
    let frame = root.filter(|id| !doc.is_page_node(id));
    // Reading a project never grants access to arbitrary paths on its host.
    #[cfg(not(target_arch = "wasm32"))]
    let images = Images::embedded(images.asset_source());
    // The browser receives decoded pixels from its owner.
    #[cfg(target_arch = "wasm32")]
    let images = images.clone();
    // Read just the natural dimensions for layout. Decode artwork only when
    // drawing an exported layer, even on a large mixed desktop/mobile page.
    #[cfg(not(target_arch = "wasm32"))]
    let measure = images.measuring();
    #[cfg(target_arch = "wasm32")]
    let measure = images.clone();
    let fresh;
    let (styled, layout) = match measured {
        Some(page) => page,
        None => {
            fresh = sheet_render::lay_out(doc, &page, &measure);
            (&fresh.0, &fresh.1)
        }
    };
    // A selected flow only checks the starting frame and the destinations
    // it actually reaches. Other pages and unlinked frames stay untouched.
    let eligible = |id: &str| scope::frame(doc, styled, layout, id);
    let frames: Vec<_> = match (frame, &page) {
        (Some(id), _) if eligible(id) => vec![id.to_owned()],
        (Some(_), _) => Vec::new(),
        (_, Some(id)) => doc.index().children(id).iter().filter(|id| eligible(id)).cloned().collect(),
        (_, None) => doc.visible_roots(&page).into_iter().filter(|id| eligible(id)).collect(),
    };
    if frames.is_empty() {
        return Err("Select a top-level phone or tablet frame, or a page with mobile frames.".into());
    }
    let chooser = frames.len() > 1;
    let build = |toggles| Builder {
        source: doc, page: page.clone(), images: images.clone(), measure: measure.clone(),
        eligible: &eligible, frames: frames.clone(), toggles,
        keys: HashMap::new(), pictures: HashMap::new(), art: BTreeMap::new(),
        pixels: 0, bytes: 0, layers: 0, controls: HashSet::new(), warnings: BTreeSet::new(),
    };
    let mut builder = build(Toggles::Infer);
    // Independent buttons can multiply a screen's layouts. Keep projects
    // exportable without increasing either limit. Retry once from clean
    // state, preserving native controls, explicit bindings and kit states.
    let screens = match builder.screens(styled, layout) {
        Err(e) if matches!(builder.toggles, Toggles::Used) && matches!(e.as_str(), STATE_LIMIT | LAYER_LIMIT) => {
            builder = build(Toggles::Static);
            builder.screens(styled, layout)?
        }
        result => result?,
    };
    let report = Report {
        screens: screens.len(), controls: builder.controls.len(), artwork: builder.art.len(),
        states: screens.iter().map(|s| s.scenes.len()).sum(), warnings: builder.warnings,
    };
    Ok(Prepared { design: Design { screens, chooser }, report, art: builder.art })
}

impl Builder<'_> {
    fn screens(&mut self, styled: &StyledTree, layout: &Layout) -> Result<Vec<Screen>, String> {
        let mut screens = Vec::new();
        while screens.len() < self.frames.len() {
            if self.frames.len() > MAX_SCREENS {
                return Err("The project has more than 24 screens. Export one mobile flow at a time.".into());
            }
            let id = self.frames[screens.len()].clone();
            screens.push(self.screen(&id, styled, layout)?);
        }
        Ok(screens)
    }

    fn layer_key(&mut self, id: &str) -> String {
        let at = self.keys.len();
        self.keys.entry(id.into()).or_insert_with(|| format!("n{at}")).clone()
    }

    fn screen(&mut self, frame: &str, styled: &StyledTree, layout: &Layout) -> Result<Screen, String> {
        let doc = self.source;
        let [_, _, width, height] = layout.boxes[layout.by_node[frame]].rect;
        let device = doc.nodes.get(frame).and_then(DeviceFrame::of);
        // Only use the safe insets. The OS owns the status bar and camera
        // area. Sheet's simulated clock, signal and battery stay in Sheet.
        let (safe_top, safe_bottom) = device.map_or((0., 0.), |d| {
            let k = d.scale(width as f64, height as f64) as f32;
            (d.safe_top * k, d.safe_bottom * k)
        });
        let index = doc.index();
        let presentation = std::iter::once(frame).chain(index.children(frame).iter().map(String::as_str))
            .filter_map(|id| doc.element(id)?.attributes.get("data-presentation"))
            .find(|v| matches!(v.as_str(), "sheet" | "modal")).cloned().unwrap_or_default();
        let mut states = vec![states::Changes::default()];
        let mut scenes = Vec::<Scene>::new();
        while scenes.len() < states.len() {
            let at = scenes.len();
            let state = states[at].clone();
            let variant;
            let (current, styled, layout) = if at == 0 {
                (doc, styled, layout)
            } else {
                let current = Arc::new(state.apply(doc));
                let (styled, layout) = sheet_render::relayout_root_live(&current, &self.page, &self.measure, styled, layout, frame,
                    sheet_render::page_box(doc, &self.page), Default::default()).unwrap_or_else(|| sheet_render::lay_out(&current, &self.page, &self.measure));
                variant = (current, styled, layout);
                (&variant.0, &variant.1, &variant.2)
            };
            let mut canvas = layer::Canvas { doc: current, styled, layout, frame, state: &state, states: &mut states };
            let mut scene = Scene::default();
            let Some(&root) = layout.by_node.get(frame) else {
                return Err("A mobile interaction hides its entire screen. Hide a child or navigate to another frame instead.".into());
            };
            let [x, y, ..] = layout.boxes[root].rect;
            if canvas.draw(self, &mut scene, root, [x, y], false)?.is_none() {
                return Err("A mobile screen has no visible content. Check the frame’s size and visibility.".into());
            }
            scenes.push(scene);
            if scenes.len() == states.len() && scenes.len() > 1 {
                // A timer belongs to the screen visit, even when its layer is
                // hidden at the deadline. Complete its transitions in every
                // state, regardless of which scene first exposed the binding.
                // New destinations join the same bounded layout queue.
                let ids: BTreeSet<_> = scenes.iter().flat_map(|s| s.timers.keys().cloned()).collect();
                for (i, scene) in scenes.iter_mut().enumerate() {
                    if scene.timers.len() == ids.len() { continue; }
                    let state = states[i].clone();
                    let mut canvas = layer::Canvas { doc, styled, layout, frame, state: &state, states: &mut states };
                    for id in &ids {
                        if !scene.timers.contains_key(id) {
                            let mut handler = model::Handler::default();
                            canvas.actions(self, id, &mut handler)?;
                            scene.timers.insert(id.clone(), handler);
                        }
                    }
                }
            }
        }
        Ok(Screen { name: doc.layer_name(frame), width, safe_top, safe_bottom, presentation, scenes })
    }
}

/// Self-contained source for Copy and exportCode. Each image appears only once.
pub fn source(doc: &Arc<Document>, root: Option<&str>, images: &Images) -> Result<Source, String> {
    prepare(doc, root, images, None)?.source()
}

/// The normal Expo project uses static Metro image references and native TSX.
pub fn export(doc: &Arc<Document>, root: Option<&str>, images: &Images) -> Result<Project, String> {
    prepare(doc, root, images, None)?.project()
}

impl Prepared {
    pub(crate) fn source(self) -> Result<Source, String> {
        let module = tsx::generate(&self.design, Some(&self.art), &self.report.warnings)?;
        Ok(Source { code: module.code, report: self.report })
    }

    pub(crate) fn project(self) -> Result<Project, String> {
        let module = tsx::generate(&self.design, None, &self.report.warnings)?;
        let mut archive = Archive::new();
        archive.put("App.tsx", module.code.as_bytes())?;
        archive.put("package.json", &module.package()?)?;
        let config = serde_json::json!({ "expo": {
            "name": self.design.screens[0].name, "slug": "sheet-expo", "version": "1.0.0",
            "platforms": ["ios", "android"], "ios": { "supportsTablet": true }
        } });
        archive.put("app.json", &serde_json::to_vec_pretty(&config).map_err(|e| e.to_string())?)?;
        archive.put("index.ts", include_bytes!("mobile/expo/index.ts"))?;
        archive.put("tsconfig.json", include_bytes!("mobile/expo/tsconfig.json"))?;
        archive.put("README.md", include_bytes!("mobile/expo/README.md"))?;
        archive.put(".gitignore", b"node_modules/\n.expo/\ndist/\n")?;
        archive.finish(self)
    }
}

struct Archive(ZipWriter<Cursor<Vec<u8>>>);

impl Archive {
    fn new() -> Self {
        Self(ZipWriter::new(Cursor::new(Vec::new())))
    }

    fn put(&mut self, name: &str, data: &[u8]) -> Result<(), String> {
        let options = if name.ends_with(".png") {
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored)
        } else { SimpleFileOptions::default() };
        self.0.start_file(name, options).map_err(|e| e.to_string())?;
        self.0.write_all(data).map_err(|e| e.to_string())
    }

    fn finish(mut self, Prepared { report, art, .. }: Prepared) -> Result<Project, String> {
        self.put("export-notes.json", &serde_json::to_vec_pretty(&report).map_err(|e| e.to_string())?)?;
        for (name, bytes) in art { self.put(&name, &bytes)?; }
        let bytes = self.0.finish().map(Cursor::into_inner)
            .map_err(|e| format!("Could not finish the Expo project ({e}). Please export it again."))?;
        Ok(Project { bytes, report })
    }
}
