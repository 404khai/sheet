//! `sheet git merge-driver`: Git's merge of one design file, layer by layer.
//!
//! Git calls it once for each file both sides changed, before the merge has a commit to read
//! the rest of the design from. So this only answers for that file. What a layer needs from
//! another one, such as its component or an image, Sheet checks when it loads the design.
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use sheet_model::merge::{Scope, merge, merge_records};
use sheet_model::{Component, Document, ElementNode, Instance, Node};

use super::snapshot::{self, FORMAT, Header, file_key, frame_json, image_digest, json, parse, parse_frame};
use super::{Result, command, error};

/// Merges `theirs` into the file at `ours`, as Git's `%O %A %B`. `path` is where the file is in
/// the repository. Returns whether that settled it; if not, `ours` has conflict markers.
pub fn merge_driver(base: &Path, ours: &Path, theirs: &Path, path: &str) -> Result<bool> {
    let [was, main, branch] = [base, ours, theirs].map(|file| fs::read(file).map_err(error));
    let (was, main) = (was?, main?);
    let choice = match merge_file(path, [&was, &main, &branch?]) {
        Ok(Some(merged)) => return fs::write(ours, merged).map(|()| true).map_err(error),
        Ok(None) => true,
        Err(e) => {
            eprintln!("Sheet: merging {path} as text. {e}");
            // Branches that merged each other before can have a base with a conflict of its own,
            // and then nothing tells whether the layers fit together.
            snapshot::conflicted(&was)
        }
    };
    if !merge_text(base, ours, theirs)? {
        return Ok(false);
    }
    if choice {
        // The lines fit together and the layers do not. Without a base, every difference collides.
        let nothing = tempfile::NamedTempFile::new().map_err(error)?;
        fs::write(ours, main).map_err(error)?;
        merge_text(nothing.path(), ours, theirs)?;
    }
    Ok(!choice)
}

/// What Git does without a driver. Returns whether there were no conflicts.
fn merge_text(base: &Path, ours: &Path, theirs: &Path) -> Result<bool> {
    let status = command(Path::new(".")).args(["merge-file", "-L", "ours", "-L", "base", "-L", "theirs", "--"]).args([ours, base, theirs]).status().map_err(error)?;
    match status.code() {
        Some(0) => Ok(true),
        // The number of conflicts, up to 127.
        Some(1..=127) => Ok(false),
        _ => Err(error("Git could not merge the file.")),
    }
}

/// The merged file as Sheet writes it, or `None` when a person has to choose. An error means a
/// version is not a file that this Sheet writes.
fn merge_file(path: &str, versions: [&[u8]; 3]) -> Result<Option<Vec<u8>>> {
    let (folder, name) = path.rsplit_once('/').unwrap_or_default();
    match name {
        "document.json" => merge_header(versions),
        "styles.json" => {
            let docs = read(name, versions)?.map(|sheets| Document { stylesheets: sheets, ..blank() });
            merge_documents(docs)?.map(|doc| json(&doc.stylesheets)).transpose()
        }
        // Both sides can have linked the same code or the same layer, each in a record of its own.
        "components.json" => {
            let merged = merge_map(&read(name, versions)?, Scope::Component, |component: &Component| {
                let code = component.source().map(|code| vec![code.repository.as_deref(), Some(&code.path), Some(&code.symbol)]);
                code.into_iter().chain(component.template_root_ids.iter().map(|id| vec![Some(id.as_str())])).collect()
            })?;
            merged.map(|components| json(&components)).transpose()
        }
        "instances.json" => {
            let records = read(name, versions)?;
            let merged = merge_map(&records, Scope::Instance, |instance: &Instance| {
                let code = instance.source.as_ref().map(|code| vec![code.repository.as_deref(), Some(&code.path), Some(&code.owner), Some(&code.tag), code.key.as_deref()]);
                code.into_iter().chain([vec![Some(instance.root_id.as_str())]]).collect()
            })?;
            let [_, ours, theirs] = &records;
            // Sheet leaves an override behind when its layer goes. Only one that the merge put astray is lost.
            let kept = |instances: &BTreeMap<String, Instance>| astray(instances).is_subset(&(&astray(ours) | &astray(theirs)));
            merged.filter(|instances| !linked_twice(&records) && kept(instances) && !reshaped(instances, &records)).map(|instances| json(&instances)).transpose()
        }
        // After the others, because a design can be named Frames.
        _ if folder.ends_with("/frames") => merge_frame(name, versions),
        _ => Err(error("It is not a design file.")),
    }
}

