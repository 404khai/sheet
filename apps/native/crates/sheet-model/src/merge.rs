//! Three-way merge of documents: base, Main (left) and a branch (right), field by field.
//!
//! Agreement wins, a one-sided change wins, objects recurse, and anything else is a conflict
//! that takes Main's value unless a resolution picks the branch. Order arrays are re-derived
//! from `order` fields afterwards, so two independent inserts never conflict.
//!
//! Fields merge one entry at a time, so what spans entries is settled around that: edits in
//! instances (`settle_instances`) and then where a layer sits (`settle_places`) before it, and what
//! a layer kept against a deletion needs after it (`keep_whole`). What a layer is (text, an element
//! or an instance of a component) merges in one piece. What an instance copies from its component is
//! not merged at all: the template is, and the copies follow it (`Copies`). Conflicts depend on the
//! three documents and never on the picks, so a review lists every choice an apply can ask for.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use serde::Serialize;
use serde_json::{Map, Value};

use crate::components::MAX_NESTING;
use crate::{Document, Instance, Override, ParseError};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Scope {
    Node,
    Stylesheet,
    Rule,
    Component,
    Instance,
    Document,
}

impl Scope {
    fn name(self) -> &'static str {
        match self {
            Scope::Node => "node",
            Scope::Stylesheet => "stylesheet",
            Scope::Rule => "rule",
            Scope::Component => "component",
            Scope::Instance => "instance",
            Scope::Document => "document",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Main,
    Branch,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Conflict {
    pub id: String,
    pub scope: Scope,
    pub target_id: String,
    pub path: String,
    pub base: Option<Value>,
    pub main: Option<Value>,
    pub draft: Option<Value>,
}

pub use crate::diff::Diff as Summary;

#[derive(Debug)]
pub struct Merged {
    pub document: Document,
    pub conflicts: Vec<Conflict>,
    pub unresolved: Vec<String>,
    pub summary: Summary,
}

struct Ctx<'a> {
    conflicts: Vec<Conflict>,
    unresolved: Vec<String>,
    resolutions: &'a BTreeMap<String, Side>,
}

impl Ctx<'_> {
    /// Records a choice only a person can make and returns the side it takes: Main until picked.
    fn conflict(&mut self, scope: Scope, target: &str, path: &str, base: Option<Value>, main: Option<Value>, draft: Option<Value>) -> Side {
        let id = conflict_id(scope, target, path);
        let picked = self.resolutions.get(&id).copied();
        if picked.is_none() {
            self.unresolved.push(id.clone());
        }
        self.conflicts.push(Conflict { id, scope, target_id: target.to_owned(), path: path.to_owned(), base, main, draft });
        picked.unwrap_or(Side::Main)
    }
}

fn conflict_id(scope: Scope, target: &str, path: &str) -> String {
    format!("{}:{target}:{}", scope.name(), if path.is_empty() { "$" } else { path })
}

/// The fields with declarations, where a later shorthand overrides an earlier longhand.
const DECLARATIONS: [&str; 2] = ["styles", "declarations"];

/// Whether the values of the field `key` are the same. JSON objects are equal in any order, and
/// declarations are not.
fn same(key: &str, a: Option<&Value>, b: Option<&Value>) -> bool {
    match (a, b) {
        (Some(Value::Object(a)), Some(Value::Object(b))) => {
            a.len() == b.len() && a.iter().all(|(key, value)| same(key, Some(value), b.get(key))) && (!DECLARATIONS.contains(&key) || a.keys().eq(b.keys()))
        }
        _ => a == b,
    }
}

/// The names of both sides in the order to write them. Setting a declaration moves it to the end so
/// that it wins. What the branch set comes after what only Main has, as if it was set last, and keeps
/// its place among the branch's own. The others are in Main's order. `kept` is whether Main's side of
/// a conflict was taken, for a value or a deletion: then all that has Main's value in `merged` looks
/// as it does there.
fn written_order<'a>(base: &Entries, main: &'a Entries, branch: &'a Entries, merged: &Entries, kept: bool) -> Vec<&'a String> {
    // What the branch added, moved or set.
    let mut set: HashSet<&String> = branch.keys().collect();
    let mut left = branch.keys().filter(|key| base.contains_key(*key)).peekable();
    for key in base.keys().filter(|key| branch.contains_key(*key)) {
        // One that already was last stays there when it is set.
        if left.next_if(|next| *next == key).is_some() && branch[key] == base[key] {
            set.remove(key);
        }
    }
    let mains = |key: &String| kept && main.contains_key(key) && main.get(key) == merged.get(key);
    set.retain(|key| !mains(key));
    let mut places: HashMap<&String, _> = HashMap::new();
    let mut at = 0;
    for key in branch.keys() {
        at += usize::from(set.contains(key));
        if !kept || branch.get(key) == merged.get(key) {
            places.insert(key, (at, !set.contains(key)));
        }
    }
    let mut keys: Vec<&String> = main.keys().filter(|key| !set.contains(*key)).chain(branch.keys().filter(|key| set.contains(*key))).collect();
    keys.sort_by_key(|key| places.get(*key).copied().unwrap_or((0, true)));
    if !kept {
        return keys;
    }
    // Only surviving names constrain the order. Keep what both sides agree on and Main's order
    // among its own values. In order of priority, keep the rest in the branch's order, after
    // names absent from the branch, and after names the branch put before them. Drop one condition
    // at a time if none is free to go next. The fixed orders both follow Main so cannot cycle.
    keys.retain(|key| merged.contains_key(*key));
    let [on_main, on_branch] = [main, branch].map(|side| side.keys().enumerate().map(|(at, key)| (key, at)).collect::<HashMap<_, _>>());
    let first = |places: &HashMap<&String, usize>, a: &String, b: &String| matches!((places.get(a), places.get(b)), (Some(a), Some(b)) if a < b);
    let fixed = |a: &String, b: &String| first(&on_main, a, b) && (first(&on_branch, a, b) || (mains(a) && mains(b)));
    let by_side = |a: &String, b: &String| fixed(a, b) || (!mains(a) && !mains(b) && first(&on_branch, a, b));
    let incoming_last = |a: &String, b: &String| by_side(a, b) || (!branch.contains_key(a) && !mains(b));
    let as_written = |a: &String, b: &String| incoming_last(a, b) || (!mains(b) && first(&on_branch, a, b));
    fn free(keys: &[&String], before: impl Fn(&String, &String) -> bool) -> Option<usize> {
        keys.iter().position(|key| !keys.iter().any(|other| before(other, key)))
    }
    let mut ordered = Vec::new();
    while let Some(next) = free(&keys, as_written).or_else(|| free(&keys, incoming_last)).or_else(|| free(&keys, by_side)).or_else(|| free(&keys, fixed)) {
        ordered.push(keys.remove(next));
    }
    ordered
}

/// `None` is a missing value (absent key or deleted entry).
fn merge_value(base: Option<&Value>, left: Option<&Value>, right: Option<&Value>, scope: Scope, target: &str, path: &str, cx: &mut Ctx<'_>) -> Option<Value> {
    let field = path.rsplit('.').next().unwrap_or_default();
    if same(field, left, right) {
        return left.cloned();
    }
    if same(field, base, left) {
        return right.cloned();
    }
    if same(field, base, right) {
        return left.cloned();
    }
    if let (Some(Value::Object(l)), Some(Value::Object(r))) = (left, right)
        && matches!(base, None | Some(Value::Object(_)))
        && !matches!((scope, path), (Scope::Component, "program.source") | (Scope::Instance, "source"))
        && (scope != Scope::Node || !path.is_empty() || made(l) == made(r))
    {
        let empty = Map::new();
        let b = match base {
            Some(Value::Object(b)) => b,
            _ => &empty,
        };
        let mut out = Map::new();
        let mut kept = false;
        for k in l.keys().chain(r.keys()).collect::<BTreeSet<_>>() {
            let p = if path.is_empty() { k.clone() } else { format!("{path}.{k}") };
            let asked = cx.conflicts.len();
            let v = merge_value(b.get(k), l.get(k), r.get(k), scope, target, &p, cx);
            kept |= cx.conflicts.len() > asked && l.get(k) == v.as_ref();
            if let Some(v) = v {
                out.insert(k.clone(), v);
            }
        }
        if DECLARATIONS.contains(&field) || field == "attributes" {
            let keys = written_order(b, l, r, &out, kept);
            out = keys.into_iter().filter_map(|k| out.remove_entry(k)).collect();
        }
        return Some(Value::Object(out));
    }
    match cx.conflict(scope, target, path, base.cloned(), left.cloned(), right.cloned()) {
        Side::Main => left.cloned(),
        Side::Branch => right.cloned(),
    }
}

fn obj(v: &Value) -> Map<String, Value> {
    v.as_object().cloned().unwrap_or_default()
}

type Entries = Map<String, Value>;

/// One keyed part of the document (its layers, its stylesheets, …) in every version.
#[derive(Default)]
struct Collection {
    base: Entries,
    main: Entries,
    branch: Entries,
    merged: Entries,
    /// A choice even though merging alone would not ask: the other side builds on what one deleted.
    disputed: BTreeSet<String>,
}

impl Collection {
    fn new(key: &str, base: &Value, main: &Value, branch: &Value) -> Collection {
        Collection { base: obj(&base[key]), main: obj(&main[key]), branch: obj(&branch[key]), ..Default::default() }
    }

    fn merge(&mut self, scope: Scope, cx: &mut Ctx<'_>) {
        let ids: BTreeSet<&String> = self.base.keys().chain(self.main.keys()).chain(self.branch.keys()).collect();
        for id in ids {
            let [base, main, branch] = [&self.base, &self.main, &self.branch].map(|side| side.get(id));
            let merged = if self.disputed.contains(id) {
                match cx.conflict(scope, id, "", base.cloned(), main.cloned(), branch.cloned()) {
                    Side::Main => main.cloned(),
                    Side::Branch => branch.cloned(),
                }
            } else if scope == Scope::Node && self.shared(id) && make(&self.main, id) != make(&self.branch, id) {
                // Text, an element and an instance have no part in common but their place.
                let [mut place, content] = [true, false].map(|place| {
                    let [base, main, branch] = [base, main, branch].map(|entry| entry.map(|entry| part(entry, place)));
                    merge_value(base.as_ref(), main.as_ref(), branch.as_ref(), scope, id, "", cx).as_ref().map(obj).unwrap_or_default()
                });
                place.extend(content);
                Some(Value::Object(place))
            } else {
                merge_value(base, main, branch, scope, id, "", cx)
            };
            if let Some(v) = merged {
                self.merged.insert(id.clone(), v);
            }
        }
    }

    fn shared(&self, id: &str) -> bool {
        self.main.contains_key(id) && self.branch.contains_key(id)
    }

    /// The entry as the one side that still has it does, after the other side deleted it.
    fn deleted(&self, id: &str) -> Option<&Value> {
        self.base.get(id)?;
        match (self.main.get(id), self.branch.get(id)) {
            (Some(kept), None) | (None, Some(kept)) => Some(kept),
            _ => None,
        }
    }

    /// Whether one side deleted the layer, or put text in the place of an element or the other way
    /// around, which leaves as little of it.
    fn removed(&self, id: &str) -> bool {
        self.deleted(id).is_some() || self.shared(id) && kind(&self.main, id) != kind(&self.branch, id)
    }

    /// Whether each side made the layer something else, so that what it is, is a choice.
    fn remade(&self, id: &str) -> bool {
        let content = |side: &Entries| side.get(id).map(|node| part(node, false));
        let was = content(&self.base);
        self.shared(id) && make(&self.main, id) != make(&self.branch, id) && content(&self.main) != was && content(&self.branch) != was
    }

    /// Whether one side deleted the entry and the other never changed it. It is nobody's
    /// conflict, so it goes or stays with whatever holds it.
    fn untouched(&self, id: &str) -> bool {
        self.deleted(id).is_some_and(|kept| same("", self.base.get(id), Some(kept)))
    }

    /// Whether the merge kept the entry against a deletion, or a frame against text in its place,
    /// which took out what was in it just the same.
    fn outlived(&self, id: &str) -> bool {
        let framed = || self.shared(id) && kind(&self.main, id) != kind(&self.branch, id) && holds(&self.base, id) && holds(&self.merged, id);
        self.merged.contains_key(id) && (self.deleted(id).is_some() || framed())
    }

    /// Takes `id` from a side where it `fits`, whatever was picked for it, or from the base when
    /// neither side has it any more. A layer that is there stays in its place. Returns whether there
    /// was one.
    fn bring_back(&mut self, id: &str, fits: impl Fn(&Entries, &str) -> bool) -> bool {
        let Some(mut kept) = [&self.main, &self.branch, &self.base].into_iter().find(|side| side.contains_key(id) && fits(side, id)).map(|side| side[id].clone()) else { return false };
        if let Some(there) = self.merged.get(id) {
            for key in PLACE.into_iter().filter(|key| there.get(key).is_some()) {
                kept[key] = there[key].clone();
            }
        }
        self.merged.insert(id.to_owned(), kept);
        true
    }

