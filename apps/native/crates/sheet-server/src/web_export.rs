//! Portable web exports for the native editor and both MCP export tools.
//! Project the requested page or subtree before reading any local assets.

use std::collections::{BTreeSet, HashMap};

use sheet_db::Db;
use sheet_model::{
    Document, Node, Override, PropKind, PropValue, assets,
    code::{Lang, Styling},
};

pub fn code(
    db: &Db,
    doc: &Document,
    root: Option<&str>,
    styling: Styling,
    react: Option<Lang>,
) -> Result<String, String> {
    let roots = match root {
        None => doc.visible_roots(&None),
        Some(id) if doc.nodes.contains_key(id) => vec![id.to_owned()],
        Some(id) => {
            return Err(format!(
                "Layer or page `{id}` is missing. Choose an existing selection or omit rootId for Page 1."
            ));
        }
    };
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
        if !ids.insert(id.clone()) {
            continue;
        }
        pending.extend(index.children(&id).iter().cloned());
        if react.is_some()
            && let Some(roots) = templates.get(id.as_str())
        {
            pending.extend(roots.iter().cloned());
        }
    }
    let mut out = doc.project(roots, ids);
    if let Some(id) = root {
        let page = sheet_render::page_of(doc, id);
        out.metadata.stage_colors =
            doc.stage_color(&page).map(|color| [(sheet_model::STAGE_MAIN_KEY.into(), color.into())].into());
        if let Some(Node::Element(element)) = out.nodes.get_mut(id) {
            element.parent_id = None;
            if element.styles.get("position").is_some_and(|v| v == "absolute") {
                for key in ["inset", "left", "top", "right", "bottom"] {
                    element.styles.remove(key);
                }
                element.styles.insert("position".into(), "relative".into());
            }
        }
    }
    let index = out.index();
    let mut inline = Inline { db, cache: HashMap::new() };
    let mut stylesheets = std::mem::take(&mut out.stylesheets);
    for sheet in stylesheets.values_mut() {
        for rule in sheet.rules.values_mut() {
            if !rule.declarations.values().any(|v| assets::css_references(v).next().is_some()) {
                continue;
            }
            let keyframe = rule.conditions.iter().any(|c| matches!(c, sheet_model::Condition::Keyframes { .. }));
            if !keyframe && !sheet_css::rules::preview_selector_matches(&out, &index, &rule.selector) {
                rule.declarations.retain(|_, value| assets::css_references(value).next().is_none());
                continue;
            }
            for value in rule.declarations.values_mut() {
                inline.css(value)?;
            }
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
    if let Some(lang) = react {
        for i in out.instances.values_mut().filter(|i| out.nodes.contains_key(&i.root_id)) {
            if let Some(component) = out.components.get(&i.component_id) {
                for prop in &component.props {
                    if let PropKind::Attribute { attribute, .. } = &prop.kind
                        && let Some(PropValue::Text(value)) = i.props.get_mut(&prop.name)
                    {
                        inline.attr(attribute, value)?;
                    }
                }
            }
            for value in i.overrides.values_mut() {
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
        out.to_react(root, styling, lang)
    } else if styling == Styling::Tailwind {
        Ok(out.to_tailwind_page())
    } else {
        Ok(out.to_page())
    }
}

struct Inline<'a> {
    db: &'a Db,
    cache: HashMap<String, String>,
}

impl Inline<'_> {
    fn url(&mut self, id: &str, original: &str) -> Result<String, String> {
        if !self.cache.contains_key(id) {
            let (media, bytes) = self
                .db
                .asset_bytes(id)
                .map_err(|e| e.to_string())?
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
