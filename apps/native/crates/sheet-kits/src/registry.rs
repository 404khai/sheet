//! Reading kits over the shadcn registry protocol: an index, then one JSON file per component.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use serde_json::{Map, Value, json};

use crate::{Kit, Listing};
use crate::store::Sources;
use crate::web::{Reader, wait};

const DIRECTORY: &str = "https://ui.shadcn.com/r/registries.json";
/// The most components one kit brings, so a library of thousands stays usable.
pub const MAX_ITEMS: usize = 160;

/// Kits people ask for by name, offered first.
pub const FEATURED: [&str; 8] = ["@magicui", "@coss", "@kibo-ui", "@8bitcn", "@cult-ui", "@animate-ui", "@aceternity", "@ai-elements"];

/// shadcn's directory of community registries, read once per run.
pub fn directory() -> Result<&'static [Listing], String> {
    wait(async { listings(&Reader::new(false)?).await })
}

async fn listings(reader: &Reader) -> Result<&'static [Listing], String> {
    static LIST: OnceLock<Vec<Listing>> = OnceLock::new();
    if let Some(list) = LIST.get() {
        return Ok(list);
    }
    let mut list: Vec<Listing> = reader.get(DIRECTORY).await?.json.as_array().into_iter().flatten()
        .filter_map(|v| serde_json::from_value(v.clone()).ok()).collect();
    let score = |l: &Listing| l.ranking.as_ref().and_then(|r| r.score).unwrap_or(0.0);
    let rank = |l: &Listing| FEATURED.iter().position(|f| *f == l.name).unwrap_or(FEATURED.len());
    list.sort_by(|a, b| rank(a).cmp(&rank(b)).then(score(b).total_cmp(&score(a))));
    Ok(LIST.get_or_init(|| list))
}

/// What someone typed, as the address of a component with `{name}` in it, and maybe one name.
#[derive(Debug, PartialEq)]
pub(crate) struct Address {
    pub templates: Vec<String>,
    pub item: Option<String>,
    pub name: Option<String>,
}

pub(crate) fn address(input: &str, find: impl Fn(&str) -> Option<Listing>) -> Result<Address, String> {
    // `npx shadcn@latest add @magicui/globe` as copied from a kit's page.
    let word = input.split_whitespace().find(|w| w.starts_with('@') || w.starts_with("http://") || w.starts_with("https://"))
        .or_else(|| input.split_whitespace().last()).ok_or("Type a kit's name or paste its registry address.")?;
    let word = word.trim_matches(['"', '\'']);
    if !word.contains("://") && (word.starts_with('@') || !word.contains('.')) {
        let (name, item) = match word.trim_start_matches('@').split_once('/') {
            Some((n, i)) => (n, Some(i.to_owned())),
            None => (word.trim_start_matches('@'), None),
        };
        let listing = find(&format!("@{name}")).ok_or_else(|| format!("shadcn's directory lists no kit called {name}. Paste its registry address instead."))?;
        return Ok(Address { templates: vec![listing.url], item, name: Some(listing.name) });
    }
    let full = if word.contains("://") { word.to_owned() } else { format!("https://{word}") };
    let url = url::Url::parse(&full).map_err(|_| format!("{word} is not a web address."))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err("Use an http or https address.".into());
    }
    let clean = full.split(['?', '#']).next().unwrap_or(&full).trim_end_matches('/').to_owned();
    if clean.contains("{name}") {
        return Ok(Address { templates: vec![clean], item: None, name: None });
    }
    if let Some((base, file)) = clean.rsplit_once('/').filter(|(_, f)| f.ends_with(".json")) {
        let item = file.trim_end_matches(".json");
        let item = (!matches!(item, "registry" | "index")).then(|| item.to_owned());
        return Ok(Address { templates: vec![format!("{base}/{{name}}.json")], item, name: None });
    }
    let origin = url.origin().ascii_serialization();
    let mut templates = vec![format!("{clean}/r/{{name}}.json"), format!("{clean}/{{name}}.json"), format!("{clean}/registry/{{name}}.json")];
    if clean != origin {
        templates.push(format!("{origin}/r/{{name}}.json"));
    }
    Ok(Address { templates, item: None, name: None })
}