    /// Takes a deletion back. Returns whether the entry was missing and now is not.
    fn restore(&mut self, id: &str) -> bool {
        if self.merged.contains_key(id) {
            return false;
        }
        let Some(kept) = self.deleted(id).cloned() else { return false };
        self.merged.insert(id.to_owned(), kept);
        true
    }

    /// Leaves what was set in an instance as it was in the base, for one that is there again though
    /// a pick dropped the edits to it.
    fn drop_edits(&mut self, id: &str) {
        let was = self.base.get(id);
        if let Some(record) = self.merged.get_mut(id) {
            for own in ["overrides", "props"] {
                record[own] = was.and_then(|was| was.get(own)).cloned().unwrap_or_else(|| Map::new().into());
            }
        }
    }
}

fn parent<'a>(nodes: &'a Entries, id: &str) -> Option<&'a str> {
    nodes.get(id)?.get("parentId")?.as_str()
}

/// The fields of a layer that say where it is.
const PLACE: [&str; 2] = ["parentId", "order"];

/// Where a layer is, or everything else about it.
fn part(node: &Value, place: bool) -> Value {
    let mut part = obj(node);
    part.retain(|key, _| PLACE.contains(&key.as_str()) == place);
    Value::Object(part)
}

/// The component an instance has at its root, noted on that layer while documents merge. A `Node`
/// has no such field, so the merged document does not either.
const MADE: &str = "component";

/// What a layer is: text, an element, or an instance of a component.
fn made(node: &Entries) -> (Option<&str>, Option<&str>) {
    (node.get("kind").and_then(Value::as_str), node.get(MADE).and_then(Value::as_str))
}

fn make<'a>(nodes: &'a Entries, id: &str) -> Option<(Option<&'a str>, Option<&'a str>)> {
    nodes.get(id)?.as_object().map(made)
}

fn kind<'a>(nodes: &'a Entries, id: &str) -> Option<&'a str> {
    make(nodes, id)?.0
}

/// Whether `id` is there and can hold layers, which text cannot.
fn holds(nodes: &Entries, id: &str) -> bool {
    kind(nodes, id).is_some_and(|kind| kind != "text")
}

/// New names by old ones, for the layers and for the instance records of a document.
pub(crate) type Names = (HashMap<String, String>, HashMap<String, String>);

/// The base and the branch, with every copy under the name it has on Main, and what was renamed for
/// that, in order.
///
/// A copy is known by its instance and the template layer it copies, and an instance by its root and
/// component. Their ids say nothing: a side that deletes a template layer and puts it back under the
/// same id has new copies of it, and compared by id those would be other layers than the ones the
/// other side edited.
fn name_copies_alike<'a>(base: &'a Document, main: &Document, branch: &'a Document) -> ([Cow<'a, Document>; 2], Vec<[Names; 2]>) {
    let (mut named, mut renamed) = ([Cow::Borrowed(base), Cow::Borrowed(branch)], Vec::new());
    // The copies in a nested instance are known by its record, so that takes another round.
    for _ in 0..MAX_NESTING {
        let names = copy_names(&named[0], main, &named[1]);
        if names.iter().all(|(layers, records)| layers.is_empty() && records.is_empty()) {
            break;
        }
        for (doc, names) in named.iter_mut().zip(&names) {
            rename(doc, names);
        }
        renamed.push(names);
    }
    (named, renamed)
}

fn rename(doc: &mut Cow<'_, Document>, (layers, records): &Names) {
    if !layers.is_empty() || !records.is_empty() {
        doc.to_mut().rename_layers(layers, records);
    }
}

/// Links that the merged document is without at first, each with the side it is on.
#[derive(Default)]
struct Links {
    /// It has yet to get these.
    picked: Vec<(Instance, Side)>,
    /// It has those of the other side instead of these.
    lost: Vec<(Instance, Side)>,
    /// Components one side linked an instance to and the other deleted, each a choice of its own.
    disputed: BTreeSet<String>,
    /// Whether a pick says which component an instance is of, and so what else is a choice.
    hinged: bool,
}

/// Links the two sides made of the same layers, each to another component or of more of them than
/// the other. Only one side's can be there, so they are one choice. The layers are plain ones on both
/// sides then.
fn settle_links<'a>(base: &Document, main: &mut Cow<'a, Document>, branch: &mut Cow<'a, Document>, cx: &mut Ctx<'_>) -> Links {
    let compete = |a: &Instance, b: &Instance| (&a.root_id, &a.component_id) != (&b.root_id, &b.component_id) && a.bindings.keys().any(|live| b.bindings.contains_key(live));
    let made = [main.links_since(base), branch.links_since(base)];
    let [mut ours, mut theirs] = [0, 1].map(|at: usize| made[at].iter().filter(|link| made[1 - at].iter().any(|other| compete(link, other))).collect::<Vec<_>>());
    // One whose component the other side deleted goes with that, and leaves the layers to the other.
    let mut undone = [(&mut ours, &*branch), (&mut theirs, &*main)].map(|(links, other)| {
        links.extract_if(.., |link| base.can_link(link, base) && !other.can_link(link, base)).collect::<Vec<_>>()
    });
    let mut settled = Links::default();
    while let Some(first) = ours.pop() {
        // All that are in each other's way, some only through another.
        let mut group = [vec![first], Vec::new()];
        let mut found = 0;
        while found != group[0].len() + group[1].len() {
            found = group[0].len() + group[1].len();
            for (at, rest) in [(1, &mut theirs), (0, &mut ours)] {
                let more: Vec<_> = rest.extract_if(.., |link| group[1 - at].iter().any(|other| compete(link, other))).collect();
                group[at].extend(more);
            }
        }
        if group[1].is_empty() {
            continue;
        }
        group.iter_mut().for_each(|links| links.sort_by_key(|link| &link.id));
        let [main, branch] = group.each_ref().map(|links| if let [link] = links[..] { serde_json::to_value(link) } else { serde_json::to_value(links) }.ok());
        let side = cx.conflict(Scope::Instance, &group[0][0].id, "", None, main, branch);
        for (links, on) in group.iter().zip([Side::Main, Side::Branch]) {
            let to = if on == side { &mut settled.picked } else { &mut settled.lost };
            to.extend(links.iter().map(|link| ((*link).clone(), on)));
        }
        for (undone, links) in undone.iter_mut().zip(group) {
            undone.extend(links);
        }
    }
    for (side, undone) in [main, branch].into_iter().zip(undone) {
        for link in undone {
            side.to_mut().unlink(&link.id);
        }
    }
    settled
}

/// Gives the base, Main and the branch the same links between layers and components.
///
/// Linking makes layers that are there copies of a component's, or an instance one of a component
/// that is the same but for its id (see `relink`). Nothing looks different after it, so it is no
/// edit to set against what the other side did there: that becomes an override on the link, and what
/// an instance held of the old component goes. Compared as they are, linked layers would be ones a
/// side took out of the instances they are in.
///
/// A link is a choice only where the other side took its layers apart, which no component can say.
/// The three then have plain layers there, whatever was picked, so the choices in them are the same
/// ones.
///
/// An instance that a side linked to another component is one of that on all three. Which one is up
/// to `pick`, by the id of the conflict, where each side has another or the other side deleted it:
/// without that component the instance is what it was before the link.
fn link_alike<'a>(base: &mut Cow<'a, Document>, main: &mut Cow<'a, Document>, branch: &mut Cow<'a, Document>, pick: impl Fn(&str) -> Side, cx: &mut Ctx<'_>) -> Result<Links, String> {
    let mut settled = settle_links(base, main, branch, cx);
    for on in [Side::Main, Side::Branch] {
        let (side, other) = if on == Side::Main { (&mut *main, &mut *branch) } else { (&mut *branch, &mut *main) };
        // A side that undid a link gave the copies back to the instances around it.
        for link in base.links_since(side) {
            let given_back = |(outer, root): &(String, String)| {
                let held = side.instances.get(outer).map(|outer| &outer.bindings);
                base.instance_rooted_at(root).is_some_and(|copy| copy.bindings.keys().any(|live| live != root && held.is_some_and(|held| held.contains_key(live))))
            };
            if base.copies_around(&link.root_id).iter().any(given_back) {
                base.to_mut().unlink(&link.id);
                other.to_mut().unlink(&link.id);
            }
        }
        // One in a template links the copies of its layers too, so it comes before one of those that a
        // side took out of its instance.
        let mut links = side.links_since(base);
        links.sort_by_key(|link| !link.populated);
        for link in links {
            // Where the other side has no such layer any more, or an instance there, that is its edit.
            let there = other.nodes.contains_key(&link.root_id) && other.instance_rooted_at(&link.root_id).is_none();
            let copied = base.instances.contains_key(&link.id);
            if copied && !there {
                continue;
            }
            // Its component lost what the other layers copied, so they were deleted here, link or not.
            // Or it is a copy in an instance that was detached, and was no layer of its own before.
            let single = !copied && (base.is_bound(&link.root_id) || !link.bindings.keys().any(|live| *live != link.root_id && base.nodes.contains_key(live)));
            let kept = base.looks_linked(&link, base);
            if kept.is_none() && !single && !copied {
                continue;
            }
            let looks = there.then(|| other.looks_linked(&link, base)).flatten();
            // In an instance the layers are what its template says, but for the root.
            let apart = there && if single && other.is_bound(&link.root_id) { !other.looks_like(&link.root_id, base) } else { looks.is_none() };
            if there && (apart || !single) && base.can_link(&link, base) && !other.can_link(&link, base) {
                side.to_mut().unlink(&link.id);
                continue;
            }
            if apart || single {
                side.to_mut().unlink(&link.id);
                let mut records = [serde_json::to_value(&link).ok(), None];
                if on == Side::Branch { records.reverse(); }
                let [main, branch] = records;
                if !apart || cx.conflict(Scope::Instance, &link.id, "", None, main, branch) == on {
                    settled.picked.push((link, on));
                }
                continue;
            }
            if let Some(looks) = looks {
                other.to_mut().link_like(&link, side, looks);
                other.to_mut().drop_copies_of(&link, base, Some(base));
            }
            if let Some(kept) = kept {
                base.to_mut().link_like(&link, side, kept);
            }
        }
    }
    for id in main.instances.keys().filter(|id| base.instances.contains_key(*id) && branch.instances.contains_key(*id)).cloned().collect::<Vec<_>>() {
        let versions = [&*base, &*main, &*branch];
        let [Some(was), Some(on_main), Some(on_branch)] = versions.map(|doc| doc.instances.get(&id)) else { continue };
        // An instance can be another one under the same id, with other layers.
        if on_main.root_id != was.root_id || on_branch.root_id != was.root_id {
            continue;
        }
        let like = match [on_main, on_branch].map(|like| (like.component_id != was.component_id).then_some(like)) {
            [None, None] => continue,
            [Some(main), Some(branch)] if main.component_id != branch.component_id => {
                let [was, on_main, on_branch] = [was, main, branch].map(|inst| Some(inst.component_id.as_str().into()));
                cx.conflict(Scope::Instance, &id, RELINKED, was, on_main, on_branch);
                settled.hinged = true;
                if pick(&conflict_id(Scope::Instance, &id, RELINKED)) == Side::Main { main } else { branch }
            }
            [on_main, on_branch] => {
                let (like, on, other) = if let Some(like) = on_main { (like, Side::Main, versions[2]) } else { (on_branch.unwrap_or(was), Side::Branch, versions[1]) };
                let component = &like.component_id;
                if base.components.contains_key(component) && !other.components.contains_key(component) {
                    settled.hinged = true;
                    settled.disputed.insert(component.clone());
                    if pick(&conflict_id(Scope::Component, component, "")) == on { like } else { was }
                } else { like }
            }
        }.clone();
        let (from, bindings) = (base.clone(), base.relinked_bindings(&like));
        let sides = [main.clone(), branch.clone()];
        for (doc, on) in [(&mut *base, None), (&mut *main, Some(Side::Main)), (&mut *branch, Some(Side::Branch))] {
            if doc.instances.get(&id).is_some_and(|inst| inst.component_id != like.component_id) {
                doc.to_mut().relink_like(&id, &like.component_id, &bindings, &from, |live, key, value| {
                    let Some(side) = on else { return false };
                    let other = if side == Side::Main { &sides[1] } else { &sides[0] };
                    let other_overrides = other.instances.get(&id).and_then(|inst| inst.overrides.get(live)).is_some_and(|look| match look {
                        crate::Override::Attributes { properties, .. } | crate::Override::CustomProperties { properties } => properties.contains_key(key),
                        _ => false,
                    });
                    if other_overrides {
                        return true;
                    }
                    // Without the override the instance looks like its old template does after the merge,
                    // and either side can have changed that.
                    let template_changed = bindings.get(live).is_some_and(|model| sides.iter().any(|doc| {
                        matches!(doc.nodes.get(model), Some(crate::Node::Element(el)) if el.styles.get(key).map(String::as_str) != value)
                    }));
                    if !template_changed {
                        return false;
                    }
                    let path = format!("overrides.{live}.properties.{key}");
                    let val = value.map(Value::from).unwrap_or(Value::Null);
                    let (on_main, on_branch) = if side == Side::Main { (Some(val), None) } else { (None, Some(val)) };
                    cx.conflict(Scope::Instance, &id, &path, None, on_main, on_branch);
                    settled.hinged = true;
                    pick(&conflict_id(Scope::Instance, &id, &path)) == side
                })?;
            }
        }
    }
    Ok(settled)
}