/// Whether both sides linked the same layer, one of them maybe as part of a layer around it.
fn linked_twice([base, ours, theirs]: &[BTreeMap<String, Instance>; 3]) -> bool {
    let new = |side: &BTreeMap<String, Instance>, other: &BTreeMap<String, Instance>| {
        side.iter().filter(|(id, _)| !base.contains_key(*id) && !other.contains_key(*id)).flat_map(|(_, instance)| instance.bindings.keys().cloned()).collect::<BTreeSet<_>>()
    };
    !new(ours, theirs).is_disjoint(&new(theirs, ours))
}

/// Whether one side linked a copy in an instance that has other layers on the other side, or is gone.
fn reshaped(merged: &BTreeMap<String, Instance>, [base, ours, theirs]: &[BTreeMap<String, Instance>; 3]) -> bool {
    [(ours, theirs), (theirs, ours)].into_iter().any(|(side, other)| {
        let changed = base.iter().filter(|(id, was)| other.get(*id).is_none_or(|is| is.bindings != was.bindings));
        let copies: BTreeSet<_> = changed.flat_map(|(_, was)| was.bindings.keys()).collect();
        side.iter().any(|(id, instance)| merged.contains_key(id) && !other.contains_key(id) && instance.bindings.keys().any(|live| copies.contains(live)))
    })
}

/// Overrides that nothing applies, as instance and layer: of a layer the instance doesn't have, or
/// that is the root of another instance, which has its own.
fn astray(instances: &BTreeMap<String, Instance>) -> BTreeSet<(String, String)> {
    let roots: BTreeSet<_> = instances.values().map(|instance| &instance.root_id).collect();
    let of = |instance: &Instance, live: &String| !instance.bindings.contains_key(live) || (*live != instance.root_id && roots.contains(live));
    instances.iter().flat_map(|(id, instance)| instance.overrides.keys().filter(|live| of(instance, live)).map(|live| (id.clone(), live.clone()))).collect()
}

/// The three versions of a file. The base is empty when both sides added it.
fn read<T: Default + Serialize + DeserializeOwned>(name: &str, versions: [&[u8]; 3]) -> Result<[T; 3]> {
    read_as(versions, |bytes| parse(name, bytes), json)
}

fn read_as<T: Default>([base, ours, theirs]: [&[u8]; 3], parse: impl Fn(&[u8]) -> Result<T>, write: impl Fn(&T) -> Result<Vec<u8>>) -> Result<[T; 3]> {
    let one = |bytes: &[u8]| {
        let value = parse(bytes)?;
        // Writing it again would drop what a newer Sheet or a person put there.
        if write(&value)? == bytes { Ok(value) } else { Err(error("It is not as this Sheet writes it.")) }
    };
    Ok([if base.is_empty() { T::default() } else { one(base)? }, one(ours)?, one(theirs)?])
}

fn values<T: Serialize>([base, ours, theirs]: [&T; 3]) -> Result<[Value; 3]> {
    let value = |version| serde_json::to_value(version).map_err(error);
    Ok([value(base)?, value(ours)?, value(theirs)?])
}

fn blank() -> Document {
    Document::empty("design_file", "", 0.)
}

/// A layer that another file has, or that only its ID matters of.
fn stand_in(id: &str) -> Node {
    Node::Element(ElementNode { id: id.into(), parent_id: None, order: 0., namespace: Default::default(), tag: "div".into(), attributes: Default::default(), styles: Default::default() })
}

fn merge_documents(mut docs: [Document; 3]) -> Result<Option<Document>> {
    for doc in &mut docs {
        doc.sync_orders();
        snapshot::validate(doc)?;
    }
    let [base, ours, theirs] = &docs;
    let Ok(merged) = merge(base, ours, theirs, &BTreeMap::new()) else { return Ok(None) };
    // A layer that one side added to a frame the other deleted goes with the frame.
    let lost = [ours, theirs].into_iter().flat_map(|side| side.nodes.keys()).any(|id| !base.nodes.contains_key(id) && !merged.document.nodes.contains_key(id));
    Ok((merged.conflicts.is_empty() && !lost && snapshot::validate(&merged.document).is_ok()).then_some(merged.document))
}

