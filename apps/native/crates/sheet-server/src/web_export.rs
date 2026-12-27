//! Portable web exports for the native editor and both MCP export tools.
//! Project the requested page or subtree before reading any local assets.

use std::collections::{BTreeSet, HashMap, HashSet};

use serde_json::{Value, json};
use sheet_db::Db;
use sheet_model::{
    Document, Index, Node, Override, PropKind, PropValue, assets,
    code::{Lang, Styling},
};

mod fonts;
pub(crate) mod materials;
mod projection;
#[cfg(test)]
mod tests;

pub use fonts::FontRequirement;

const FRAGMENT_CONTEXT: &str = "This fragment omits its ancestors. Check parent layout, container queries, inherited variables and ancestor selectors in the destination.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Html,
    React(Lang),
    EffectUi,
    Three,
}

impl Target {
    pub fn is_component_code(self) -> bool {
        !matches!(self, Self::Html)
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Options {
    pub embed_fonts: bool,
    pub full_css: bool,
}

impl Options {
    pub(super) fn from_args(args: &Value, format: &str) -> Result<Self, String> {
        let flag = |name: &str| match args.get(name) {
            None => Ok(false),
            Some(value) => value.as_bool().ok_or_else(|| format!("Pass `{name}` as true or false. Nothing was exported.")),
        };
        let options = Self { embed_fonts: flag("embedFonts")?, full_css: flag("fullCss")? };
        if options.embed_fonts && format != "html" {
            return Err("Choose HTML to embed bundled fonts. Nothing was exported.".into());
        }
        if options.full_css && !matches!(format, "html" | "tsx" | "jsx" | "effect-ui") {
            return Err("Choose HTML, TSX, JSX or Effect UI to export full CSS. Nothing was exported.".into());
        }
        Ok(options)
    }
}

#[derive(Debug)]
pub struct Export {
    pub code: String,
    pub fonts: Vec<FontRequirement>,
    pub warnings: Vec<&'static str>,
}

impl Export {
    pub(super) fn annotate(&self, result: &mut Value) {
        result["fonts"] = json!(self.fonts);
        if self.warnings.contains(&FRAGMENT_CONTEXT) { result["context"] = json!(FRAGMENT_CONTEXT); }
        let warnings: Vec<_> = self.warnings.iter().copied().filter(|w| *w != FRAGMENT_CONTEXT).collect();
        if !warnings.is_empty() { result["warnings"] = json!(warnings); }
    }
}

pub fn code(
    db: &Db,
    doc: &Document,
    root: Option<&str>,
    styling: Styling,
    target: Target,
) -> Result<String, String> {
    export(db, doc, root, styling, target, Options::default()).map(|out| out.code)
}

pub fn export(
    db: &Db,
    doc: &Document,
    root: Option<&str>,
    styling: Styling,
    target: Target,
    options: Options,
) -> Result<Export, String> {
    export_with_images(db, doc, root, styling, target, options, None)
}

pub(crate) fn export_with_images(
    db: &Db,
    doc: &Document,
    root: Option<&str>,
    styling: Styling,
    target: Target,
    options: Options,
    images: Option<&sheet_render::Images>,
) -> Result<Export, String> {
    let component_code = target.is_component_code();
    if options.embed_fonts && component_code {
        return Err("Choose HTML to embed bundled fonts. Nothing was exported.".into());
    }
    if target == Target::Three {
        return Ok(Export { code: doc.to_three(root)?, fonts: Vec::new(), warnings: Vec::new() });
    }
    let mut out = project(doc, root, component_code)?;
    let mut warnings = Vec::new();
    if !options.full_css && projection::compact(&mut out, styling, component_code) {
        warnings.push("Kept CSS with uncertain selectors or dynamic dependencies. Use fullCss for all authored rules.");
    }
    if materials::project(&mut out, images, component_code) {
        warnings.push("Browser CSS approximates native materials with tint and backdrop filters. Export a PNG to retain glass refraction.");
    }
    if root.and_then(|id| doc.nodes.get(id)).and_then(Node::parent_id).is_some() {
        warnings.push(FRAGMENT_CONTEXT);
    }
    let fonts = fonts::requirements(&out, options.embed_fonts);
    if fonts.iter().any(|f| f.fallback) {
        warnings.push("Sheet substituted a requested face or weight. Check rendered fonts and fallback stacks at the destination.");
    }
    if options.embed_fonts && fonts.iter().any(|f| !f.embedded) {
        warnings.push("Some requested faces cannot be embedded. Supply licensed fonts or check fallback rendering.");
    }
    if options.embed_fonts && styling == Styling::Tailwind {
        warnings.push("Tailwind HTML still uses its CDN. Choose CSS styling for offline use.");
    }
    let responsive = if options.embed_fonts { fonts::responsive(&out, &fonts) } else { Vec::new() };
    let mut code = inline_code(db, out, root, styling, target, !options.full_css, images)?;
    if options.embed_fonts { fonts::embed(&mut code, &fonts, &responsive); }
    Ok(Export { code, fonts, warnings })
}

/// Serializes only the rules and variables that `root`'s subtree can use, without cloning `doc`.
pub(crate) fn scoped_css(doc: &Document, root: &str) -> String {
    projection::scoped_css(doc, root)
}

/// Check the same active text styles as an HTML export, without reading any image assets.
pub fn font_requirements(doc: &Document, root: Option<&str>, embed_fonts: bool) -> Result<Vec<FontRequirement>, String> {
    let projected = project(doc, root, false)?;
    Ok(fonts::requirements(&projected, embed_fonts))
}

/// Collects `root` and all of its descendants as borrowed `&str` references without cloning IDs.
pub(crate) fn subtree_ids<'a>(index: &'a Index, root: &'a str) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut stack = vec![root];
    while let Some(next) = stack.pop() {
        out.push(next);
        stack.extend(index.children(next).iter().rev().map(String::as_str));
    }
    out
}

fn project(doc: &Document, root: Option<&str>, react: bool) -> Result<Document, String> {
    let roots = match root {
        None => doc.visible_roots(&None),
        Some(id) if doc.hidden_by(id).is_some() => return Err("This layer is hidden. Show it in Layers before exporting it.".into()),
        Some(id) if doc.nodes.contains_key(id) => vec![id.to_owned()],
        Some(id) => {
            return Err(format!(
                "Layer or page `{id}` is missing. Choose an existing selection or omit rootId for Page 1."
            ));
        }
    };
    let roots: Vec<_> = roots.into_iter().filter(|id| !doc.layer_state(id).hidden).collect();
    let index = doc.index();
    let mut ids = BTreeSet::new();
    let mut pending = roots.clone();
    // React exports function definitions for instances, including nested components.
    let templates: HashMap<_, _> = doc
        .instances
        .values()
        .filter_map(|i| Some((i.root_id.as_str(), &doc.components.get(&i.component_id)?.template_root_ids)))
        .collect();
    while let Some(id) = pending.pop() {
        if doc.layer_state(&id).hidden || !ids.insert(id.clone()) {
            continue;
        }
        pending.extend(index.children(&id).iter().cloned());
        if react
            && let Some(roots) = templates.get(id.as_str())
        {
            pending.extend(roots.iter().cloned());
        }
    }
    let mut out = doc.project(roots, ids);
    out.metadata.layer_states.clone_from(&doc.metadata.layer_states);
    if let Some(id) = root {
        let page = sheet_render::page_of(doc, id);
        out.metadata.stage_colors =
            doc.stage_color(&page).map(|color| [(sheet_model::STAGE_MAIN_KEY.into(), color.into())].into());
        if let Some(Node::Element(element)) = out.nodes.get_mut(id) {
            element.parent_id = None;
        }
        if doc.element(id).is_some_and(|e| e.parent_id.is_some()) {
            let ids: HashSet<_> = out.nodes.keys().cloned().collect();
            let env = sheet_css::Env { viewport: sheet_render::page_box(doc, &page) };
            let original = sheet_css::StyledTree::inspect(doc, &page, env, &ids, &Default::default(), Default::default());
            if let Some(Node::Element(element)) = out.nodes.get_mut(id) {
                for source in original.values().flat_map(|inspection| inspection.sources.values()) {
                    for var in &source.variables {
                        if var.node.as_ref().is_some_and(|node| !ids.contains(node)) {
                            element.styles.entry(var.property.clone().into()).or_insert_with(|| var.value.clone());
                        }
                    }
                }
            }
            let isolated = sheet_css::StyledTree::inspect(&out, &None, env, &[id.to_owned()].into(), &Default::default(), Default::default());
            if let (Some(original), Some(isolated)) = (original.get(id), isolated.get(id))
                && let Some(Node::Element(element)) = out.nodes.get_mut(id)
            {
                for name in sheet_css::ComputedStyle::root().typography().keys() {
                    if let Some(value) = original.effective.get(name) && Some(value) != isolated.effective.get(name) {
                        element.styles.insert(name.clone().into(), value.clone());
                    }
                }
            }
        }
    }
    Ok(out)
}

fn inline_code(db: &Db, mut out: Document, root: Option<&str>, styling: Styling, target: Target, scoped: bool, images: Option<&sheet_render::Images>) -> Result<String, String> {
    let mut inline = Inline { db, images, cache: HashMap::new() };
    let mut stylesheets = std::mem::take(&mut out.stylesheets);
    {
        let reachable = projection::assets_reachable(&out, target.is_component_code());
        for sheet in stylesheets.values_mut() {
            for rule in sheet.rules.values_mut() {
                if scoped && !reachable(rule) {
                    rule.declarations.retain(|_, value| inline.css(value).is_ok());
                } else {
                    for value in rule.declarations.values_mut() {
                        inline.css(value)?;
                    }
                }
            }
            sheet.rules.retain(|_, rule| !rule.declarations.is_empty());
        }
    }
    out.stylesheets = stylesheets;
    for (_, node) in out.nodes.iter_mut() {
        if let Node::Element(e) = node {
            for (name, value) in &mut e.attributes {
                inline.attr(name, value)?;
            }
            for value in e.styles.values_mut() {
                inline.css(value)?;
            }
        }
    }
    if target.is_component_code() {
        // Hidden layers are left out of the projection, and so out of component code.
        let nodes = &out.nodes;
        let mut bindings = HashMap::<_, Vec<_>>::new();
        for component in out.components.values_mut() {
            if let Some(program) = &component.program {
                for (target, attribute, name) in program.attribute_bindings() {
                    if !nodes.contains_key(target) { continue }
                    let Some(prop) = component.props.iter_mut().find(|p| p.name == name) else { continue };
                    if let PropKind::String { default } = &mut prop.kind {
                        inline.attr(attribute, default)?;
                        bindings.entry(component.id.as_str()).or_default().push((target, attribute, name));
                    }
                }
            }
            for prop in &component.props {
                if let PropKind::Attribute { attribute, target } = &prop.kind {
                    bindings.entry(component.id.as_str()).or_default().push((target.as_str(), attribute.as_str(), prop.name.as_str()));
                }
            }
        }
        for i in out.instances.values_mut().filter(|i| nodes.contains_key(&i.root_id)) {
            for &(target, attribute, name) in bindings.get(i.component_id.as_str()).into_iter().flatten() {
                if !i.bindings.iter().any(|(live, t)| t == target && !nodes.contains_key(live))
                    && let Some(PropValue::Text(value)) = i.props.get_mut(name)
                {
                    inline.attr(attribute, value)?;
                }
            }
            for value in i.overrides.iter_mut().filter(|(live, _)| nodes.contains_key(*live)).map(|(_, value)| value) {
                if let Override::Attributes { attributes, .. } = value {
                    for (name, value) in attributes {
                        if let Some(value) = value {
                            inline.attr(name, value)?;
                        }
                    }
                }
                if let Override::Attributes { properties, .. } | Override::CustomProperties { properties } = value {
                    for value in properties.values_mut().flatten() {
                        inline.css(value)?;
                    }
                }
            }
        }
        match target {
            Target::React(lang) => out.to_react(root, styling, lang),
            Target::EffectUi => out.to_effect_ui(root, styling),
            Target::Html | Target::Three => unreachable!(),
        }
    } else if styling == Styling::Tailwind {
        Ok(out.to_tailwind_page())
    } else {
        Ok(out.to_page())
    }
}

struct Inline<'a> {
    db: &'a Db,
    images: Option<&'a sheet_render::Images>,
    cache: HashMap<String, String>,
}