/// Main and the branch, with names of their own for the copies that took the place of others, and the
/// ids that those have by these names.
///
/// A copy is named after its instance and its template layer, and a nested instance after its root. So
/// what a side put in the place of a template layer has copies with the ids of the ones that were
/// there, and compared by id those would be the same layers and instances with something set on them.
/// Text and an element are not, nor are instances of two components: the engine links none that is in a
/// template or in another instance to a second one (see `relinked`). Plain layers there it does link, and
/// what each side linked them to is for `settle_links`.
pub(crate) fn name_replaced_apart<'a>(base: &Document, main: &'a Document, branch: &'a Document) -> ([Cow<'a, Document>; 2], Names) {
    let docs = [base, main, branch];
    let rooted = docs.map(|doc| doc.instances.values().map(|inst| (inst.root_id.as_str(), inst)).collect::<HashMap<_, _>>());
    let (mut names, mut ids) = (<[Names; 2]>::default(), Names::default());
    for id in main.instances.keys().chain(branch.instances.keys()).collect::<BTreeSet<_>>() {
        let records = docs.map(|doc| doc.instances.get(id));
        let within = |at: usize, root: &str| docs[at].template_owner(root).is_some()
            || docs[at].instances.values().any(|outer| outer.root_id != root && outer.bindings.contains_key(root));
        let [on_main, on_branch] = names_apart(
            |was, is| records[was].zip(records[is]).is_some_and(|(a, b)| {
                a.root_id == b.root_id && a.component_id != b.component_id && within(was, &a.root_id) && within(is, &b.root_id)
            }),
            || {
                let name = crate::components::free(id.clone(), |id| ids.1.contains_key(id) || docs.iter().any(|doc| doc.instances.contains_key(id)));
                ids.1.insert(name.clone(), id.clone());
                name
            },
        );
        for (names, name) in names.iter_mut().zip([on_main, on_branch]) {
            names.1.extend(name.map(|name| (id.clone(), name)));
        }
        // Each side can put a new instance under the same id, and then it is one, with the same copies.
        if records[0].is_none() {
            continue;
        }
        let copy = |at: usize, live: &str| records[at].filter(|inst| inst.root_id != live && inst.bindings.contains_key(live)).and_then(|_| docs[at].nodes.get(live));
        for live in records[1..].iter().flatten().flat_map(|inst| inst.bindings.keys()).collect::<BTreeSet<_>>() {
            // As in `links_since`, by the instance that the template has there or by the layers in this one.
            let linked = |at: usize, inst: &Instance| at != 0 && (inst.bindings.keys().any(|part| part != live && base.nodes.contains_key(part))
                || records[at].and_then(|outer| rooted[at].get(outer.bindings.get(live)?.as_str())).is_some_and(|model| model.populated));
            // The code of a component refers to the layers in its template by name.
            let coded = |at: usize| docs[at].template_owner(live).is_some_and(|owner| docs[at].components[&owner].program.is_some());
            let [on_main, on_branch] = names_apart(
                |was, is| copy(was, live).zip(copy(is, live)).is_some_and(|(a, b)| {
                    let remade = rooted[was].get(live.as_str()).zip(rooted[is].get(live.as_str()))
                        .is_some_and(|(a, b)| a.component_id != b.component_id && !(linked(was, a) && linked(is, b)));
                    (std::mem::discriminant(a) != std::mem::discriminant(b) || remade) && !coded(was) && !coded(is)
                }),
                || {
                    let name = crate::components::free(live.clone(), |id| ids.0.contains_key(id) || docs.iter().any(|doc| doc.nodes.contains_key(id)));
                    ids.0.insert(name.clone(), live.clone());
                    name
                },
            );
            for (names, name) in names.iter_mut().zip([on_main, on_branch]) {
                names.0.extend(name.map(|name| (live.clone(), name)));
            }
        }
    }
    let mut named = [main, branch].map(Cow::Borrowed);
    for (doc, names) in named.iter_mut().zip(&names) {
        rename(doc, names);
    }
    (named, ids)
}

/// Gives what `name_replaced_apart` named the id that its side has it under, unless something else
/// has that: what it took the place of, or what the other side put there.
pub(crate) fn name_replaced_back(document: &mut Document, (layers, records): &Names) {
    let back = |names: &HashMap<String, String>, there: &dyn Fn(&str) -> bool| {
        let (mut back, mut taken) = (HashMap::new(), HashSet::new());
        for (name, id) in names.iter().collect::<BTreeMap<_, _>>() {
            if there(name) && !there(id) && taken.insert(id) {
                back.insert(name.clone(), id.clone());
            }
        }
        back
    };
    let names = (back(layers, &|id| document.nodes.contains_key(id)), back(records, &|id| document.instances.contains_key(id)));
    if !names.0.is_empty() || !names.1.is_empty() {
        document.rename_layers(&names.0, &names.1);
    }
}

/// The names for what Main and the branch have under one id, by whether it `replaced` what another
/// version has under that: the base is 0, Main 1 and the branch 2. The first of them to have it keeps
/// the id, and what both sides put there is one thing.
fn names_apart(replaced: impl Fn(usize, usize) -> bool, mut name: impl FnMut() -> String) -> [Option<String>; 2] {
    let on_main = replaced(0, 1).then(&mut name);
    let on_branch = match replaced(0, 2) {
        true => on_main.clone().filter(|_| !replaced(1, 2)).or_else(|| Some(name())),
        false => (on_main.is_none() && replaced(1, 2)).then(name),
    };
    [on_main, on_branch]
}

/// The new names `name_copies_alike` gives, for the base and for the branch.
fn copy_names(base: &Document, main: &Document, branch: &Document) -> [Names; 2] {
    let docs = [base, main, branch];
    let mut names = <[Names; 2]>::default();
    let mut taken = [(); 2].map(|()| HashSet::new());
    let [was, on_main, on_branch] = docs.map(|doc| doc.instances.values().map(|inst| (inst.root_id.as_str(), inst)).collect::<HashMap<_, _>>());
    // One side can have linked the instance to another component, which leaves it the record it had.
    let alike = |root: &str, own: &Instance, other: &Instance| own.component_id == other.component_id
        || was.get(root).is_some_and(|was| [(own, other), (other, own)].iter().any(|(linked, like)| linked.id == was.id && like.component_id == was.component_id));
    for (at, doc, instances) in [(0, base, &was), (1, branch, &on_branch)] {
        for (root, own) in instances {
            let Some(other) = on_main.get(root).or(on_branch.get(root)).filter(|other| alike(root, own, other)) else { continue };
            if own.id != other.id && !doc.instances.contains_key(&other.id) {
                names[at].1.insert(own.id.clone(), other.id.clone());
            }
        }
    }
    for id in base.instances.keys().chain(branch.instances.keys()).collect::<BTreeSet<_>>() {
        let records = docs.map(|doc| doc.instances.get(id));
        let mut bindings = records.iter().flatten().map(|inst| &inst.bindings);
        let first = bindings.next();
        if bindings.all(|other| Some(other) == first) {
            continue;
        }
        let copies = records.map(|inst| -> HashMap<&String, &String> {
            inst.iter().flat_map(|inst| inst.bindings.iter().filter(|(live, _)| **live != inst.root_id)).map(|(live, template)| (template, live)).collect()
        });
        for template in copies.iter().flat_map(HashMap::keys).collect::<BTreeSet<_>>() {
            let [was, on_main, on_branch] = [0, 1, 2].map(|at: usize| copies[at].get(*template).copied());
            // One in a slot or a detached instance is no copy there, but has the name it had as one.
            let free = |at: usize| was.filter(|was| docs[at].nodes.contains_key(was) && records[at].is_none_or(|inst| !inst.bindings.contains_key(*was)));
            let named = [on_main, free(1)].map(|name| (main, name)).into_iter().chain([(branch, on_branch), (base, was)]);
            let Some((from, name)) = named.into_iter().find_map(|(from, name)| Some((from, name?))) else { continue };
            for (at, doc, copy) in [(0, base, was), (1, branch, on_branch.or(free(2)))] {
                let Some(copy) = copy.filter(|copy| *copy != name) else { continue };
                let nested = (doc.instance_rooted_at(copy), from.instance_rooted_at(name));
                let alike = std::mem::discriminant(&doc.nodes[copy]) == std::mem::discriminant(&from.nodes[name])
                    && !matches!(nested, (Some(own), Some(other)) if own.component_id != other.component_id);
                // The code of a component refers to the layers in its template by name.
                let coded = || doc.template_owner(copy).is_some_and(|owner| doc.components[&owner].program.is_some());
                if !alike || coded() || !taken[at].insert(name) {
                    continue;
                }
                names[at].0.insert(copy.clone(), name.clone());
            }
        }
    }
    // A layer that has one of the new names itself gets the one that is free then.
    for (doc, (layers, _)) in [base, branch].into_iter().zip(&mut names) {
        let old: HashMap<String, String> = layers.iter().map(|(old, new)| (new.clone(), old.clone())).collect();
        for name in old.keys().filter(|name| doc.nodes.contains_key(name)) {
            if !layers.contains_key(name) {
                let free = std::iter::successors(Some(name), |name| old.get(*name)).last().unwrap_or(name);
                layers.insert(name.clone(), free.clone());
            }
        }
    }
    names
}

/// What the instances copy from their components.
///
/// The engine gives a template layer one copy in every instance and keeps the copy's place and
/// content to the template's, so a copy is never a choice of its own. It merges as a plain child of
/// its instance's root, and `Document::follow_templates` puts it back where its template layer went.
///
/// A new slot hands the copies in it to each instance. Which slots there are is a choice, so such a
/// layer stays a copy here: what a side made of it is an override, and the slots the merge ends up
/// with decide whether the instance owns it.
#[derive(Default)]
struct Copies {
    /// Instance → live layer → the template layer it copies.
    instances: BTreeMap<String, BTreeMap<String, String>>,
    /// Live layer → the template layers it cannot be there without. The root of a nested instance
    /// has two: its placeholder in the outer template and the root of its own.
    templates: HashMap<String, Vec<String>>,
    /// Copy → the root of its instance. A root is not here: it sits wherever it was put.
    roots: HashMap<String, String>,
    /// Copies a side has in a slot, and there in a place its template does not give them → their
    /// instance.
    slotted: BTreeMap<String, String>,
    /// Layers that one side only has in a place of their own, where the other has a copy, and that
    /// side.
    moved: BTreeMap<String, Side>,
    /// What a side made of those: its place in the versions, the instance, the layer, the override.
    looks: Vec<(usize, String, String, Override)>,
    /// Root layer → component → its instance, in any version. A side can put an instance of another
    /// component where one was.
    rooted: HashMap<String, BTreeMap<String, String>>,
    /// Root layer of a nested instance → the root of the template's one and of the instance around it.
    nested: HashMap<String, (String, String)>,
}