fn fill(template: &str, name: &str) -> String {
    template.replace("{style}", "new-york-v4").replace("{name}", name)
}

fn slug(s: &str) -> String {
    let s: String = s.to_ascii_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    s.split('-').filter(|p| !p.is_empty()).collect::<Vec<_>>().join("-")
}

fn kind(item: &Value) -> &str {
    item["type"].as_str().unwrap_or("").trim_start_matches("registry:")
}

fn has_source(item: &Value) -> bool {
    item["files"].as_array().is_some_and(|f| !f.is_empty() && f.iter().all(|f| f["content"].is_string()))
}

/// Which of a registry's entries to read: its components, the code they share, and an example each.
pub(crate) fn wanted(index: &[Value]) -> Vec<String> {
    let of = |kinds: &[&str]| index.iter().filter(|i| kinds.contains(&kind(i))).filter_map(|i| i["name"].as_str()).map(str::to_owned).collect::<Vec<_>>();
    let mut parts = of(&["ui"]);
    if parts.is_empty() { parts = of(&["component"]) }
    if parts.is_empty() { parts = of(&["block", "item"]) }
    parts.truncate(MAX_ITEMS);
    let known: BTreeSet<&str> = parts.iter().map(String::as_str).collect();
    let mut examples: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for item in index.iter().filter(|i| kind(i) == "example") {
        let Some(name) = item["name"].as_str() else { continue };
        let Some(owner) = known.iter().filter(|k| name == **k || name.strip_prefix(**k).is_some_and(|r| r.starts_with('-'))).max_by_key(|k| k.len()) else { continue };
        examples.entry(owner).or_default().push(name);
    }
    let mut out = parts.clone();
    for names in examples.values_mut() {
        names.sort_by_key(|n| (!n.ends_with("-demo"), n.len()));
        out.extend(names.iter().take(6).map(|n| (*n).to_owned()));
    }
    out.extend(of(&["lib", "hook", "style", "theme"]).into_iter().take(80));
    let mut seen = BTreeSet::new();
    out.retain(|n| seen.insert(n.clone()));
    out
}

fn vars(value: &Value) -> Value {
    json!({ "light": value["light"].as_object().cloned().unwrap_or_default(), "dark": value["dark"].as_object().cloned().unwrap_or_default(), "theme": value["theme"].as_object().cloned().unwrap_or_default() })
}

/// Only what the reader uses of a registry entry.
fn trim(item: Value) -> Value {
    let mut out = Map::new();
    for key in ["name", "type", "title", "description", "cssVars", "css"] {
        if let Some(v) = item.get(key).filter(|v| !v.is_null()) {
            out.insert(key.into(), v.clone());
        }
    }
    let files: Vec<Value> = item["files"].as_array().into_iter().flatten().filter(|f| f["content"].is_string()).map(|f| {
        json!({ "path": f["path"].as_str().unwrap_or("component.tsx"), "type": f["type"], "target": f["target"].as_str().filter(|t| !t.is_empty()), "content": f["content"] })
    }).collect();
    out.insert("files".into(), files.into());
    Value::Object(out)
}

/// Reads the kit `input` names: a directory name such as `@magicui`, a registry or component
/// address, or the `npx shadcn add` line a kit's page shows. `local` also allows addresses on
/// this computer and its network. `progress` stops it with false.
pub fn fetch(input: &str, local: bool, progress: &dyn Fn(usize, usize) -> bool) -> Result<(Sources, Kit), String> {
    wait(read(input, local, progress))
}

const STOPPED: &str = "Stopped. Nothing was added.";