fn merge_frame(name: &str, versions: [&[u8]; 3]) -> Result<Option<Vec<u8>>> {
    let files: [(BTreeMap<String, Node>, BTreeSet<String>); 3] = read_as(versions, |bytes| parse_frame(name, bytes), |(nodes, named)| frame_json(&nodes.iter().collect(), |id| named.contains(id)))?;
    // A branch that upgraded the files stays upgraded.
    let old = files[1..].iter().all(|(nodes, named)| nodes.len() == named.len());
    let files = files.map(|(nodes, _)| nodes);
    let root = |id: &str| name.strip_suffix(".json") == Some(&file_key(id));
    // A frame on an added page names that page, which has a file of its own.
    let pages: BTreeSet<String> = files.iter().flatten().filter(|(id, _)| root(id)).filter_map(|(_, node)| node.parent_id()).map(str::to_owned).collect();
    let [ours, theirs] = [&files[1], &files[2]].map(|file| file.keys().any(|id| root(id)));
    if files.iter().flatten().any(|(id, _)| pages.contains(id)) || !(ours || theirs) {
        return Err(error("It has a layer in the wrong place."));
    }
    if !(ours && theirs) {
        // Git took a new frame for this one renamed. They have no layer in common.
        return Ok(None);
    }
    let docs = files.map(|nodes| {
        let mut doc = blank();
        for node in pages.iter().map(|id| stand_in(id)).chain(nodes.into_values()) {
            doc.nodes.insert(node.id().to_owned(), node);
        }
        doc
    });
    merge_documents(docs)?.map(|doc| frame_json(&doc.nodes.iter().filter(|(id, _)| !pages.contains(*id)).collect(), |_| old)).transpose()
}

fn merge_header(versions: [&[u8]; 3]) -> Result<Option<Vec<u8>>> {
    let headers: [Header; 3] = read("document.json", versions)?;
    let [base, ours, theirs] = &headers;
    if ours.id != theirs.id {
        // Git took another design for this one renamed.
        return Ok(None);
    }
    let kind = |header: &Header| (header.model.clone(), header.schema_version, header.metadata.declarations_ordered);
    if [ours, theirs].iter().any(|header| !(1..=FORMAT).contains(&header.format)) || kind(ours) != kind(theirs) {
        return Err(error("The versions are not of one design in a format this Sheet knows."));
    }
    let images = values([&base.assets, &ours.assets, &theirs.assets])?;
    let layers: BTreeSet<String> = headers.iter().flat_map(|header| header.metadata.layer_states.keys().cloned()).collect();
    let docs = headers.each_ref().map(|header| {
        let mut doc = Document { name: header.name.clone(), metadata: header.metadata.clone(), model: ours.model.clone(), schema_version: ours.schema_version, ..blank() };
        for id in &layers {
            doc.nodes.insert(id.clone(), stand_in(id));
        }
        doc
    });
    let (Some(doc), Some(images)) = (merge_documents(docs)?, merge_records(Scope::Document, &images)) else { return Ok(None) };
    let images: BTreeMap<String, String> = serde_json::from_value(images).map_err(error)?;
    let format = ours.format.max(theirs.format);
    // Git removes the file of an image that one side stopped using, also when the other side
    // started to use it under another ID.
    let digests = |images: &BTreeMap<String, String>| images.values().filter_map(|entry| image_digest(entry)).map(str::to_owned).collect::<BTreeSet<_>>();
    let [had, ours_has, theirs_has] = headers.each_ref().map(|header| digests(&header.assets));
    if digests(&images).iter().any(|digest| had.contains(digest) && !(ours_has.contains(digest) && theirs_has.contains(digest))) {
        return Ok(None);
    }
    let [_, ours, _] = headers;
    json(&Header { format, name: doc.name, metadata: doc.metadata, assets: images, ..ours }).map(Some)
}

/// `once` gives what no two records can both have.
fn merge_map<T: Serialize + DeserializeOwned>(records: &[BTreeMap<String, T>; 3], scope: Scope, once: for<'a> fn(&'a T) -> Vec<Vec<Option<&'a str>>>) -> Result<Option<BTreeMap<String, T>>> {
    let Some(merged) = merge_records(scope, &values(records.each_ref())?) else { return Ok(None) };
    let Ok(merged) = serde_json::from_value::<BTreeMap<String, T>>(merged) else { return Ok(None) };
    let mut seen = BTreeSet::new();
    let fits = merged.values().flat_map(once).all(|own| seen.insert(own));
    Ok(fits.then_some(merged))
}