impl Copies {
    fn of(base: &Document, main: &Document, branch: &Document) -> Copies {
        let versions = [base, main, branch];
        let mut copies = Copies::default();
        let mut roots: BTreeMap<&str, &str> = BTreeMap::new();
        for inst in versions.iter().flat_map(|doc| doc.instances.values()) {
            roots.insert(&inst.id, &inst.root_id);
            copies.rooted.entry(inst.root_id.clone()).or_default().insert(inst.component_id.clone(), inst.id.clone());
            let known = base.instances.get(&inst.id).map(|was| &was.bindings);
            let bindings = copies.instances.entry(inst.id.clone()).or_default();
            for (live, template) in &inst.bindings {
                if !bindings.contains_key(live) || known.is_some_and(|known| known.get(live) != Some(template)) {
                    bindings.insert(live.clone(), template.clone());
                }
            }
        }
        for (id, bindings) in &copies.instances {
            let nested = bindings.iter().filter(|(live, _)| live.as_str() != roots[id.as_str()] && copies.rooted.contains_key(*live));
            copies.nested.extend(nested.map(|(live, template)| (live.clone(), (template.clone(), roots[id.as_str()].to_owned()))));
        }
        let Copies { instances, templates, roots: placed, slotted, moved, looks, .. } = &mut copies;
        for (id, bindings) in instances {
            let all = bindings.clone();
            bindings.retain(|live, template| {
                let binds = |doc: &Document| doc.instances.get(id).is_some_and(|inst| inst.bindings.contains_key(live));
                let has = |doc: &Document| doc.nodes.contains_key(live);
                let free = |doc: &Document| has(doc) && doc.instances.contains_key(id) && !binds(doc);
                if !versions.into_iter().any(free) {
                    return true;
                }
                // The sides that have it somewhere its template does not put it, if it is a copy.
                let put = (|| {
                    // One whose template layer is gone, or a nested instance that a side took apart, has
                    // nothing to go back to. Nor has one that is text on a side and an element on another.
                    let kinds: HashSet<_> = versions.into_iter().filter_map(|doc| doc.nodes.get(live)).map(std::mem::discriminant).collect();
                    let parts = versions.into_iter().filter_map(|doc| doc.instance_rooted_at(live)).flat_map(|inst| inst.bindings.keys()).filter(|part| *part != live);
                    let apart = |doc: &Document| doc.instance_rooted_at(live).is_none() && parts.clone().any(|part| doc.nodes.contains_key(part));
                    let whole = |doc: &Document| doc.instances.contains_key(id) && !apart(doc);
                    if !whole(main) || !whole(branch) || kinds.len() > 1 {
                        return None;
                    }
                    let was = base.instances.get(id).and_then(|inst| inst.overrides.get(live));
                    let made = (versions.into_iter().enumerate().filter(|(_, doc)| free(doc)))
                        .map(|(version, doc)| Some((version, doc.look_as_override(id, &all, live, was)?)))
                        .collect::<Option<Vec<_>>>()?;
                    let place = |doc: &Document, id: &str| doc.nodes.get(id).map(|node| (node.parent_id().map(str::to_owned), node.order()));
                    let own = |doc: &Document| free(doc) && place(doc, live).map(|(frame, order)| (frame.and_then(|frame| all.get(&frame).cloned()), order)) != place(doc, template);
                    let put = [main, branch].map(own);
                    // What a side made of it is an edit to set against the other side's deletion.
                    if !(has(main) && has(branch)) && (put.contains(&true) || made.iter().any(|(_, look)| look.is_some())) {
                        return None;
                    }
                    looks.extend(made.into_iter().filter_map(|(version, look)| Some((version, id.clone(), live.clone(), look?))));
                    Some(put)
                })();
                if put.is_some_and(|put| put.contains(&true)) {
                    slotted.insert(live.clone(), id.clone());
                }
                // One that is no copy any more is a side's own wherever it is.
                match put.unwrap_or([free(main) && binds(branch), binds(main) && free(branch)]) {
                    [true, false] => { moved.insert(live.clone(), Side::Main); }
                    [false, true] => { moved.insert(live.clone(), Side::Branch); }
                    _ => {}
                }
                put.is_some()
            });
            for (live, template) in bindings {
                // The layers of an instance one side detached are layers of their own from there
                // on, unless its record stays.
                let apart = |doc: &Document| doc.nodes.contains_key(live) && !doc.instances.contains_key(id);
                if versions.into_iter().any(apart) {
                    let copied = |doc: &Document| live != roots[id.as_str()] && doc.instances.get(id).is_some_and(|inst| inst.bindings.contains_key(live));
                    match [apart(main) && copied(branch), copied(main) && apart(branch)] {
                        [true, _] => { moved.insert(live.clone(), Side::Main); }
                        [_, true] => { moved.insert(live.clone(), Side::Branch); }
                        _ => {}
                    }
                    continue;
                }
                templates.entry(live.clone()).or_default().push(template.clone());
                if live != roots[id.as_str()] {
                    placed.insert(live.clone(), roots[id.as_str()].to_owned());
                }
            }
        }
        copies
    }

    /// Takes what the templates decide out of the three versions, so it cannot conflict.
    fn set_aside(&self, mut versions: [&mut Value; 3]) {
        for doc in &mut versions {
            for record in obj(&doc["instances"]).values() {
                if let Some(node) = record["rootId"].as_str().and_then(|root| doc["nodes"].get_mut(root)) {
                    node[MADE] = record["componentId"].clone();
                }
            }
        }
        for id in self.templates.keys().chain(self.rooted.keys()).collect::<BTreeSet<_>>() {
            // What an instance shows at its root is its component's and its record's to say.
            let linked = self.templates.contains_key(id);
            let mut contents: Vec<Value> = Vec::new();
            for node in versions.iter_mut().filter_map(|doc| doc["nodes"].get_mut(id)).filter(|node| linked || node.get(MADE).is_some()) {
                let (parent, order) = match self.placed(id) {
                    Some(root) => (Value::from(root), contents.first().unwrap_or(node)["order"].clone()),
                    None => (node["parentId"].take(), node["order"].take()),
                };
                let like = |content: &&Value| content.as_object().map(made) == node.as_object().map(made);
                match contents.iter().find(like) {
                    Some(content) => *node = content.clone(),
                    None => contents.push(node.clone()),
                }
                node["parentId"] = parent;
                node["order"] = order;
            }
            // Nor is it a choice what a copy is, or whether it is there, when its template layer
            // became something else.
            if !linked {
                continue;
            }
            let [base, main, branch] = &mut versions;
            let is = match [&*base, &*main, &*branch].map(|side| side["nodes"].get(id)) {
                [Some(was), Some(is), None] | [Some(was), None, Some(is)] => {
                    let mut is = is.clone();
                    // Where an instance is, unless it is in another, is its own: that a side moved it is
                    // an edit to set against the deletion.
                    if self.rooted.contains_key(id) && !self.nested.contains_key(id) {
                        for (key, at) in PLACE.into_iter().filter_map(|key| Some((key, was.get(key)?))) {
                            is[key] = at.clone();
                        }
                    }
                    is
                }
                [was, Some(main), Some(is)] => {
                    let content = |node: &Value| part(node, false);
                    let (mut is, main) = (content(is), content(main));
                    if is == main || was.map(content).is_some_and(|was| was == is || was == main) {
                        continue;
                    }
                    for (key, at) in PLACE.into_iter().filter_map(|key| Some((key, was?.get(key)?))) {
                        is[key] = at.clone();
                    }
                    is
                }
                _ => continue,
            };
            base["nodes"][id] = is;
        }
        // The template moves a copy without anyone choosing a place for it, so that is no move to
        // set against one a side did make.
        let [base, main, branch] = &mut versions;
        for (id, side) in &self.moved {
            let other = if *side == Side::Main { &*branch } else { &*main };
            let (Some(node), Some(from)) = (base["nodes"].get_mut(id), other["nodes"].get(id)) else { continue };
            node["parentId"] = from["parentId"].clone();
            node["order"] = from["order"].clone();
        }
        for record in versions.iter_mut().filter_map(|doc| doc["instances"].as_object_mut()).flat_map(|records| records.values_mut()) {
            let bindings = record.as_object_mut().and_then(|record| record.remove("bindings")).unwrap_or_default();
            // Deleting a template layer leaves an override on its copy behind in the record.
            if let Some(overrides) = record["overrides"].as_object_mut() {
                overrides.retain(|live, _| bindings.get(live).is_some());
            }
        }
        for (version, id, live, look) in &self.looks {
            versions[*version]["instances"][id]["overrides"][live] = serde_json::to_value(look).unwrap_or_default();
        }
    }

    /// The root to put `live` under while its template layer decides where it goes.
    fn placed(&self, live: &str) -> Option<&str> {
        self.roots.get(live).filter(|_| !self.slotted.contains_key(live)).map(String::as_str)
    }

    /// The instance rooted at `root` and the ones it is nested in, by root, out to the canvas or to
    /// where one of `sides` took it out of the next.
    fn nesting<'a>(&'a self, root: &'a str, sides: &[&Entries]) -> Vec<&'a str> {
        let within = |nodes: &Entries, id: &str, outer: &str| !nodes.contains_key(id) || std::iter::successors(Some(id), |at| parent(nodes, at)).any(|at| at == outer);
        std::iter::successors(Some(root), |root| {
            let (_, outer) = self.nested.get(*root)?;
            sides.iter().all(|nodes| within(nodes, root, outer)).then_some(outer.as_str())
        }).collect()
    }

    fn templates(&self, live: &str) -> &[String] {
        self.templates.get(live).map_or(&[], Vec::as_slice)
    }
}

/// Whether the side that has `id` put it in a frame the other side deleted, directly or in new
/// layers there. A slot of a new instance goes with the frame it is in or with the slot in the
/// template.
fn stranded(nodes: &Collection, copies: &Copies, id: &str, on: Side) -> bool {
    let (side, other) = match on {
        Side::Main => (&nodes.main, &nodes.branch),
        Side::Branch => (&nodes.branch, &nodes.main),
    };
    let mut seen = HashSet::new();
    let mut next = Vec::from_iter(parent(side, id));
    while let Some(at) = next.pop() {
        if nodes.base.contains_key(at) || other.contains_key(at) {
            if !holds(other, at) {
                return true;
            }
        } else if seen.insert(at) {
            next.extend(parent(side, at));
            next.extend(copies.templates(at).iter().map(String::as_str));
        }
    }
    false
}

/// The slots of every component, taking `pick` where the two sides define different ones.
fn slots(components: &Collection, pick: Side) -> HashSet<&str> {
    let ids: BTreeSet<&String> = components.main.keys().chain(components.branch.keys()).collect();
    ids.into_iter()
        .filter_map(|id| {
            let [base, main, branch] = [&components.base, &components.main, &components.branch].map(|side| side.get(id).and_then(|component| component.get("props")));
            if main == branch || base == branch || (base != main && pick == Side::Main) { main } else { branch }
        })
        .flat_map(slot_targets)
        .collect()
}

fn slot_targets(props: &Value) -> impl Iterator<Item = &str> {
    props.as_array().into_iter().flatten().filter(|prop| prop["kind"] == "slot").filter_map(|prop| prop["target"].as_str())
}

/// The frames the merge can leave `id` in: either side's when its place is `contested`, and else
/// the merged one twice. `None` is the canvas.
fn frames<'a>(nodes: &'a Collection, contested: bool, id: &str) -> [Option<&'a str>; 2] {
    let [base, main, branch] = [&nodes.base, &nodes.main, &nodes.branch].map(|side| parent(side, id));
    let merged = match nodes.shared(id) {
        true if contested => return [main, branch],
        true if nodes.base.contains_key(id) && main == base => branch,
        true => main,
        false => main.or(branch),
    };
    [merged; 2]
}

/// `binds`, for any pick between the sides' places of the layers in `contested`.
fn can_bind(nodes: &Collection, contested: &HashSet<&str>, slots: &HashSet<&str>, id: &str) -> bool {
    let mut seen = HashSet::from([id]);
    let mut next = vec![id];
    while let Some(at) = next.pop() {
        for frame in frames(nodes, contested.contains(at), at) {
            let Some(frame) = frame else { return true };
            if !slots.contains(frame) && seen.insert(frame) {
                next.push(frame);
            }
        }
    }
    false
}

/// Whether instances have a copy of the template layer `id`, rather than content of their own.
fn binds(nodes: &Entries, slots: &HashSet<&str>, id: &str) -> bool {
    !std::iter::successors(parent(nodes, id), |at| parent(nodes, at)).any(|at| slots.contains(at))
}

/// Whether someone set anything in the instance `record`, which was `base` before.
fn edited(base: Option<&Value>, record: &Value) -> bool {
    ["overrides", "props"].iter().any(|own| {
        let [was, is] = [base, Some(record)].map(|record| record.and_then(|record| record.get(own)?.as_object()).filter(|own| !own.is_empty()));
        was != is
    })
}