async fn read(input: &str, local: bool, progress: &dyn Fn(usize, usize) -> bool) -> Result<(Sources, Kit), String> {
    let reader = Reader::new(local)?;
    let list = listings(&reader).await;
    let at = address(input, |name| list.as_ref().ok()?.iter().find(|l| l.name.eq_ignore_ascii_case(name)).cloned()).map_err(|e| match &list {
        Err(down) if input.trim_start().starts_with('@') => down.clone(),
        _ => e,
    })?;
    let mut first = None;
    let mut at_once = 1;
    let mut found = None;
    'search: for template in &at.templates {
        for file in ["registry", "index"] {
            if !progress(0, 1) { return Err(STOPPED.into()) }
            match reader.get(&fill(template, file)).await {
                Ok(v) if v.json["items"].is_array() || v.json.is_array() => {
                    at_once = v.at_once;
                    found = Some((template.clone(), v.json));
                    break 'search;
                }
                Ok(_) => { first.get_or_insert_with(|| format!("{} lists no components.", fill(template, file))); }
                Err(e) => { first.get_or_insert(e); }
            }
        }
    }
    let (template, index) = match (found, &at.item) {
        (Some(found), _) => found,
        // A registry without an index can still give one component.
        (None, Some(item)) => {
            let template = at.templates[0].clone();
            let one = reader.get(&fill(&template, item)).await?.json;
            (template, json!({ "items": [one] }))
        }
        (None, None) => return Err(format!("{} Paste the address of its registry.json, or of one component.", first.unwrap_or_default())),
    };
    let entries = index["items"].as_array().or(index.as_array()).cloned().unwrap_or_default();
    let homepage = index["homepage"].as_str().unwrap_or_default().to_owned();
    let host = url::Url::parse(&fill(&template, "x")).ok().and_then(|u| u.host_str().map(|h| h.trim_start_matches("www.").to_owned())).unwrap_or_default();
    let listed = list.as_ref().ok().and_then(|l| l.iter().find(|l| at.name.as_ref() == Some(&l.name) || l.url == template));
    let id = slug(listed.map_or_else(|| index["name"].as_str().filter(|n| !n.contains(' ')).unwrap_or(host.split('.').next().unwrap_or("kit")), |l| l.name.trim_start_matches('@')));
    let id = if id.is_empty() || id == crate::DEFAULT { format!("kit-{}", slug(&host)) } else { id };
    let name = index["name"].as_str().filter(|n| !n.is_empty() && !n.starts_with('@')).map_or_else(|| id.clone(), str::to_owned);
    let names = wanted(&entries);
    if names.is_empty() {
        return Err(format!("{name} publishes no components."));
    }
    let by_name: BTreeMap<&str, &Value> = entries.iter().filter_map(|i| Some((i["name"].as_str()?, i))).collect();
    let mut got = BTreeMap::new();
    let mut failure = None;
    let gate = Arc::new(tokio::sync::Semaphore::new(at_once));
    let mut reads = tokio::task::JoinSet::new();
    for (i, name) in names.iter().enumerate() {
        if let Some(entry) = by_name.get(name.as_str()).filter(|e| has_source(e)) {
            got.insert(i, trim((*entry).clone()));
            continue;
        }
        let (reader, gate, url) = (reader.clone(), gate.clone(), fill(&template, name));
        reads.spawn(async move {
            let _turn = gate.acquire_owned().await;
            (i, reader.get(&url).await)
        });
    }
    let (total, mut done) = (names.len(), names.len() - reads.len());
    loop {
        // Dropping `reads` gives up on the files still on their way.
        if !progress(done, total) { return Err(STOPPED.into()) }
        match tokio::time::timeout(Duration::from_millis(100), reads.join_next()).await {
            Err(_) => continue,
            Ok(None) => break,
            Ok(Some(Ok((i, Ok(item))))) => { got.insert(i, trim(item.json)); }
            Ok(Some(Ok((_, Err(e))))) => { failure.get_or_insert(e); }
            Ok(Some(Err(_))) => {}
        }
        done += 1;
    }
    let items: Vec<Value> = got.into_values().collect();
    if !items.iter().any(|i| i["files"].as_array().is_some_and(|f| !f.is_empty())) {
        return Err(failure.unwrap_or_else(|| format!("{name} publishes no component source.")));
    }
    let description = listed.map(|l| l.description.clone()).unwrap_or_default();
    let kit = Kit { id: id.clone(), name, homepage: if homepage.is_empty() { listed.map(|l| l.homepage.clone()).unwrap_or_default() } else { homepage }, description, url: template, ..Default::default() };
    Ok((Sources { id, items, vars: vars(&index["cssVars"]), css: index["css"].clone() }, kit))
}
