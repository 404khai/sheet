use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{Component, Document, Instance, Operation, Override, PropKind, PropValue, is_placement};

mod definition;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComponentLink {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository: Option<String>,
    pub path: String,
    pub symbol: String,
    pub revision: String,
    pub baseline: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub dependencies: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub defaults: BTreeMap<String, PropValue>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub options: BTreeMap<String, Vec<String>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageLink {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository: Option<String>,
    pub path: String,
    pub owner: String,
    pub tag: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    pub revision: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub props: BTreeMap<String, PropValue>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub slots: BTreeMap<String, String>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkUsage {
    pub instance_id: String,
    pub path: String,
    pub owner: String,
    pub code: String,
    pub tag: Option<String>,
    pub key: Option<String>,
    pub base_revision: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq, Deserialize, Serialize, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub enum Scope {
    #[default]
    Instance,
    Component,
    Variant,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Sync {
    pub scope: Scope,
    pub code: String,
    pub instance_id: Option<String>,
    pub component_id: Option<String>,
    pub usage_code: Option<String>,
    pub variant_name: Option<String>,
    pub variant_value: Option<String>,
    pub proposed_definition: Option<String>,
    #[serde(default)]
    pub include_slots: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FilePatch {
    pub path: String,
    pub base_revision: String,
    pub revision: String,
    pub edits: Vec<Edit>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Edit {
    pub start_byte: usize,
    pub end_byte: usize,
    pub before: String,
    pub after: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Preview {
    pub scope: Scope,
    pub component_id: String,
    pub repository: Option<String>,
    pub files: Vec<FilePatch>,
    #[serde(skip)]
    pub operations: Vec<Operation>,
}

impl FilePatch {
    fn new(path: &str, revision: &str, code: &str) -> Result<Self, String> {
        if digest(code) != revision {
            return Err(format!("`{path}` changed since the last sync. Review and refresh the source link first. No patch was generated."));
        }
        Ok(Self { path: path.into(), base_revision: revision.into(), revision: revision.into(), edits: Vec::new() })
    }

    fn replace(&mut self, code: &str, range: Range<usize>, after: String) {
        let before = &code[range.clone()];
        if before != after {
            self.edits.push(Edit { start_byte: range.start, end_byte: range.end, before: before.into(), after });
        }
    }

    fn attribute(&mut self, code: &str, usage: &sheet_jsx::Usage, key: &str, value: Option<String>) {
        if let Some(range) = usage.attrs.get(key) {
            self.replace(code, range.clone(), value.map(|s| format!("{key}={s}")).unwrap_or_default());
        } else if let Some(value) = value {
            let at = usage.insert_at;
            let content = if code[..at].ends_with(char::is_whitespace) { format!("{key}={value} ") } else { format!(" {key}={value}") };
            self.replace(code, at..at, content);
        }
    }

    fn effect_prop(
        &mut self,
        code: &str,
        usage: &sheet_jsx::Usage,
        key: &str,
        value: Option<String>,
        inserted: &mut Vec<String>,
    ) {
        let prop_key = crate::effect_ui::obj_key(key);
        if let Some(range) = usage.attrs.get(key) {
            if let Some(val) = value {
                self.replace(code, range.clone(), format!("{prop_key}: {val}"));
            } else {
                // Remove property and any immediate trailing comma/whitespace.
                let rest = code[range.end..].trim_start();
                let end = rest.strip_prefix(',').map_or(range.end, |after| code.len() - after.trim_start().len());
                self.replace(code, range.start..end, String::new());
            }
        } else if let Some(val) = value {
            inserted.push(format!("{prop_key}: {val}"));
        }
    }

    fn flush_effect_props(&mut self, code: &str, usage: &sheet_jsx::Usage, inserted: &[String]) {
        if inserted.is_empty() {
            return;
        }
        let at = usage.insert_at;
        let joined = inserted.join(", ");
        if !code[at..].starts_with('}') {
            self.replace(code, at..at, format!(", {{ {joined} }}"));
            return;
        }
        let removed: BTreeSet<_> = self.edits.iter().filter(|edit| edit.after.is_empty()).map(|edit| edit.start_byte).collect();
        let last = usage.attrs.values().filter(|range| !removed.contains(&range.start)).map(|range| range.end).max();
        if let Some(end) = last {
            self.replace(code, end..end, format!(", {joined}"));
        } else {
            let start = usage.attrs.values().map(|range| range.start).min().unwrap_or(at);
            self.replace(code, start..start, joined);
        }
    }

    pub fn apply(&mut self, code: &str) -> Result<String, String> {
        if digest(code) != self.base_revision {
            return Err(format!("`{}` changed. Re-read the file instead of applying this patch.", self.path));
        }
        self.edits.sort_by_key(|edit| std::cmp::Reverse((edit.start_byte, edit.end_byte)));
        let mut result = code.to_string();
        let mut boundary = code.len();
        for edit in &self.edits {
            if edit.end_byte > boundary || code.get(edit.start_byte..edit.end_byte) != Some(edit.before.as_str()) {
                return Err("Overlapping source edits. Sync the definition and the usage separately.".into());
            }
            result.replace_range(edit.start_byte..edit.end_byte, &edit.after);
            boundary = edit.start_byte;
        }
        self.revision = digest(&result);
        Ok(result)
    }
}

pub fn digest(s: &str) -> String {
    format!("{:x}", Sha256::digest(s.as_bytes()))
}

fn fingerprint(value: &impl Serialize) -> Result<String, String> {
    serde_json::to_string(value).map(|s| digest(&s)).map_err(|e| e.to_string())
}

fn valid_hash(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit())
}

fn check_path(path: &str) -> Result<(), String> {
    if path.len() > 1024 || path.contains([':', '\\']) || path.chars().any(char::is_control)
        || path.split('/').any(|s| matches!(s, "" | "." | ".." | "~"))
    {
        return Err("Use a repository-relative source path, e.g. `src/ui/Button.tsx`.".into());
    }
    Ok(())
}

fn check_location(repository: Option<&str>, path: &str, symbol: &str, revision: &str) -> Result<(), String> {
    check_path(path)?;
    if let Some(repo) = repository {
        check_path(repo)?;
    }
    if symbol.is_empty() || symbol.len() > 200 || !symbol.bytes().all(|c| c.is_ascii_alphanumeric() || b"_$".contains(&c))
        || !valid_hash(revision)
    {
        return Err("Use a component symbol and a SHA-256 revision from the current source file.".into());
    }
    Ok(())
}

impl ComponentLink {
    fn input(&self, component_id: &str, code: &str) -> crate::jsx::Import {
        crate::jsx::Import {
            symbol: self.symbol.clone(), code: code.into(), repository: self.repository.clone(), path: Some(self.path.clone()),
            component_id: Some(component_id.into()), base_revision: Some(self.revision.clone()),
            dependencies: self.dependencies.clone(), defaults: self.defaults.clone(), options: self.options.clone(),
            ..Default::default()
        }
    }

    pub(crate) fn validate(&self) -> Result<(), String> {
        check_location(self.repository.as_deref(), &self.path, &self.symbol, &self.revision)?;
        if !valid_hash(&self.baseline) {
            return Err("Use the baseline from the last component import.".into());
        }
        Ok(())
    }
}

impl Component {
    pub fn source(&self) -> Option<&ComponentLink> {
        self.program.as_ref()?.source.as_ref()
    }
}

impl UsageLink {
    pub(crate) fn validate(&self) -> Result<(), String> {
        check_location(self.repository.as_deref(), &self.path, &self.owner, &self.revision)?;
        check_location(self.repository.as_deref(), &self.path, &self.tag, &self.revision)?;
        Ok(())
    }

    pub(crate) fn same_usage(&self, other: &Self) -> bool {
        self.repository == other.repository && self.path == other.path && self.owner == other.owner
            && self.tag == other.tag && self.key == other.key
    }

    fn locate(&self, code: &str) -> Result<sheet_jsx::Usage, String> {
        sheet_jsx::usage(code, &self.owner, &self.tag, self.key.as_deref())
    }
}

impl Document {
    pub fn component_fingerprint(&self, component: &Component) -> Result<String, String> {
        let root = component.template_root_ids.first().ok_or("The component has no root.")?;
        let mut nodes = BTreeMap::new();
        let mut nested = BTreeMap::new();
        for id in self.component_parts(root) {
            let node = self.nodes.get(&id).ok_or("The component template is missing a layer.")?;
            if let Some(i) = self.instance_rooted_at(&id) {
                let slots = if i.populated { Some(self.slot_digests(i)?) } else { None };
                nested.insert(id, (node.parent_id(), node.order(), &i.component_id, &i.props, &i.overrides, slots));
            } else {
                nodes.insert(id, node);
            }
        }
        let program = component.program.as_ref().map(|p| (&p.parts, &p.optional, &p.aliases));
        let rules = component.stylesheet_id.as_ref().and_then(|id| self.stylesheets.get(id)).map(|s| s.ordered_rules());
        fingerprint(&(&component.props, program, nodes, nested, rules))
    }

    pub(crate) fn slot_digests(&self, instance: &Instance) -> Result<BTreeMap<String, String>, String> {
        let component = self.components.get(&instance.component_id).ok_or("The component is missing.")?;
        let index = self.index();
        let mut slots = BTreeMap::new();
        for p in &component.props {
            let PropKind::Slot { target } = &p.kind else { continue };
            let live = self.bound_clone(&instance.id, target).ok_or_else(|| format!("`{}` has no slot layer.", p.name))?;
            let content: Vec<_> = index.children(&live).iter().map(|id| self.portable_node_html(id)).collect();
            slots.insert(p.name.clone(), fingerprint(&content)?);
        }
        Ok(slots)
    }

    pub(crate) fn has_local_slots(&self, instance: &Instance) -> bool {
        let Some(c) = self.components.get(&instance.component_id) else { return true };
        let index = self.index();
        let origin = self.enclosing_instance(instance).map(|(_, template)| template).filter(|t| t.populated);
        c.slot_targets().any(|target| {
            let Some(live) = self.bound_clone(&instance.id, target) else { return true };
            let slot = origin.and_then(|i| self.bound_clone(&i.id, target)).unwrap_or_else(|| target.to_owned());
            let body = |id: &str| index.children(id).iter().map(|k| self.portable_node_html(k)).collect::<Vec<_>>();
            body(&slot) != body(&live)
        })
    }

    pub fn link_usage(&self, input: &LinkUsage) -> Result<Vec<Operation>, String> {
        let instance = self.instances.get(&input.instance_id).ok_or("Select an existing instance to link.")?;
        if self.template_owner(&instance.root_id).is_some() {
            return Err("Link a placed instance, not a template placeholder.".into());
        }
        if self.enclosing_instance(instance).is_some() {
            return Err("This nested call belongs to a shared definition. Link the enclosing usage or edit the shared component instead.".into());
        }
        let component = self.components.get(&instance.component_id).ok_or("The component is missing.")?;
        let source = component.source().ok_or("Import the component with a repository-relative path before linking its usage.")?;
        let mut link = UsageLink {
            repository: source.repository.clone(), path: input.path.clone(), owner: input.owner.clone(),
            tag: input.tag.clone().unwrap_or_else(|| source.symbol.clone()), key: input.key.clone(),
            revision: digest(&input.code), props: instance.props.clone(), slots: self.slot_digests(instance)?,
        };
        link.validate()?;
        if link.path == source.path && link.revision != source.revision {
            return Err("The definition and usage are in the same file but at different revisions. Refresh the definition first.".into());
        }
        let usage = link.locate(&input.code)?;
        if link.key.is_none() {
            link.key = usage.literals.get("key").cloned().and_then(PropValue::from_jsx).map(|v| v.display());
        }
        if let Some(old) = &instance.source {
            if !old.same_usage(&link) {
                return Err("The instance already points to a different call site. Unlink it explicitly first.".into());
            }
            if old.revision == link.revision {
                return Ok(Vec::new());
            }
            if input.base_revision.as_ref() != Some(&old.revision) || old.props != instance.props || old.slots != link.slots {
                return Err("Both the usage and its canvas instance may have changed. Resolve local edits and pass the previous baseRevision.".into());
            }
        }
        let mut changes = BTreeMap::new();
        for p in &component.props {
            if matches!(p.kind, PropKind::Slot { .. }) { continue }
            let next = if let Some(literal) = usage.literals.get(&p.name) {
                PropValue::from_jsx(literal.clone())
            } else if usage.attrs.contains_key(&p.name) {
                continue;
            } else {
                None
            };
            if let Some(value) = &next {
                component.check_value(&p.name, value)?;
                link.props.insert(p.name.clone(), value.clone());
            } else {
                link.props.remove(&p.name);
            }
            if instance.props.get(&p.name) != next.as_ref() && (instance.source.is_some() || !instance.props.contains_key(&p.name)) {
                changes.insert(p.name.clone(), next);
            }
        }
        let mut ops = Vec::new();
        if !changes.is_empty() {
            ops.push(Operation::InstanceSetProps { instance_id: instance.id.clone(), props: changes });
        }
        ops.push(Operation::InstanceSetSource { instance_id: instance.id.clone(), source: Some(Box::new(link)) });
        Ok(ops)
    }

    fn patch_usage(&self, inst: &Instance, link: &UsageLink, code: &str, request: &Sync) -> Result<FilePatch, String> {
        let mut file = FilePatch::new(&link.path, &link.revision, code)?;
        let usage = link.locate(code)?;
        let is_effect_ui = usage.effect_helper.is_some();
        let mut inserted_effect_props = Vec::new();
        let component = &self.components[&inst.component_id];
        if request.scope == Scope::Variant {
            let (name, value) = request.variant()?;
            if usage.attrs.contains_key(name) && !usage.literals.contains_key(name) {
                return Err(format!("`{name}` is computed at the call site. Update its input in code instead."));
            }
            if is_effect_ui {
                file.effect_prop(code, &usage, name, Some(crate::effect_ui::ts_value(&PropValue::Text(value.into()))), &mut inserted_effect_props);
                file.flush_effect_props(code, &usage, &inserted_effect_props);
            } else {
                file.attribute(code, &usage, name, Some(crate::code::jsx_value(&PropValue::Text(value.into()))));
            }
            return Ok(file);
        }
        if inst.overrides.iter().any(|(id, value)| value.placement(*id == inst.root_id).as_ref() != Some(value)) {
            return Err("This instance has visual or unexposed text overrides. Promote them to a variant or the component, or reset them before syncing this usage.".into());
        }
        for key in inst.props.keys().chain(link.props.keys()).collect::<BTreeSet<_>>() {
            if inst.props.get(key) == link.props.get(key) { continue }
            if component.prop(key).is_none() {
                return Err(format!("`{key}` no longer exists. Review the component interface before syncing."));
            }
            if usage.attrs.contains_key(key) && !usage.literals.contains_key(key) {
                return Err(format!("`{key}` is a dynamic expression in {}. Update the expression in code instead of replacing it with a literal.", link.path));
            }
            if is_effect_ui {
                file.effect_prop(code, &usage, key, inst.props.get(key).map(crate::effect_ui::ts_value), &mut inserted_effect_props);
            } else {
                file.attribute(code, &usage, key, inst.props.get(key).map(crate::code::jsx_value));
            }
        }
        for (name, hash) in self.slot_digests(inst)? {
            if link.slots.get(&name) == Some(&hash) { continue }
            if !request.include_slots {
                return Err(format!("Slot `{name}` changed. Review its original children and use includeSlots to propose replacing them."));
            }
            let Some(PropKind::Slot { target }) = component.prop(&name).map(|p| &p.kind) else { continue };
            let live = self.bound_clone(&inst.id, target).ok_or("Missing slot target.")?;
            if let Some(helper) = &usage.effect_helper {
                let body = self.slot_effect_ui(&live, helper)?;
                file.effect_prop(code, &usage, &name, Some(body), &mut inserted_effect_props);
            } else {
                let body = self.slot_jsx(&live)?;
                if name == "children" && let Some(children) = &usage.children {
                    file.replace(code, children.clone(), if body.is_empty() { "{<></>}".into() } else { format!("\n{body}") });
                } else {
                    file.attribute(code, &usage, &name, Some(format!("{{<>{body}</>}}")));
                }
            }
        }
        if is_effect_ui {
            file.flush_effect_props(code, &usage, &inserted_effect_props);
        }
        Ok(file)
    }
}

impl Sync {
    fn variant(&self) -> Result<(&str, &str), String> {
        let name = self.variant_name.as_deref().unwrap_or("variant");
        let value = self.variant_value.as_deref().ok_or("Supply the variantValue, for example `tile`.")?;
        if !crate::components::valid_prop_name(name) || value.is_empty() || value.len() > 64 || !value.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')) {
            return Err("Use a camelCase variant name and a short CSS-safe option.".into());
        }
        Ok((name, value))
    }
}

impl Preview {
    pub fn confirm(self, applied_files: &BTreeMap<String, String>) -> Result<Vec<Operation>, String> {
        if applied_files.len() != self.files.len() || self.files.iter().any(|patch| {
            applied_files.get(&patch.path).is_none_or(|code| digest(code) != patch.revision)
        }) {
            return Err("The files do not match the reviewed patch. Re-read the changed files and preview again before updating the links.".into());
        }
        Ok(self.operations)
    }
}

impl Document {
    pub fn preview_component_sync(&self, request: &Sync) -> Result<Preview, String> {
        if request.scope == Scope::Instance && request.proposed_definition.is_some() {
            return Err("A usage-only sync cannot replace a definition. Choose the component or variant scope instead.".into());
        }
        let inst = request.instance_id.as_ref().map(|id| self.instances.get(id).ok_or("No such instance. Read getSelection first.")).transpose()?;
        let component_id = request.component_id.as_ref().or_else(|| inst.map(|i| &i.component_id)).ok_or("Supply componentId or instanceId.")?;
        let component = self.components.get(component_id).ok_or("The component is missing. Read listComponents first.")?;
        if inst.is_some_and(|i| i.component_id != *component_id) {
            return Err("The instance does not use that component.".into());
        }
        let source = component.source().ok_or("No source linked. Write the definition from getComponent to the project, then link it with importComponent.")?;
        if request.scope == Scope::Variant {
            let (name, choice) = request.variant()?;
            if component.prop(name).is_some_and(|p| matches!(&p.kind, PropKind::Variant { options, .. } if options.iter().any(|s| s == choice))
                || matches!(&p.kind, PropKind::String { default } if default == choice)) {
                return Err(format!("`{name}={choice}` already exists. Choose a new variant to avoid changing other uses."));
            }
            for other in self.instances.values().filter(|i| i.component_id == *component_id) {
                if self.effective_props(other)?.get(name).and_then(PropValue::as_text) == Some(choice) {
                    return Err(format!("Another instance already uses `{name}={choice}`. Choose a new option."));
                }
            }
        }
        let mut files = Vec::new();
        let mut operations = Vec::new();
        let mut updated = BTreeMap::new();
        if request.scope != Scope::Instance {
            files.push(self.patch_definition(component, inst, request)?);
        }
        let mut inputs = BTreeMap::new();
        if request.scope != Scope::Instance {
            inputs.insert(source.path.clone(), request.code.as_str());
        }
        if request.scope != Scope::Component {
            let instance = inst.ok_or("Specify the instanceId of the usage to change.")?;
            let link = instance.source.as_ref().ok_or("This instance has no linked call site. Use linkComponentUsage first.")?;
            let code = if request.scope == Scope::Instance || link.path == source.path {
                request.code.as_str()
            } else {
                request.usage_code.as_deref().ok_or("Provide usageCode for the file containing the instance.")?
            };
            inputs.insert(link.path.clone(), code);
            let patch = self.patch_usage(instance, link, code, request)?;
            if let Some(same) = files.iter_mut().find(|f| f.path == patch.path) {
                same.edits.extend(patch.edits);
            } else {
                files.push(patch);
            }
        }
        files.retain(|file| !file.edits.is_empty());
        for file in &mut files {
            updated.insert(file.path.clone(), file.apply(inputs[&file.path])?);
        }
        if request.scope != Scope::Instance {
            let next = updated.get(&source.path).ok_or("The proposed definition is unchanged.")?;
            let mut input = source.input(component_id, next);
            input.reviewed_baseline = Some(self.component_fingerprint(component)?);
            if request.scope == Scope::Variant {
                let (name, value) = request.variant()?;
                let next_def = sheet_jsx::parse(next, &source.symbol)?;
                if (component.prop(name).is_none() || input.options.contains_key(name))
                    && next_def.props.iter().any(|p| p.name == name && matches!(p.kind, sheet_jsx::Kind::Text | sheet_jsx::Kind::Auto)) {
                    let options = input.options.entry(name.into()).or_insert_with(|| vec!["default".into()]);
                    if !options.iter().any(|v| v == value) {
                        options.push(value.into());
                    }
                }
            }
            let plan = self.import_component(&input)?;
            operations.extend(plan.operations);
            if let Some(instance) = inst {
                if request.scope == Scope::Variant {
                    let (name, value) = request.variant()?;
                    operations.push(Operation::InstanceSetProps {
                        instance_id: instance.id.clone(), props: [(name.to_owned(), Some(PropValue::Text(value.into())))].into(),
                    });
                }
                for (id, value) in &instance.overrides {
                    if let Some(keep) = value.placement(id == &instance.root_id) {
                        if *value != keep {
                            operations.push(Operation::InstanceSetOverride { instance_id: instance.id.clone(), id: id.clone(), value: keep });
                        }
                    } else {
                        operations.push(Operation::InstanceClearOverride { instance_id: instance.id.clone(), id: id.clone() });
                    }
                }
            }
        }
        for file in &files {
            let before = inputs[&file.path];
            let after = &updated[&file.path];
            for c in self.components.values() {
                let Some(link) = c.source() else { continue };
                if link.repository != source.repository || file.path != link.path || file.base_revision != link.revision
                    || (c.id == *component_id && request.scope != Scope::Instance)
                { continue }
                let a = sheet_jsx::function_range(before, &link.symbol)?;
                let b = sheet_jsx::function_range(after, &link.symbol)?;
                if before[a] != after[b] {
                    return Err(format!("The edit would also change linked definition `{}`. Refresh it explicitly instead.", link.symbol));
                }
                let mut program = c.program.clone();
                if let Some(s) = program.as_mut().and_then(|p| p.source.as_mut()) {
                    s.revision.clone_from(&file.revision);
                }
                operations.push(Operation::ComponentSetProgram { id: c.id.clone(), program });
            }
            for other in self.instances.values() {
                let Some(link) = &other.source else { continue };
                if link.repository != source.repository || file.path != link.path || file.base_revision != link.revision { continue }
                let selected = inst.is_some_and(|i| i.id == other.id) && request.scope != Scope::Component;
                let new_usage = link.locate(after)?;
                let mut refreshed = link.clone();
                if selected && request.scope == Scope::Instance {
                    refreshed.props.clone_from(&other.props);
                    refreshed.slots = self.slot_digests(other)?;
                } else if selected {
                    let (name, value) = request.variant()?;
                    refreshed.props.insert(name.into(), PropValue::Text(value.into()));
                } else if before[link.locate(before)?.range] != after[new_usage.range] {
                    return Err(format!("The change would affect another linked usage in {}. Sync that usage separately.", link.owner));
                }
                refreshed.revision.clone_from(&file.revision);
                operations.push(Operation::InstanceSetSource { instance_id: other.id.clone(), source: Some(refreshed) });
            }
        }
        let result = self.apply(&crate::Transaction::new("Review code sync", operations.clone())).map_err(|e| e.to_string())?;
        if let Some(instance) = inst && request.scope != Scope::Instance {
            for (id, value) in &instance.overrides {
                let matches = match value {
                    Override::Text { text } => matches!(result.document.nodes.get(id), Some(crate::Node::Text(t)) if t.text == *text),
                    Override::CustomProperties { properties } | Override::Attributes { properties, .. } => {
                        result.document.element(id).is_some_and(|e| {
                            properties.iter().all(|(k, v)| e.styles.get(k.as_str()) == v.as_ref())
                            && !matches!(value, Override::Attributes { attributes, .. } if attributes.iter().any(|(k, v)| e.attributes.get(k.as_str()) != v.as_ref()))
                        })
                    }
                };
                if !matches {
                    return Err(format!("The definition would lose edits on `{id}`. Review the proposed JSX before syncing."));
                }
            }
        }
        Ok(Preview { scope: request.scope, component_id: component_id.clone(), repository: source.repository.clone(), files, operations })
    }
}