/// Settles what one side did with instances whose component the other side took something out of,
/// and returns the copies a pick keeps against that, with the side they are on.
///
/// An override would go with the layer it is on, and an edited nested instance with its place in
/// the outer template, so each is a choice. So is deleting a component the other side put a new
/// instance of on the canvas. A new instance in a frame the other side deleted still follows it out.
///
/// What is a choice cannot hang on another pick, so this reads `nodes` before `settle_places` writes
/// any into them, and has every choice before it writes the picks.
fn settle_instances(instances: &mut Collection, components: &mut Collection, nodes: &Collection, contested: &[Vec<String>], copies: &Copies, cx: &mut Ctx<'_>) -> Vec<(String, Side)> {
    let mut kept = Vec::new();
    // The template layers that are an instance on one side and a plain layer on the other. One that
    // is in a slot whatever is picked has no copies to keep in step.
    let picks = [Side::Main, Side::Branch].map(|pick| slots(components, pick));
    let contested: HashSet<&str> = contested.iter().flatten().map(String::as_str).collect();
    let replaced: HashSet<&str> = (copies.rooted.iter())
        .filter(|(root, made)| nodes.shared(root) && made.values().any(|id| instances.deleted(id).is_some()))
        .filter(|(root, _)| picks.iter().any(|slots| can_bind(nodes, &contested, slots, root)))
        .map(|(root, _)| root.as_str())
        .collect();
    let (mut disputed, mut looks) = (Vec::new(), Vec::new());
    for (id, bindings) in &copies.instances {
        let on = match (instances.base.contains_key(id), instances.main.contains_key(id), instances.branch.contains_key(id)) {
            (_, true, true) => None,
            (false, true, false) => Some(Side::Main),
            (false, false, true) => Some(Side::Branch),
            // One side deleted the instance, and the record is compared whole.
            _ => continue,
        };
        let records = [&instances.main, &instances.branch].map(|side| side.get(id));
        let edited = records.into_iter().flatten().any(|record| edited(instances.base.get(id), record));
        let Some(root) = records.into_iter().flatten().find_map(|record| record["rootId"].as_str()) else { continue };
        // The choice about the layer is also one about what is set in it, and so is the one about an
        // instance with edits that this one took the place of.
        let instead = || copies.rooted[root].values().any(|was| was != id && instances.deleted(was).is_some() && !instances.untouched(was));
        if nodes.remade(root) || on.is_some() && instead() {
            continue;
        }
        let nested = copies.nesting(root, &[&nodes.main, &nodes.branch]);
        let (outer, inner) = (nested[nested.len() - 1], &nested[..nested.len() - 1]);
        let mut places = inner.iter().filter_map(|root| copies.nested.get(*root)).map(|(template, _)| template.as_str());
        // Even in a frame the other side deleted: another pick can bring that back, and then it is
        // these edits or what the plain layer has.
        if edited && places.clone().any(|template| replaced.contains(template)) {
            disputed.push(id.clone());
            continue;
        }
        if let Some(on) = on {
            if !nodes.shared(outer) && (nodes.base.contains_key(outer) || stranded(nodes, copies, outer, on)) {
                continue;
            }
            let used = if on == Side::Main { &instances.main } else { &instances.branch };
            let mut made = copies.rooted.get(outer).into_iter().flat_map(BTreeMap::values).filter(|id| used.contains_key(*id));
            if made.any(|id| copies.instances[id].get(outer).is_some_and(|template| nodes.removed(template))) {
                if root == outer {
                    components.disputed.extend(used[id]["componentId"].as_str().map(str::to_owned));
                }
                continue;
            }
            if places.clone().any(|template| !nodes.base.contains_key(template) && stranded(nodes, copies, template, on)) {
                continue;
            }
        }
        if places.any(|template| replaced.contains(template) || (on.is_some() && nodes.removed(template))) {
            if edited {
                disputed.push(id.clone());
            }
            continue;
        }
        for (live, template) in bindings {
            // A new instance never had the layer, so its template says whether a side removed it.
            let removed = nodes.removed(if instances.base.contains_key(id) { live } else { template });
            // What a side set on the root of an instance it put there is in the record of that, which
            // is a choice as a whole where the other side removed the layer.
            let own = copies.rooted.get(live).into_iter().flat_map(BTreeMap::values).find(|own| {
                !removed && *own != id && !instances.base.contains_key(*own) && [&instances.main, &instances.branch].iter().any(|side| override_on(side, own, live).is_some())
            });
            if !removed && own.is_none() {
                continue;
            }
            let look = |side| override_on(side, id, live).or_else(|| override_on(side, own?, live)).cloned();
            let [base, main, branch] = [&instances.base, &instances.main, &instances.branch].map(look);
            let changed = main.as_ref().or(branch.as_ref());
            if changed.is_none() || changed == base.as_ref() || !removed && (main == branch || main == base || branch == base) {
                continue;
            }
            looks.push((id, live, template, own, [base, main, branch]));
        }
    }
    // The root of a nested instance is in the record of that and in the one around it.
    let outer: HashSet<(&String, &String)> = looks.iter().filter_map(|(_, live, _, own, _)| Some(((*own)?, *live))).collect();
    for (id, live, template, own, [base, main, branch]) in looks {
        if outer.contains(&(id, live)) {
            continue;
        }
        let side = cx.conflict(Scope::Instance, id, &format!("overrides.{live}"), base, main.clone(), branch.clone());
        let pick = if side == Side::Main { main } else { branch };
        // The pick is written into both sides, as in `settle_places`.
        for side in [&mut instances.main, &mut instances.branch] {
            if let Some(overrides) = own.and_then(|own| side.get_mut(own)?["overrides"].as_object_mut()) {
                overrides.remove(live);
            }
            let Some(overrides) = side.get_mut(id).and_then(|record| record["overrides"].as_object_mut()) else { continue };
            match &pick {
                Some(value) => overrides.insert(live.clone(), value.clone()),
                None => overrides.remove(live),
            };
        }
        if pick.is_some() {
            kept.extend([live, template].map(|layer| (layer.clone(), side)));
        }
    }
    instances.disputed.extend(disputed);
    kept
}

fn override_on<'a>(records: &'a Entries, id: &str, live: &str) -> Option<&'a Value> {
    records.get(id)?.get("overrides")?.get(live)
}

/// Two moves, or a move and a deletion, can each be fine alone and leave a layer hanging off
/// nothing together: one side moves it into a frame the other deleted, or each side moves one of
/// two layers into the other. Such a layer takes one side's place whole. The pick is written into
/// both sides, so the field merge that follows agrees on it.
fn settle_places(nodes: &mut Collection, contested: &[Vec<String>], cx: &mut Ctx<'_>) {
    for group in contested {
        let place = |side: &Entries, id: &String| side.get(id).and_then(|node| node.get("parentId")).cloned();
        let places = |side: &Entries| match group.as_slice() {
            [id] => place(side, id),
            ids => Some(ids.iter().filter_map(|id| Some((id.clone(), place(side, id)?))).collect()),
        };
        let pick = cx.conflict(Scope::Node, &group[0], "parentId", places(&nodes.base), places(&nodes.main), places(&nodes.branch));
        for id in group {
            let (Some(main), Some(branch)) = (nodes.main.get_mut(id), nodes.branch.get_mut(id)) else { continue };
            let (from, into) = match pick {
                Side::Main => (main, branch),
                Side::Branch => (branch, main),
            };
            into["parentId"] = from["parentId"].clone();
            // `order` only means something among the siblings there. Two new orders are a
            // conflict of their own.
            let was = nodes.base.get(id).map(|node| &node["order"]);
            if was == Some(&from["order"]) || was == Some(&into["order"]) {
                into["order"] = from["order"].clone();
            }
        }
    }
}

/// The text that one side put where the other left a frame as it was. That takes the frame out, and
/// merging alone does not ask.
fn words_over_frames(nodes: &Collection, copies: &Copies) -> BTreeSet<String> {
    let over = |id: &&String| nodes.shared(id) && holds(&nodes.base, id) && kind(&nodes.main, id) != kind(&nodes.branch, id);
    nodes.base.keys().filter(over).filter(|id| !nodes.remade(id) && copies.templates(id).is_empty()).cloned().collect()
}

/// Those `words` are a choice where another one needs the frame: it is about a layer in that, or about
/// what is set on a copy of it, and does not name the words that would go. `around` has the frames of
/// each contested layer as they were before a pick was written into them.
fn settle_words(nodes: &mut Collection, words: BTreeSet<String>, around: &HashMap<String, [Option<String>; 2]>, contested: &[Vec<String>], copies: &Copies, cx: &mut Ctx<'_>) {
    if words.is_empty() {
        return;
    }
    // The layers that are a choice, or in one, and what those copy. What an instance is there with is
    // a choice about the text at its root as well.
    let (mut kept, mut asked): (Vec<&str>, HashSet<&str>) = Default::default();
    for conflict in &cx.conflicts {
        let id = conflict.target_id.as_str();
        match conflict.scope {
            Scope::Node => {
                let group = contested.iter().find(|group| conflict.path == "parentId" && group[0] == id);
                kept.extend(group.into_iter().flatten().map(String::as_str).chain([id]));
            }
            Scope::Instance => {
                let sides = || [&conflict.base, &conflict.main, &conflict.draft].into_iter().flatten().filter(|_| conflict.path.is_empty());
                // Links that are up against each other are one choice, and can be more than one on a side.
                let records = || sides().flat_map(|side| side.as_array().map_or(std::slice::from_ref(side), Vec::as_slice));
                let roots = records().filter_map(|record| record["rootId"].as_str());
                asked.extend(roots.clone());
                kept.extend(roots);
                let bindings = || copies.instances.get(id).into_iter().flatten();
                let set = |live: &str| records().any(|record| record["overrides"].get(live).is_some());
                kept.extend(bindings().filter(|(live, _)| set(live)).map(|(_, template)| template.as_str()));
                let path = conflict.path.strip_prefix("overrides.");
                kept.extend(bindings().filter(|(live, _)| path.is_some_and(|path| path.starts_with(live.as_str()))).map(|(live, _)| live.as_str()));
            }
            _ => {}
        }
    }
    let around = |id: &str| match around.get(id) {
        Some(frames) => frames.each_ref().map(Option::as_deref),
        None => frames(nodes, false, id),
    }.into_iter().flatten();
    let mut seen = HashSet::new();
    while let Some(id) = kept.pop() {
        if seen.insert(id) {
            kept.extend(around(id));
            kept.extend(copies.templates(id).iter().map(String::as_str));
        }
    }
    let choices: Vec<&String> = words.iter().filter(|id| seen.contains(id.as_str()) && !asked.contains(id.as_str())).collect();
    for id in choices {
        let [was, main, branch] = [&nodes.base, &nodes.main, &nodes.branch].map(|side| side.get(id).map(|node| part(node, false)));
        let picked = if cx.conflict(Scope::Node, id, "", was, main, branch) == Side::Main { &nodes.main } else { &nodes.branch };
        let picked = kind(picked, id).map(str::to_owned);
        nodes.bring_back(id, |side, id| kind(side, id) == picked.as_deref());
    }
}

/// The layers whose place is a choice between the two sides, grouped by choice.
///
/// Layers that could end up inside each other are one choice: Main's places never form a loop and
/// neither do the branch's, but a mix of the two can.
fn contested_places(nodes: &Collection, copies: &Copies) -> Vec<Vec<String>> {
    let Collection { base, main, branch, .. } = nodes;
    let was = |id: &str| base.get(id).map(|_| parent(base, id));
    let moved_by = |side: &Entries, id: &str| was(id) != Some(parent(side, id));
    let moved: BTreeSet<&str> =
        main.keys().map(String::as_str).filter(|id| nodes.shared(id) && parent(main, id) != parent(branch, id)).collect();
    let mut contested: BTreeSet<&str> = moved
        .iter()
        .copied()
        .filter(|id| match (moved_by(main, id), moved_by(branch, id)) {
            (true, true) => true,
            (true, false) => stranded(nodes, copies, id, Side::Main),
            (false, _) => stranded(nodes, copies, id, Side::Branch),
        })
        .collect();
    loop {
        let above = |id: &str| {
            let frames = |id: &str| frames(nodes, contested.contains(id), id).into_iter().flatten();
            let mut seen = HashSet::new();
            let mut next = Vec::from_iter(frames(id));
            while let Some(at) = next.pop() {
                if seen.insert(at) {
                    next.extend(frames(at));
                }
            }
            seen
        };
        let looped: BTreeMap<&str, HashSet<&str>> =
            moved.iter().map(|id| (*id, above(id))).filter(|(id, above)| above.contains(id)).collect();
        // Going back to the other side's place can close another loop, so look again.
        if looped.keys().any(|id| !contested.contains(id)) {
            contested.extend(looped.into_keys());
            continue;
        }
        return contested
            .iter()
            .filter_map(|id| {
                let Some(above) = looped.get(id) else { return Some(vec![(*id).to_owned()]) };
                let group: Vec<&str> =
                    looped.iter().filter(|(other, theirs)| above.contains(*other) && theirs.contains(id)).map(|(other, _)| *other).collect();
                (group.first() == Some(id)).then(|| group.into_iter().map(str::to_owned).collect())
            })
            .collect();
    }
}

/// Rules merge one by one in a stylesheet both sides have. One that a side deleted is compared
/// whole, so a change to any rule or token in it conflicts with the deletion.
fn merge_sheets(sheets: &mut Collection, cx: &mut Ctx<'_>) {
    let mut shared: BTreeMap<String, Collection> =
        sheets.main.keys().filter(|id| sheets.shared(id)).map(|id| (id.clone(), Collection::default())).collect();
    for sheet in [&mut sheets.base, &mut sheets.main, &mut sheets.branch].into_iter().flat_map(|side| side.values_mut()) {
        if let Some(sheet) = sheet.as_object_mut() {
            sheet.remove("ruleOrder");
        }
    }
    for (id, rules) in &mut shared {
        let take = |side: &mut Entries| side.get_mut(id).and_then(|sheet| sheet.as_object_mut()?.remove("rules")).map(|rules| obj(&rules)).unwrap_or_default();
        rules.base = take(&mut sheets.base);
        rules.main = take(&mut sheets.main);
        rules.branch = take(&mut sheets.branch);
    }
    sheets.merge(Scope::Stylesheet, cx);
    for (id, mut rules) in shared {
        rules.merge(Scope::Rule, cx);
        if let Some(sheet) = sheets.merged.get_mut(&id) {
            sheet["rules"] = Value::Object(rules.merged);
        }
    }
}

/// Takes out the copies of layers that a pick took out of a component one side deleted. An instance of
/// that is on both sides only where `link_alike` made it one, so neither side deleted those copies, and
/// they would bring the layers back.
fn drop_unpicked(nodes: &mut Collection, instances: &Collection, components: &Collection, copies: &Copies) {
    let frame = |id: &str| [&nodes.main, &nodes.branch].into_iter().find(|side| side.contains_key(id)).and_then(|side| parent(side, id));
    // What nobody changed comes back with the component, and so does its root.
    let picked = |id: &str| !nodes.merged.contains_key(id) && nodes.deleted(id).is_some() && !nodes.untouched(id) && frame(id).is_some();
    let mut dropped: HashSet<&str> = HashSet::new();
    for (id, record) in instances.merged.iter().filter(|(id, _)| instances.shared(id)) {
        if record["componentId"].as_str().is_some_and(|component| components.deleted(component).is_some()) {
            let bound = copies.instances.get(id).into_iter().flatten().filter(|(live, template)| copies.placed(live).is_some() && copies.templates(live).contains(template));
            dropped.extend(bound.filter(|(_, template)| std::iter::successors(Some(template.as_str()), |at| frame(at)).any(picked)).map(|(live, _)| live.as_str()));
        }
    }
    nodes.merged.retain(|id, _| !dropped.contains(id.as_str()));
}