impl Inline<'_> {
    fn url(&mut self, id: &str, original: &str) -> Result<String, String> {
        if !self.cache.contains_key(id) {
            let (media, bytes) = self
                .db
                .asset_bytes(id)
                .map_err(|e| e.to_string())?
                .or_else(|| {
                    let images = self.images?;
                    let (pixels, _) = images.get(original)
                        .or_else(|| images.get(&format!("/api/asset/{id}")))
                        .or_else(|| images.get(&format!("asset:{id}")))?;
                    Some(("image/png".into(), sheet_render::capture::encode_png(&pixels).ok()?))
                })
                .ok_or_else(|| format!("Local asset `{id}` is missing. Restore or replace it before exporting."))?;
            let mime = media.split(';').next().unwrap_or_default().trim();
            if !mime.contains('/') || !mime.bytes().all(|b| b.is_ascii_alphanumeric() || b"/-+._".contains(&b)) {
                return Err(format!("Asset `{id}` has an invalid media type. Replace the asset before exporting."));
            }
            self.cache.insert(id.into(), format!("data:{mime};base64,{}", sheet_db::b64::encode(&bytes)));
        }
        let mut url = self.cache[id].clone();
        if let Some((_, fragment)) = original.split_once('#') {
            url.push('#');
            url.push_str(fragment);
        }
        Ok(url)
    }

    fn css(&mut self, value: &mut String) -> Result<(), String> {
        let mut replacements = Vec::new();
        for (range, id) in assets::css_urls(value) {
            let url = self.url(id, &value[range.clone()])?;
            replacements.push((range, url));
        }
        for (range, url) in replacements.into_iter().rev() {
            value.replace_range(range, &url);
        }
        Ok(())
    }

    fn attr(&mut self, name: &str, value: &mut String) -> Result<(), String> {
        match name {
            "src" | "href" | "xlink:href" | "poster" => {
                if let Some(id) = assets::id(value) {
                    *value = self.url(id, value)?;
                }
            }
            "srcset" => {
                let mut parts = Vec::new();
                for item in value.split(',') {
                    let url = item.split_ascii_whitespace().next().unwrap_or_default();
                    parts.push(match assets::id(url) {
                        Some(id) => item.replacen(url, &self.url(id, url)?, 1),
                        None => item.to_owned(),
                    });
                }
                *value = parts.join(",");
            }
            _ => {}
        }
        Ok(())
    }
}