/// Deleting a frame deletes what is in it, so a conflict that keeps one piece takes the whole
/// deletion back: the frames around the piece, the layers there that nobody touched, and the
/// instance and component records that go with them. A piece with a conflict of its own follows
/// its own pick, unless something kept needs it. Text is not taken back: a piece can be next to it.
///
/// Each step here happens to a layer or a record once, so this ends: one that is back is not taken
/// out again, one that `drop_unmade` or `keep_nested` had its turn with is left as it is, and one that
/// `leave_words` puts elsewhere only goes further out.
fn keep_whole(nodes: &mut Collection, instances: &mut Collection, components: &mut Collection, sheets: &mut Collection, copies: &Copies, mut kept: Vec<(String, Side)>) {
    let mut contents: HashMap<String, Vec<String>> = HashMap::new();
    for id in nodes.base.keys().filter(|id| nodes.untouched(id) && copies.placed(id).is_none()) {
        if let Some(frame) = parent(&nodes.base, id) {
            contents.entry(frame.to_owned()).or_default().push(id.clone());
        }
    }
    // A new layer is not here: it holds nothing back and follows the frame it was added to.
    let mut queue: Vec<String> = nodes.merged.keys().filter(|id| nodes.base.contains_key(*id) || nodes.shared(id)).cloned().collect();
    // Unless a pick keeps it, or what it copies, against a deletion or something else in its place.
    for (id, record) in instances.merged.iter().filter(|(id, _)| instances.disputed.contains(*id) || instances.outlived(id)) {
        let side = if instances.main.get(id) == Some(record) { Side::Main } else { Side::Branch };
        let set = record["overrides"].as_object().into_iter().flatten().filter(|(live, value)| override_on(&instances.base, id, live) != Some(value));
        // A detached copy is nobody's in `Copies::templates`, but one again here.
        let set = set.flat_map(|(live, _)| [Some(live), copies.instances[id].get(live)]).flatten().map(String::as_str);
        kept.extend(record["rootId"].as_str().into_iter().chain(set).map(|layer| (layer.to_owned(), side)));
    }
    // What a kept copy is, is up to its template layer, so that has to be back by then.
    keep_roots(nodes, instances, &mut queue);
    let bound = Bound::of(instances, components);
    for (id, side) in kept {
        let made = kind(if side == Side::Main { &nodes.main } else { &nodes.branch }, &id).map(str::to_owned);
        let words = words_for(&nodes.merged, copies, &bound, &id).is_some();
        if kind(&nodes.merged, &id) != made.as_deref() && (!words || made.as_deref() == Some("text")) {
            nodes.bring_back(&id, |side, id| kind(side, id) == made.as_deref());
        }
        queue.push(id);
    }
    let (mut seen, mut undone, mut returned) = (HashSet::new(), HashSet::new(), HashSet::new());
    loop {
        let bound = Bound::of(instances, components);
        while let Some(id) = queue.pop() {
            if !seen.insert(id.clone()) {
                continue;
            }
            if let Some(frame) = parent(&nodes.merged, &id).map(str::to_owned) && words_for(&nodes.merged, copies, &bound, &frame).is_none() {
                if !nodes.merged.contains_key(&frame) {
                    nodes.bring_back(&frame, holds);
                }
                queue.push(frame);
            }
            for template in copies.templates(&id) {
                let [made, of] = [&id, template].map(|id| kind(&nodes.merged, id).map(str::to_owned));
                // What is text stays that. A copy that is not is no copy of it then.
                if made != of && (of.as_deref() != Some("text") || nodes.shared(&id)) {
                    // A copy both sides have is what its template layer is.
                    let (follows, like) = if of.is_some() && nodes.shared(&id) { (&id, of) } else { (template, made) };
                    nodes.bring_back(follows, |side, id| kind(side, id) == like.as_deref());
                }
                queue.push(template.clone());
            }
            if nodes.outlived(&id) {
                queue.extend(contents.remove(&id).unwrap_or_default().into_iter().filter(|child| nodes.restore(child)));
            }
        }
        for id in keep_records(instances, "/rootId", nodes, &mut queue) {
            instances.drop_edits(&id);
        }
        let kept = |id: &str, record: &Value| instances.base.contains_key(id) || record["rootId"].as_str().is_some_and(|root| nodes.outlived(root));
        for id in kept_references(instances, "/componentId", kept) {
            components.restore(&id);
        }
        keep_records(components, "/templateRootIds/0", nodes, &mut queue);
        keep_made(nodes, instances, &mut queue);
        keep_nested(nodes, instances, components, copies, &mut returned, &mut queue);
        for id in kept_references(components, "/stylesheetId", |id, _| components.outlived(id)) {
            if sheets.untouched(&id) {
                sheets.restore(&id);
            }
        }
        keep_copies(nodes, instances, components, copies, &mut queue);
        if queue.is_empty() {
            drop_unmade(nodes, components, &mut undone, &mut queue);
            leave_words(nodes, copies, &Bound::of(instances, components), &mut seen, &mut queue);
        }
        if queue.is_empty() {
            return;
        }
    }
}

/// The component of the instance at `id`, if that did not make it.
fn unmade<'a>(nodes: &'a Collection, components: &Collection, id: &str) -> Option<&'a str> {
    make(&nodes.merged, id)?.1.filter(|made| !components.merged.contains_key(*made))
}

/// An instance that a side put where the other has something else goes with its component. That
/// happens to a layer once: what is `undone` stays so.
fn drop_unmade(nodes: &mut Collection, components: &Collection, undone: &mut HashSet<String>, queue: &mut Vec<String>) {
    let left: Vec<(String, String)> = nodes.merged.keys().filter(|id| nodes.shared(id) && !undone.contains(*id))
        .filter_map(|id| Some((id.clone(), unmade(nodes, components, id)?.to_owned()))).collect();
    for (id, component) in left {
        if nodes.bring_back(&id, |side, id| make(side, id).is_some_and(|(_, made)| made != Some(&component))) {
            queue.push(id.clone());
        }
        undone.insert(id);
    }
}

/// What says whether a layer of the merged document can be a copy.
struct Bound<'a> {
    /// The roots of the instances it has.
    rooted: HashSet<&'a str>,
    slots: HashSet<&'a str>,
}

impl<'a> Bound<'a> {
    fn of(instances: &'a Collection, components: &'a Collection) -> Bound<'a> {
        Bound { rooted: instances.merged.values().filter_map(|record| record["rootId"].as_str()).collect(), slots: merged_slots(components) }
    }

    /// Whether `id` is something else than what it copies, and no layer of its own either.
    fn unlike(&self, nodes: &Entries, id: &str, template: &str) -> bool {
        let of = kind(nodes, template);
        of != kind(nodes, id) && binds(nodes, &self.slots, template) && !(of == Some("text") && self.rooted.contains(id))
    }
}

/// The text that is where the frame `id` was: under its id, or in its template and so in every copy.
fn words_for<'a>(nodes: &Entries, copies: &'a Copies, merged: &Bound<'_>, id: &'a str) -> Option<&'a str> {
    let text = |id: &str| kind(nodes, id) == Some("text");
    let copied = copies.templates(id).iter().map(String::as_str).find(|template| text(template) && (!nodes.contains_key(id) || merged.unlike(nodes, id, template)));
    copied.or(Some(id).filter(|id| text(id)))
}

/// What the layers in `kept` are in can be text by now, for another pick or for want of a component.
/// They go right after the words then, which nobody chose to lose, and are up for another look: that
/// frame can be gone or be text as well.
fn leave_words(nodes: &mut Collection, copies: &Copies, merged: &Bound<'_>, kept: &mut HashSet<String>, queue: &mut Vec<String>) {
    let mut left: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for id in &*kept {
        if let Some(frame) = parent(&nodes.merged, id).filter(|frame| words_for(&nodes.merged, copies, merged, frame).is_some()) {
            left.entry(frame.to_owned()).or_default().push(id.clone());
        }
    }
    let order = |node: &Value| node["order"].as_f64().unwrap_or_default();
    for (frame, mut layers) in left {
        // A copy of a frame that is text in the template is in no version of this instance.
        let Some(was) = [&nodes.merged, &nodes.main, &nodes.branch, &nodes.base].into_iter().find_map(|side| side.get(&frame)) else { continue };
        let (outer, at) = (was["parentId"].clone(), order(was));
        let next = nodes.merged.values().filter(|node| node["parentId"] == outer).map(order).filter(|next| *next > at).min_by(f64::total_cmp);
        let step = next.map_or(1.0, |next| (next - at) / (layers.len() + 1) as f64);
        layers.sort_by(|a, b| order(&nodes.merged[a]).total_cmp(&order(&nodes.merged[b])).then(a.cmp(b)));
        for (nth, id) in layers.into_iter().enumerate() {
            if let Some(node) = nodes.merged.get_mut(&id) {
                node["parentId"] = outer.clone();
                node["order"] = (at + step * (nth + 1) as f64).into();
            }
            kept.remove(&id);
            queue.push(id);
        }
    }
}

/// A record and the root it describes are there together or not at all. Returns the records that came
/// back with their root.
fn keep_records(records: &mut Collection, root: &str, nodes: &mut Collection, queue: &mut Vec<String>) -> Vec<String> {
    let mut back = Vec::new();
    let roots: Vec<(String, String)> =
        records.base.iter().filter_map(|(id, record)| Some((id.clone(), record.pointer(root)?.as_str()?.to_owned()))).collect();
    for (id, root) in roots {
        let restored = nodes.outlived(&root) && records.restore(&id);
        if records.outlived(&id) && nodes.restore(&root) {
            queue.push(root);
        }
        back.extend(restored.then_some(id));
    }
    back
}

/// An instance has every instance its template has. Each is a record of its own, which goes when the
/// instance around it is detached or a pick drops the edits to it. One with edits that were kept
/// also needs the instance in the template it copies, unless that is text where it was edited. One
/// that was `returned` does not come back again.
fn keep_nested(nodes: &Collection, instances: &mut Collection, components: &Collection, copies: &Copies, returned: &mut HashSet<String>, queue: &mut Vec<String>) {
    let all = || copies.rooted.values().flat_map(BTreeMap::values);
    if all().all(|id| instances.merged.contains_key(id)) {
        return;
    }
    let slots = merged_slots(components);
    // Root → component and record, of the instances there are.
    let there: HashMap<&str, (&str, &String)> = (instances.merged.iter())
        .filter_map(|(id, record)| Some((record["rootId"].as_str()?, (record["componentId"].as_str()?, id)))).collect();
    // The instance of `component` to bring back at `root`, unless that has the one it always had or
    // one that a side set something in.
    let gone = |root: &str, component: &str| {
        let taken = there.get(root).is_some_and(|(_, id)| instances.base.contains_key(*id) || edited(None, &instances.merged[*id]));
        copies.rooted.get(root)?.get(component).filter(|id| nodes.merged.contains_key(root) && !taken && !instances.merged.contains_key(*id))
    };
    let copied = (instances.merged.keys().filter_map(|id| copies.instances.get(id)).flatten())
        .filter_map(|(live, template)| Some((live.as_str(), gone(live, there.get(template.as_str())?.0)?)));
    let placeholders = (instances.merged.iter().filter(|(id, record)| edited(instances.base.get(*id), record)))
        .filter_map(|(_, record)| Some(copies.nesting(record["rootId"].as_str()?, &[&nodes.merged])))
        .flat_map(|nested| nested.windows(2).filter(|pair| there.contains_key(pair[1])).map(|pair| (&copies.nested[pair[0]].0, pair[0])).collect::<Vec<_>>())
        .filter(|(template, live)| kind(&nodes.merged, template) != Some("text") && [&nodes.main, &nodes.branch].iter().any(|side| side.contains_key(*live) && kind(side, live) == kind(side, template)))
        .filter(|(template, _)| binds(&nodes.merged, &slots, template))
        .filter_map(|(template, live)| Some((template.as_str(), gone(template, there.get(live)?.0)?)));
    let [copied, placeholders] = [copied.collect::<Vec<_>>(), placeholders.collect()].map(|back| back.into_iter().map(|(root, id)| (root.to_owned(), id)).collect::<Vec<_>>());
    // What is in the template decides what the copies are, so that comes first.
    for back in [placeholders, copied] {
        for (root, id) in back {
            if returned.insert(id.clone()) && instances.bring_back(id, |side, id| side.contains_key(id)) {
                if instances.base.contains_key(id) || instances.disputed.contains(id) {
                    instances.drop_edits(id);
                }
                queue.push(root);
            }
        }
        if !queue.is_empty() {
            return;
        }
    }
}

/// Whether the layer at the root of an instance is one of its component.
fn rooted(nodes: &Entries, record: &Value) -> bool {
    record["rootId"].as_str().and_then(|root| make(nodes, root)).is_some_and(|(_, made)| made == record["componentId"].as_str())
}

/// An instance is only where the layer at its root is one. If that is something else by now, a pick
/// that keeps an instance there always was takes the layer back.
fn keep_roots(nodes: &mut Collection, instances: &Collection, queue: &mut Vec<String>) {
    for (_, record) in instances.merged.iter().filter(|(id, _)| instances.base.contains_key(*id)) {
        let Some(root) = record["rootId"].as_str().filter(|root| nodes.merged.contains_key(*root)) else { continue };
        if rooted(&nodes.merged, record) {
            continue;
        }
        // One that neither side has any more is still an element at least.
        if !nodes.bring_back(root, |side, _| rooted(side, record)) && !holds(&nodes.merged, root) {
            nodes.bring_back(root, holds);
        }
        if let Some(node) = nodes.merged.get_mut(root) {
            node[MADE] = record["componentId"].clone();
        }
        queue.push(root.to_owned());
    }
}

/// `keep_roots`, and an instance that a side put where something else is by now goes.
fn keep_made(nodes: &mut Collection, instances: &mut Collection, queue: &mut Vec<String>) {
    keep_roots(nodes, instances, queue);
    instances.merged.retain(|_, record| record["rootId"].as_str().is_none_or(|root| !nodes.merged.contains_key(root)) || rooted(&nodes.merged, record));
}

fn merged_slots(components: &Collection) -> HashSet<&str> {
    components.merged.values().filter_map(|component| component.get("props")).flat_map(slot_targets).collect()
}

/// A template layer or an instance that came back brings its copies back, in every instance the
/// merge keeps. So does losing a slot: what a side deleted from it is a copy again. Not where a side
/// made the instance another copy.
fn keep_copies(nodes: &mut Collection, instances: &Collection, components: &Collection, copies: &Copies, queue: &mut Vec<String>) {
    let slots = merged_slots(components);
    for (id, bindings) in &copies.instances {
        let Some(record) = instances.merged.get(id) else { continue };
        let returned = instances.outlived(id);
        let copied: HashSet<&String> = (bindings.iter())
            .filter(|(live, template)| nodes.merged.contains_key(*live) && kind(&nodes.merged, live) == kind(&nodes.merged, template))
            .map(|(_, template)| template).collect();
        for (live, template) in bindings {
            // An instance goes with its root, not the other way around.
            if nodes.merged.contains_key(live) || record["rootId"].as_str() == Some(live) {
                continue;
            }
            let fits = nodes.deleted(live).is_some_and(|was| was["kind"].as_str() == kind(&nodes.merged, template));
            let follows = fits && !copied.contains(template) && (returned || nodes.outlived(template) || binds(&nodes.merged, &slots, template));
            if follows && nodes.restore(live) {
                queue.push(live.clone());
            }
        }
    }
}

/// Writes down what each instance binds now, and drops the instances that did not make it. An
/// override goes wherever its layer goes.
fn bind_copies(instances: &mut Collection, nodes: &Collection, copies: &Copies) {
    let Collection { base, main, branch, merged, .. } = instances;
    merged.retain(|_, record| record.get("rootId").and_then(Value::as_str).is_none_or(|root| nodes.merged.contains_key(root)));
    for (id, record) in merged {
        // One a side detached is a layer of its own there, and where it took that out it stays one.
        let root = record["rootId"].as_str().unwrap_or_default();
        let inside = |live: &str| std::iter::successors(Some(live), |at| parent(&nodes.merged, at)).any(|at| at == root);
        let own = |live: &str| copies.templates(live).is_empty() && !copies.rooted.contains_key(live) && !inside(live);
        let bindings: Entries = (copies.instances.get(id).into_iter().flatten())
            .filter(|(live, template)| nodes.merged.contains_key(*live) && kind(&nodes.merged, live) == kind(&nodes.merged, template) && !own(live))
            .map(|(live, template)| (live.clone(), template.as_str().into()))
            .collect();
        if let Some(overrides) = record["overrides"].as_object_mut() {
            for live in bindings.keys().filter(|live| nodes.outlived(live)) {
                if let Some(was) = override_on(base, id, live)
                    && [&*main, &*branch].into_iter().any(|side| override_on(side, id, live) == Some(was))
                {
                    overrides.insert(live.clone(), was.clone());
                }
            }
            // Words can be set on a copy that another pick makes an element again.
            overrides.retain(|live, look| bindings.contains_key(live) && (look["kind"] == "text") == (kind(&nodes.merged, live) == Some("text")));
        }
        record["bindings"] = Value::Object(bindings);
    }
}

/// What the `kept` records name at `pointer`.
fn kept_references(records: &Collection, pointer: &str, kept: impl Fn(&str, &Value) -> bool) -> Vec<String> {
    records.merged.iter().filter(|(id, record)| kept(id, record)).filter_map(|(_, record)| Some(record.pointer(pointer)?.as_str()?.to_owned())).collect()
}

/// What a side's new instance copied goes with it when that did not make it, but for what the other
/// side has there as layers of its own. What was put in there moves up to its root.
fn drop_parts(nodes: &mut Collection, instances: &Collection, copies: &Copies) {
    for (root, made) in &copies.rooted {
        for id in made.values().filter(|id| !instances.base.contains_key(*id) && !instances.merged.contains_key(*id)) {
            let side = if instances.main.contains_key(id) { &instances.main } else { &instances.branch };
            let mut parts: HashSet<&str> = HashSet::new();
            let mut queue: Vec<&str> = vec![id.as_str()];
            let mut seen: HashSet<&str> = HashSet::from([id.as_str()]);
            while let Some(inst) = queue.pop() {
                for part in copies.instances.get(inst).into_iter().flat_map(|bindings| bindings.keys()) {
                    if part == root || nodes.shared(part) || !parts.insert(part.as_str()) {
                        continue;
                    }
                    for nested in copies.rooted.get(part).into_iter().flat_map(BTreeMap::values) {
                        if side.contains_key(nested) && !instances.base.contains_key(nested) && seen.insert(nested.as_str()) {
                            queue.push(nested.as_str());
                        }
                    }
                }
            }
            nodes.merged.retain(|id, _| !parts.contains(id.as_str()));
            for node in nodes.merged.values_mut().filter(|node| node["parentId"].as_str().is_some_and(|frame| parts.contains(frame))) {
                node["parentId"] = root.as_str().into();
            }
        }
    }
}

/// A layer added inside a frame the other side deleted follows that frame out. The field merge
/// keeps the new layer (the deleting side never knew it) with its parent gone, a shape
/// `validate_tree` refuses. Every other layer has its place by now, so walk the tree from the
/// roots and keep what hangs off it. A copy also needs its template layer to be kept, and to be what
/// it copies: text and an element under the same id are not the same layer.
///
/// An instance that is kept in the place of a copy of text is one of its own.
fn prune_orphans(nodes: &mut Entries, copies: &Copies, merged: &Bound<'_>) {
    let mut children: HashMap<String, Vec<String>> = HashMap::new();
    let mut queue: Vec<String> = Vec::new();
    for id in nodes.keys() {
        match parent(nodes, id) {
            Some(parent) => children.entry(parent.to_owned()).or_default().push(id.clone()),
            None => queue.push(id.clone()),
        }
    }
    let mut kept = HashSet::new();
    let mut waiting: HashMap<&str, Vec<String>> = HashMap::new();
    while let Some(id) = queue.pop() {
        if let Some(template) = copies.templates(&id).iter().find(|template| !kept.contains(*template)) {
            waiting.entry(template).or_default().push(id);
            continue;
        }
        if copies.templates(&id).iter().any(|template| merged.unlike(nodes, &id, template)) {
            continue;
        }
        queue.extend(waiting.remove(id.as_str()).unwrap_or_default());
        if holds(nodes, &id) {
            queue.extend(children.remove(&id).unwrap_or_default());
        }
        kept.insert(id);
    }
    nodes.retain(|id, _| kept.contains(id));
}

/// Reconciles local import rules with the layers that carry their markers after a merge:
/// - Restores a base rule deleted when one side replaced its last carrier if the other side kept
///   or copied a carrier (while leaving deliberate deletions beside a live carrier deleted).
/// - Prunes a base rule that survived because each side still carried a different root, once the
///   merged document no longer has any layer carrying its marker.
///
/// What the merge asked about stays as it was picked, whatever became of the layers. A deletion that
/// was picked needs no check of its own: the other side changed the rule, so no side has the base one.
fn reconcile_scoped_rules(document: &mut Document, base: &Document, sides: [&Document; 2], conflicts: &[Conflict]) {
    let asked = |scope: Scope| conflicts.iter().filter(move |c| c.scope == scope);
    let chosen_sheets: HashSet<&str> = asked(Scope::Stylesheet).filter(|c| c.path.is_empty()).map(|c| c.target_id.as_str()).collect();
    let chosen_rules: HashSet<&str> = asked(Scope::Rule).map(|c| c.target_id.as_str()).collect();
    let markers = |doc: &Document| -> HashSet<String> { doc.nodes.values().flat_map(crate::html::scope_markers).map(str::to_owned).collect() };
    let live = markers(document);
    let base_markers = markers(base);
    let gone: HashSet<&str> = base_markers.iter().filter(|m| !live.contains(m.as_str())).map(String::as_str).collect();
    let carried = sides.map(markers);
    let lost_on: [HashSet<&str>; 2] = carried.each_ref().map(|side| {
        base_markers.iter().filter(|m| !side.contains(m.as_str())).map(String::as_str).collect()
    });
    for (id, sheet) in base.stylesheets.iter().filter(|(id, _)| !chosen_sheets.contains(id.as_str())) {
        let Some(merged) = document.stylesheets.get_mut(id) else { continue };
        for (key, rule) in &sheet.rules {
            if let Some(current) = merged.rules.get(key) {
                if !gone.is_empty()
                    && !chosen_rules.contains(key.as_str())
                    && crate::html::needs_marker(&current.selector, &gone)
                    && !live.iter().any(|marker| current.selector.contains(marker.as_str()))
                {
                    merged.rules.remove(key);
                }
                continue;
            }
            if live.is_empty() {
                continue;
            }
            let found = sides.map(|side| side.stylesheets.get(id).and_then(|s| s.rules.get(key)));
            let mut named = live.iter().filter(|marker| rule.selector.contains(marker.as_str())).peekable();
            let left_with_layers = named.peek().is_some()
                && found.iter().zip(&lost_on).all(|(r, lost)| r.is_some() || crate::html::needs_marker(&rule.selector, lost))
                && named.all(|marker| found.iter().zip(&carried).all(|(rule, carried)| rule.is_some() || !carried.contains(marker)));
            if left_with_layers && found.contains(&Some(rule)) {
                merged.rules.insert(key.clone(), rule.clone());
            }
        }
    }
}

/// What changed from `a` to `b`, counted as a version counts it, so a review and the version it
/// becomes agree.
pub fn summary(a: &Document, b: &Document) -> Summary {
    a.diff(b)
}

/// The path of the choice between two components that an instance was linked to.
const RELINKED: &str = "componentId";

pub fn merge(base: &Document, main: &Document, branch: &Document, resolutions: &BTreeMap<String, Side>) -> Result<Merged, ParseError> {
    let (mut merged, hinged) = merge_linked(base, main, branch, resolutions, |id| resolutions.get(id).copied().unwrap_or(Side::Main))?;
    if hinged {
        // What the other side did to a component is a choice only where an instance is one of it. The
        // list has the choices of both, so that it does not depend on that pick.
        merged.conflicts.clear();
        for side in [Side::Main, Side::Branch] {
            for conflict in merge_conflicts(base, main, branch, resolutions, |_| side)? {
                if merged.conflicts.iter().all(|other| other.id != conflict.id) {
                    merged.conflicts.push(conflict);
                }
            }
        }
        merged.unresolved = merged.conflicts.iter().filter(|conflict| !resolutions.contains_key(&conflict.id)).map(|conflict| conflict.id.clone()).collect();
    }
    Ok(merged)
}

/// Merges one part of the design on its own, as a map of records by id: base, main and branch.
/// Returns `None` when a person has to choose.
///
/// There are no layers here to see what a record is tied to. So where a side tied one to something
/// else, the other side's edits to it are not combined with that.
pub fn merge_records(scope: Scope, [base, main, branch]: &[Value; 3]) -> Option<Value> {
    let ties: &[&str] = match scope {
        Scope::Component => &["templateRootIds", "program"],
        Scope::Instance => &["rootId", "componentId", "source"],
        _ => &[],
    };
    let mut records = Collection { base: obj(base), main: obj(main), branch: obj(branch), ..Default::default() };
    records.disputed = records.base.iter().filter(|(id, was)| {
        let sides = [records.main.get(*id), records.branch.get(*id)];
        let tied = |side: &Option<&Value>| ties.iter().any(|key| side.is_some_and(|side| side.get(key) != was.get(key)));
        sides[0] != sides[1] && !sides.contains(&Some(*was)) && sides.iter().any(tied)
    }).map(|(id, _)| id.clone()).collect();
    let none = BTreeMap::new();
    let mut cx = Ctx { conflicts: Vec::new(), unresolved: Vec::new(), resolutions: &none };
    records.merge(scope, &mut cx);
    cx.conflicts.is_empty().then_some(Value::Object(records.merged))
}

struct MergePass<'a> {
    doc_value: Value,
    conflicts: Vec<Conflict>,
    unresolved: Vec<String>,
    base: &'a Document,
    main: &'a Document,
    branch: &'a Document,
    was: &'a Document,
    on_main: &'a Document,
    on_branch: &'a Document,
    copies: Copies,
    as_they_were: BTreeSet<String>,
    links: Links,
    replaced: Names,
}

impl MergePass<'_> {
    fn finish(self) -> Result<(Merged, bool), ParseError> {
        let mut document: Document = serde_json::from_value(self.doc_value).map_err(ParseError::Json)?;
        document.sync_orders();
        document.validate_tree()?;
        let follow = |document: &mut Document| document.follow_templates([self.base, self.main, self.branch], &self.copies.slotted, &self.as_they_were).map_err(ParseError::Component);
        follow(&mut document)?;
        if !self.links.picked.is_empty() {
            let on = |side: &Side| if *side == Side::Main { self.on_main } else { self.on_branch };
            for (link, side) in &self.links.picked {
                document.link_again(link, on(side), self.was);
            }
            for (link, side) in &self.links.lost {
                document.drop_link(link, on(side), self.was).map_err(ParseError::Component)?;
            }
            follow(&mut document)?;
        }
        document.sync_orders();
        document.metadata.layer_states.retain(|id, _| document.nodes.contains_key(id));
        let mut changed = HashSet::new();
        let roots: Vec<_> = document.instances.values().filter(|i| document.enclosing_instance(i).is_none()).map(|i| i.id.clone()).collect();
        for id in roots {
            document.rerender_instance(&id, &mut changed).map_err(ParseError::Component)?;
        }
        reconcile_scoped_rules(&mut document, self.was, [self.on_main, self.on_branch], &self.conflicts);
        name_replaced_back(&mut document, &self.replaced);
        document.sync_orders();
        document.validate_tree()?;
        let summary = summary(self.was, &document);
        Ok((Merged { document, conflicts: self.conflicts, unresolved: self.unresolved, summary }, self.links.hinged))
    }
}

/// `merge`, where `pick` has the choices that say which component a linked instance is of, and whether
/// there were any.
fn merge_linked(base: &Document, main: &Document, branch: &Document, resolutions: &BTreeMap<String, Side>, pick: impl Fn(&str) -> Side) -> Result<(Merged, bool), ParseError> {
    merge_pass(base, main, branch, resolutions, pick, |pass| pass.finish())
}

/// Collect conflicts for a hypothetical link pick without assembling or validating its document.
fn merge_conflicts(base: &Document, main: &Document, branch: &Document, resolutions: &BTreeMap<String, Side>, pick: impl Fn(&str) -> Side) -> Result<Vec<Conflict>, ParseError> {
    merge_pass(base, main, branch, resolutions, pick, |pass| Ok(pass.conflicts))
}

fn merge_pass<T>(base: &Document, main: &Document, branch: &Document, resolutions: &BTreeMap<String, Side>, pick: impl Fn(&str) -> Side, finish: impl FnOnce(MergePass<'_>) -> Result<T, ParseError>) -> Result<T, ParseError> {
    let mut cx = Ctx { conflicts: Vec::new(), unresolved: Vec::new(), resolutions };
    let ([main, branch], replaced) = name_replaced_apart(base, main, branch);
    let (main, branch) = (&*main, &*branch);
    let versions = name_copies_alike(base, main, branch).0;
    let [mut was, on_main, mut on_branch] = [&versions[0], main, &versions[1]].map(Cow::Borrowed);
    let [mut base, mut main, mut branch] = [was.clone(), on_main.clone(), on_branch.clone()];
    let mut links = link_alike(&mut base, &mut main, &mut branch, pick, &mut cx).map_err(ParseError::Component)?;
    // What instances copy can be another component's now, and those copies have to find their names.
    let (versions, names) = name_copies_alike(&base, &main, &branch);
    for [in_base, in_branch] in &names {
        rename(&mut was, in_base);
        rename(&mut on_branch, in_branch);
    }
    let as_they_were: BTreeSet<String> = on_main.short_instances().into_iter().chain(on_branch.short_instances()).collect();
    let [base, main, branch]: [&Document; 3] = [&versions[0], &main, &versions[1]];
    let to = |d: &Document| serde_json::to_value(d).unwrap_or(Value::Null);
    let (mut b, mut l, mut r) = (to(base), to(main), to(branch));

    let copies = Copies::of(base, main, branch);
    copies.set_aside([&mut b, &mut l, &mut r]);
    let [mut nodes, mut sheets, mut components, mut instances] =
        ["nodes", "stylesheets", "components", "instances"].map(|key| Collection::new(key, &b, &l, &r));
    components.disputed.extend(std::mem::take(&mut links.disputed));
    let contested = contested_places(&nodes, &copies);
    let kept = settle_instances(&mut instances, &mut components, &nodes, &contested, &copies, &mut cx);
    let words = words_over_frames(&nodes, &copies);
    let around = contested.iter().flatten().map(|id| (id.clone(), frames(&nodes, true, id).map(|frame| frame.map(str::to_owned)))).collect();
    settle_places(&mut nodes, &contested, &mut cx);
    nodes.merge(Scope::Node, &mut cx);
    merge_sheets(&mut sheets, &mut cx);
    components.merge(Scope::Component, &mut cx);
    instances.merge(Scope::Instance, &mut cx);
    settle_words(&mut nodes, words, &around, &contested, &copies, &mut cx);
    drop_unpicked(&mut nodes, &instances, &components, &copies);
    keep_whole(&mut nodes, &mut instances, &mut components, &mut sheets, &copies, kept);
    drop_parts(&mut nodes, &instances, &copies);
    prune_orphans(&mut nodes.merged, &copies, &Bound::of(&instances, &components));
    bind_copies(&mut instances, &nodes, &copies);
    let name = merge_value(Some(&b["name"]), Some(&l["name"]), Some(&r["name"]), Scope::Document, main.id.as_str(), "name", &mut cx).unwrap_or(l["name"].clone());

    let mut doc_value = l.clone();
    // Merge authored page settings, leaving timestamps and migration records on Main.
    for field in ["page", "pageOneName", "stageColors"] {
        let path = format!("metadata.{field}");
        let [bv, lv, rv] = [&b, &l, &r].map(|doc| doc["metadata"].get(field));
        let value = merge_value(bv, lv, rv, Scope::Document, &main.id, &path, &mut cx);
        if let Some(fields) = doc_value["metadata"].as_object_mut() {
            match value {
                Some(v) => { fields.insert(field.to_owned(), v); }
                None => { fields.remove(field); }
            }
        }
    }
    // Missing layer-state entries and omitted false flags represent LayerState::default().
    // Normalize every mentioned layer across all three versions before merging so independent
    // lock/hide changes combine instead of conflicting on the whole entry, then prune defaults.
    // A side that deleted a layer has no say in its state, in case the merge kept the layer.
    {
        let mut ids = std::collections::BTreeSet::new();
        for doc in [&b, &l, &r] {
            if let Some(map) = doc["metadata"].get("layerStates").and_then(Value::as_object) {
                ids.extend(map.keys().cloned());
            }
        }
        let normalize = |doc: &Value, other: &Value| {
            let mut out = Map::new();
            for id in &ids {
                let doc = if doc["nodes"].get(id).is_none() && other["nodes"].get(id).is_some() { other } else { doc };
                let entry = doc["metadata"]["layerStates"].get(id).and_then(Value::as_object);
                let locked = entry.and_then(|e| e.get("locked")).and_then(Value::as_bool).unwrap_or(false);
                let hidden = entry.and_then(|e| e.get("hidden")).and_then(Value::as_bool).unwrap_or(false);
                let mut norm = Map::new();
                norm.insert("locked".into(), Value::Bool(locked));
                norm.insert("hidden".into(), Value::Bool(hidden));
                out.insert(id.clone(), Value::Object(norm));
            }
            Value::Object(out)
        };
        let [bv, lv, rv] = [(&b, &b), (&l, &r), (&r, &l)].map(|(doc, other)| normalize(doc, other));
        let merged = merge_value(Some(&bv), Some(&lv), Some(&rv), Scope::Document, &main.id, "metadata.layerStates", &mut cx);
        if let Some(fields) = doc_value["metadata"].as_object_mut() {
            let mut pruned = Map::new();
            if let Some(Value::Object(map)) = merged {
                for (id, entry) in map {
                    let locked = entry.get("locked").and_then(Value::as_bool).unwrap_or(false);
                    let hidden = entry.get("hidden").and_then(Value::as_bool).unwrap_or(false);
                    if locked || hidden {
                        let mut out = Map::new();
                        if locked { out.insert("locked".into(), Value::Bool(true)); }
                        if hidden { out.insert("hidden".into(), Value::Bool(true)); }
                        pruned.insert(id, Value::Object(out));
                    }
                }
            }
            if pruned.is_empty() {
                fields.remove("layerStates");
            } else {
                fields.insert("layerStates".into(), Value::Object(pruned));
            }
        }
    }
    doc_value["name"] = name;
    doc_value["nodes"] = Value::Object(nodes.merged);
    doc_value["stylesheets"] = Value::Object(sheets.merged);
    doc_value["components"] = Value::Object(components.merged);
    doc_value["instances"] = Value::Object(instances.merged);
    finish(MergePass {
        doc_value,
        conflicts: cx.conflicts,
        unresolved: cx.unresolved,
        base,
        main,
        branch,
        was: &was,
        on_main: &on_main,
        on_branch: &on_branch,
        copies,
        as_they_were,
        links,
        replaced,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ops::{NodePatch, Operation};
    use crate::{ElementNode, Namespace, Node, Transaction};

    fn base() -> Document {
        let mut d = Document::empty("d", "Doc", 0.0);
        let mut styles = crate::Props::new();
        styles.insert("color".into(), "red".to_owned());
        d.nodes.insert("a".into(), Node::Element(ElementNode { id: "a".into(), parent_id: None, order: 1.0, namespace: Namespace::Html, tag: "div".into(), attributes: Default::default(), styles }));
        d.roots = vec!["a".into()];
        d
    }

    fn patch(d: &Document, k: &str, v: &str) -> Document {
        let mut styles = crate::PropsPatch::new();
        styles.insert(k.into(), Some(v.to_owned()));
        let tx = Transaction::new("p", vec![Operation::NodePatch { id: "a".into(), patch: NodePatch::Element { tag: None, attributes: BTreeMap::new(), styles } }]);
        match d.apply(&tx) {
            Ok(r) => r.document,
            Err(e) => panic!("{e}"),
        }
    }

    #[test]
    fn layer_state_flags_merge_when_one_side_clears_to_default() {
        let node = Node::Element(ElementNode {
            id: "a".into(), parent_id: None, order: 0.0, namespace: Namespace::Html,
            tag: "div".into(), attributes: Default::default(), styles: Default::default(),
        });
        let base = Document::empty("d", "D", 0.0)
            .apply(&Transaction::new("Add", vec![
                Operation::NodeInsert { node },
                Operation::LayerSetState { id: "a".into(), state: crate::LayerState { locked: false, hidden: true } },
            ]))
            .unwrap()
            .document;
        let main = base
            .apply(&Transaction::new("Show", vec![
                Operation::LayerSetState { id: "a".into(), state: crate::LayerState { locked: false, hidden: false } },
            ]))
            .unwrap()
            .document;
        let branch = base
            .apply(&Transaction::new("Lock", vec![
                Operation::LayerSetState { id: "a".into(), state: crate::LayerState { locked: true, hidden: true } },
            ]))
            .unwrap()
            .document;
        let merged = merge(&base, &main, &branch, &Default::default()).unwrap();
        assert!(merged.unresolved.is_empty());
        assert_eq!(merged.document.layer_state("a"), crate::LayerState { locked: true, hidden: false });
    }

    #[test]
    fn independent_fields_merge_and_same_field_conflicts() {
        let b = base();
        let main = patch(&b, "width", "10px");
        let branch = patch(&b, "height", "20px");
        let Ok(m) = merge(&b, &main, &branch, &BTreeMap::new()) else { panic!("merges") };
        assert!(m.conflicts.is_empty());
        let a = m.document.element("a").map(|e| e.styles.clone()).unwrap_or_default();
        assert_eq!((a.get("width").map(String::as_str), a.get("height").map(String::as_str)), (Some("10px"), Some("20px")));

        let main = patch(&b, "color", "blue");
        let branch = patch(&b, "color", "green");
        let Ok(m) = merge(&b, &main, &branch, &BTreeMap::new()) else { panic!("merges") };
        assert_eq!(m.unresolved, vec!["node:a:styles.color".to_owned()]);
        assert_eq!(m.document.element("a").and_then(|e| e.styles.get("color")).map(String::as_str), Some("blue"));

        let mut pick = BTreeMap::new();
        pick.insert("node:a:styles.color".to_owned(), Side::Branch);
        let Ok(m) = merge(&b, &main, &branch, &pick) else { panic!("merges") };
        assert!(m.unresolved.is_empty());
        assert_eq!(m.document.element("a").and_then(|e| e.styles.get("color")).map(String::as_str), Some("green"));
    }
}
