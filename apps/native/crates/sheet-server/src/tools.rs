//! Native operation handlers. Public MCP names and flat arguments are routed by `tool_catalog`.

use std::cell::OnceCell;
use std::collections::BTreeMap;
use std::sync::Arc;

use serde_json::{Value, json};
use sheet_db::{Applied, Db, DesignHead, DesignLookup, Listing, now_ms};
use sheet_model::frames::{DeviceFrame, FRAME_PRESET_GROUPS, FrameSpec, NEW_FRAME_SIZE, PageSpec, find_preset, frame_node_from_preset, page_node, status};
use sheet_model::{Document, Node, Operation, Transaction};

use sheet_render::ImageFormat;

use crate::budget;
use crate::canvas_tools::{check_selection_args, discovery, selection_guard};
use crate::presence::{Activity, Agent, Commit, FramePlacement, Intent, Phase, Presence, Target as CanvasTarget};
use crate::tool_catalog::{accepts_field, is_read_only};

mod icons;

fn device_json(device: DeviceFrame, scale: f64) -> Value {
    let inset = |px: f32| (f64::from(px) * scale).round();
    json!({
        "id": device.id,
        "platform": if device.android() { "Android" } else { "iOS" },
        "safeArea": { "top": inset(device.safe_top), "bottom": inset(device.safe_bottom), "left": 0, "right": 0 },
    })
}

/// Optional overrides travel on the same node.insert as the frame. Later edits can
/// patch individual attributes without replacing any content.
fn configure_bar(node: &mut Node, options: &Value) -> Result<(), ToolError> {
    let (Some(_), Node::Element(frame)) = (DeviceFrame::of(node).filter(|d| d.is_phone()), node) else {
        return Err(ToolError("Choose a phone preset to set `statusBar`. Nothing was inserted.".into()));
    };
    let options = options.as_object().ok_or("Pass statusBar as an object with time, battery, signal, wifi or tone.")?;
    for (name, value) in options {
        let (key, value) = match name.as_str() {
            "time" => (status::TIME, value.as_str().map(str::to_owned)),
            "battery" => (status::BATTERY, value.as_u64().map(|n| n.to_string())),
            "signal" => (status::SIGNAL, value.as_u64().map(|n| n.to_string())),
            "wifi" => (status::WIFI, value.as_bool().map(|on| if on { "on".into() } else { "off".into() })),
            "tone" => (status::TONE, value.as_str().map(str::to_owned)),
            _ => return Err(ToolError(format!("Unknown statusBar field `{name}`. Use time, battery, signal, wifi or tone."))),
        };
        let Some(value) = value.filter(|v| status::valid(key, v)) else {
            return Err(ToolError(format!("Invalid statusBar.{name}. Use H:MM (0:00–23:59), battery 0–100, signal 0–4, wifi true/false or tone auto/light/dark. Nothing was inserted.")));
        };
        frame.attributes.insert(key.into(), value);
    }
    Ok(())
}

pub struct ToolError(pub String);

impl<E: std::fmt::Display> From<E> for ToolError {
    fn from(e: E) -> Self {
        ToolError(e.to_string())
    }
}

pub(crate) type Out = Result<Value, ToolError>;

pub(crate) fn str_arg<'a>(args: &'a Value, k: &str) -> Result<&'a str, ToolError> {
    args.get(k)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ToolError(format!("`{k}` is required (a non-empty string). Nothing was changed.")))
}

pub(crate) fn opt_str<'a>(args: &'a Value, k: &str) -> Option<&'a str> {
    args.get(k).and_then(Value::as_str).filter(|s| !s.is_empty())
}

fn check_write_args(name: &str, args: &Value) -> Result<(), ToolError> {
    if is_read_only(name) { return Ok(()) }
    let mut destinations = 0;
    for key in ["expectedRevision", "dryRun", "checkOverflowIn", "idempotencyKey", "transactionId", "replaceId", "parentId", "pageId"] {
        let Some(value) = args.get(key) else { continue };
        if !accepts_field(name, key) {
            return Err(ToolError(format!("`{name}` does not support `{key}`. Check tools/list before retrying. Nothing was changed.")));
        }
        match key {
            "expectedRevision" => {
                if value.as_i64().is_none_or(|v| v < 0) {
                    return Err(ToolError(format!("Pass `{key}` as a non-negative integer. Nothing was changed.")));
                }
            }
            "dryRun" if !value.is_boolean() => return Err(ToolError("Pass `dryRun` as true or false. Nothing was changed.".into())),
            "dryRun" => {}
            "checkOverflowIn" if args["dryRun"] != true => {
                return Err(ToolError("checkOverflowIn requires dryRun:true. Nothing was changed.".into()));
            }
            _ => {
                let id = str_arg(args, key)?;
                if id.trim().is_empty() || key == "idempotencyKey" && id.chars().count() > 256 {
                    return Err(ToolError(format!("Pass a non-blank `{key}` (retry keys allow up to 256 characters). Nothing was changed.")));
                }
                if matches!(key, "replaceId" | "parentId" | "pageId") { destinations += 1; }
            }
        }
    }
    if destinations > 1 {
        return Err(ToolError("Choose only one destination: `parentId`, `pageId` or `replaceId`. Nothing was inserted.".into()));
    }
    Ok(())
}


/// Only the macOS app bundle declares the URL handler. A standalone server or a
/// development build may also be using a completely different local library.
fn with_open_info(design: &str, mut value: Value) -> Value {
    let shortcut = if cfg!(target_os = "macos") { "⌘K" } else { "Ctrl+K" };
    let app = crate::APP_NAME;
    value["openHint"] = json!(format!("In {app}, press {shortcut} and paste the design ID or name."));
    static BUNDLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if *BUNDLED.get_or_init(|| {
        let binary = if cfg!(debug_assertions) { "Contents/MacOS/sheet" } else { "Contents/MacOS/Sheet" };
        cfg!(target_os = "macos") && std::env::current_exe().is_ok_and(|exe| exe.ends_with(binary))
    }) {
        value["openUrl"] = json!(format!("{}{design}", crate::DESIGN_URL_PREFIX));
    }
    value
}

pub fn iso(ms: i64) -> String {
    // RFC 3339 in UTC without a date crate: days from the epoch by the civil-from-days algorithm.
    let secs = ms.div_euclid(1000);
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.{:03}Z", rem / 3600, rem % 3600 / 60, rem % 60, ms.rem_euclid(1000))
}

/// Share the same revision-checked snapshots as the editor and the writer.
pub(crate) fn load(db: &Db, design: &str) -> Result<(Arc<Document>, i64), ToolError> {
    Ok(db.current_design(design).map(|(s, doc)| (doc, s.revision))?)
}

/// Clients set up for older releases may still name a draft. Never let such a
/// call reach the design itself.
pub(super) fn refuse_draft(args: &Value) -> Result<(), ToolError> {
    if args.get("draftId").is_none_or(Value::is_null) {
        return Ok(());
    }
    Err(ToolError("Sheet has no drafts. Omit `draftId` to work on the design, or use a Git branch of its project to keep work apart. Nothing was changed.".into()))
}

/// A result carrying this key is sent as these MCP content blocks (an image, then text)
/// rather than as one JSON text block.
pub const CONTENT_KEY: &str = "$content";



/// A file name from a design name, as the TS export names its downloads.
fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.to_lowercase().chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    let s: String = out.trim_matches('-').chars().take(60).collect();
    let s = s.trim_end_matches('-').to_owned();
    if s.is_empty() { "design".into() } else { s }
}

pub(crate) fn design_images(db: &Db, doc: &Arc<Document>) -> sheet_render::Images {
    let library = db.database_path().map(std::path::Path::to_path_buf);
    let source: sheet_render::AssetSource = if let Some(path) = library.clone() {
        // An incremental layout often needs no local assets at all. Resolve
        // the allowlist once, on first use, against exactly this revision.
        let doc = doc.clone();
        let ids = std::sync::OnceLock::<std::collections::HashSet<String>>::new();
        // Opening a connection parses the whole schema, so one serves every asset of the request.
        let reader = std::sync::Mutex::new(None::<Db>);
        Arc::new(move |id| {
            let allowed = ids.get_or_init(|| sheet_render::asset_ids_in(&doc).into_iter().collect());
            if !allowed.contains(id) { return None; }
            let mut reader = reader.lock().unwrap_or_else(|e| e.into_inner());
            if reader.is_none() { *reader = Db::open_assets(&path).ok(); }
            reader.as_ref()?.asset_bytes(id).ok().flatten().map(|(_, bytes)| bytes)
        })
    } else {
        // Snapshot the design's asset bytes while this connection is available.
        let assets: std::collections::HashMap<String, Vec<u8>> =
            sheet_render::asset_ids_in(doc).into_iter().filter_map(|id| db.asset_bytes(&id).ok().flatten().map(|(_, b)| (id, b))).collect();
        Arc::new(move |id| assets.get(id).cloned())
    };
    // Both layout and painting must treat paths in authored markup as untrusted.
    let images = sheet_render::Images::web(source);
    match library {
        Some(path) => images.guarded(move |src| Db::is_guest_source(&path, src)),
        None => images,
    }
}

fn icon_variant(args: &Value) -> Result<Option<sheet_icons::Variant>, ToolError> {
    let Some(v) = args.get("variant") else { return Ok(None) };
    v.as_str().and_then(sheet_icons::Variant::parse).map(Some)
        .ok_or_else(|| ToolError(format!("`variant` must be thin, light, regular, bold, fill or duotone, not {v}. Nothing was changed.")))
}

fn no_stroke(library: sheet_icons::Library) -> String {
    format!("{} icons have no strokeWidth; pass variant (thin, light, regular or bold) instead. Nothing was changed.", library.label())
}

/// An icon option the schema bounds: `(0, max]`.
fn icon_number(args: &Value, key: &str, max: f64, verb: &str) -> Result<Option<f64>, ToolError> {
    let Some(value) = args.get(key) else { return Ok(None) };
    value.as_f64().filter(|n| *n > 0.0 && *n <= max).map(Some).ok_or_else(|| {
        ToolError(format!("Pass `{key}` as a number above 0 and up to {max}, not {value}. {verb}"))
    })
}

/// An icon colour as CSS accepts it, including a `var(--token)` reference; anything else
/// would be written into `color` as-is.
fn icon_color(args: &Value, verb: &str) -> Result<Option<String>, ToolError> {
    let Some(value) = args.get("color").filter(|v| !v.is_null()) else { return Ok(None) };
    let color = value.as_str().map(str::trim).filter(|s| !s.is_empty());
    let token = color.is_some_and(|c| c.strip_prefix("var(--").and_then(|rest| rest.strip_suffix(')')).is_some_and(sheet_model::variables::valid_name));
    if !color.is_some_and(|c| sheet_css::color::parse_color(c).is_some()) && !token {
        return Err(ToolError(format!("Pass `color` as a CSS color (a hex value, rgb(), hsl(), oklch() or color name) or a token reference like var(--ink), not {value}. {verb}")));
    }
    Ok(color.map(str::to_owned))
}

/// Renders the capture `args` asks for (rootId, width, pixelRatio).
/// Where an icon goes: `parentId`, else the `pageId` root, else Page 1's only top-level frame
/// (refused when there are several), else top level beside the page's other objects; with the
/// free spot it takes when it is top level.
fn icon_place(doc: &Document, args: &Value) -> Result<(Option<String>, Option<(f64, f64)>), ToolError> {
    let parent = match (opt_str(args, "parentId"), opt_str(args, "pageId")) {
        (Some(p), _) => {
            if doc.element(p).is_none() {
                return Err(ToolError(format!("Parent \"{p}\" is not an element in this design. Nothing was inserted.")));
            }
            Some(p.to_owned())
        }
        (None, Some(page)) if doc.is_page_node(page) => Some(page.to_owned()),
        (None, Some(page)) => return Err(ToolError(format!("`{page}` is not a page of this design; call listPages for page ids. Nothing was inserted."))),
        (None, None) => {
            let frames: Vec<_> = doc.visible_roots(&None).into_iter().filter(|id| doc.element(id).is_some()).collect();
            if frames.len() > 1 {
                return Err(ToolError(format!("Page 1 has {} top-level frames. Pass parentId to say which frame the icon goes in. Nothing was inserted.", frames.len())));
            }
            frames.into_iter().next()
        }
    };
    let at = if parent.is_none() { Some(doc.free_frame_spot(None)) } else { None };
    Ok((parent, at))
}

/// Each mode with the variables it overrides: `{ dark: { bg: "#000" } }`.
fn modes_json(doc: &Document) -> Value {
    let modes: serde_json::Map<String, Value> = doc.modes().into_iter().map(|m| (m.clone(), json!(doc.mode_variables(&m)))).collect();
    Value::Object(modes)
}

fn variable_delta(before: &Value, after: &Value) -> Value {
    let (Some(old), Some(new)) = (before.as_object(), after.as_object()) else { return after.clone() };
    let mut delta = serde_json::Map::new();
    for (key, value) in new {
        if old.get(key) != Some(value) {
            delta.insert(key.clone(), variable_delta(&before[key], value));
        }
    }
    for key in old.keys().filter(|k| !new.contains_key(*k)) {
        delta.insert(key.clone(), Value::Null);
    }
    Value::Object(delta)
}

/// The document cut down to `root` and its descendants, so an agent editing one frame
/// does not read every other frame. Stylesheets, components and instances stay whole.
fn check_subtree_root(doc: &Document, root: &str) -> Result<(), ToolError> {
    if !doc.nodes.contains_key(root) {
        return Err(ToolError(format!("Node \"{root}\" is not in this design; omit rootId to read the whole document, or pass a pageId or frame id from it.")));
    }
    Ok(())
}



/// Where `exportDesign` may write: an absolute path in a folder that already exists.
pub(super) fn export_path(raw: &str) -> Result<std::path::PathBuf, ToolError> {
    let path = std::path::PathBuf::from(raw);
    if !path.is_absolute() {
        return Err(ToolError(format!("`path` must be absolute, not \"{raw}\". Nothing was exported.")));
    }
    match path.parent() {
        Some(dir) if dir.is_dir() => Ok(path),
        _ => Err(ToolError(format!("The folder for \"{raw}\" does not exist. Create it first, or pick another path. Nothing was exported."))),
    }
}

fn export_exists_error(path: &std::path::Path) -> ToolError {
    ToolError(format!(
        "{} already exists. Choose a new path or ask the user before replacing it with confirmed: true. Nothing was exported.",
        path.display()
    ))
}

pub(super) fn write_design_export(path: &std::path::Path, bytes: &[u8], confirmed: bool) -> Result<(), ToolError> {
    use std::io::{ErrorKind, Write};

    let failed = |e| ToolError(format!("Could not write the export to {} ({e}). Choose a file in a writable folder.", path.display()));
    // Create new files with create_new so we respect the process umask, work on
    // filesystems without exclusive rename (exFAT/FAT32), and never follow symlinks.
    match std::fs::OpenOptions::new().write(true).create_new(true).open(path) {
        Ok(mut file) => {
            if let Err(e) = file.write_all(bytes) {
                let _ = std::fs::remove_file(path);
                return Err(failed(e));
            }
            return Ok(());
        }
        Err(e) if e.kind() == ErrorKind::AlreadyExists && !confirmed => return Err(export_exists_error(path)),
        Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
        Err(e) => return Err(failed(e)),
    }
    let dir = path.parent().ok_or("Choose a filename in an existing folder. Nothing was exported.")?;
    let mut temp = tempfile::NamedTempFile::new_in(dir).map_err(failed)?;
    if let Ok(meta) = std::fs::symlink_metadata(path)
        && !meta.is_symlink()
    {
        let _ = temp.as_file().set_permissions(meta.permissions());
    }
    temp.write_all(bytes).map_err(failed)?;
    temp.persist(path).map_err(|e| failed(e.error))?;
    Ok(())
}

fn describe(a: &Activity, now: i64) -> String {
    let nodes = if a.node_ids.is_empty() { String::new() } else { format!(" on {}", a.node_ids.iter().take(8).map(String::as_str).collect::<Vec<_>>().join(", ")) };
    let state = match a.phase {
        Phase::Running => format!("{} now", a.tool),
        Phase::Complete => format!("{} {}s ago", a.tool, (now - a.at_ms) / 1000),
        Phase::Failed => format!("{} failed {}s ago", a.tool, (now - a.at_ms) / 1000),
    };
    format!("{}: {state}{nodes}", a.agent.name)
}

/// What a result says about the other agents in a design.
pub(crate) struct Company {
    pub roster: String,
    /// The nodes this call changed that another agent had edited.
    pub crossed: Vec<String>,
}

impl std::fmt::Display for Company {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Also working in this design: {}.", self.roster)?;
        if !self.crossed.is_empty() {
            write!(
                f,
                " This change crossed another agent's work: {}. It was applied. Re-read those nodes with getWebDocument, check you did not overwrite its work, and ask the user before editing them again.",
                self.crossed.join("; ")
            )?;
        }
        Ok(())
    }
}

pub struct Ctx<'a> {
    pub(super) pages: &'a crate::canvas_layout::PageCache,
    pub(super) screenshots: &'a crate::screenshots::Screenshots,
    pub db: &'a Db,
    /// Where this process serves HTTP, for links; `None` over stdio.
    pub addr: Option<std::net::SocketAddr>,
    pub agent: &'a Agent,
    pub presence: &'a Presence,
}

pub(crate) struct Call<'a> {
    ctx: &'a Ctx<'a>,
    commit: OnceCell<Commit>,
    id: Option<u64>,
    chat_turn: Option<String>,
}

impl<'a> std::ops::Deref for Call<'a> {
    type Target = Ctx<'a>;
    fn deref(&self) -> &Self::Target { self.ctx }
}

/// A project import can have real layers at its initial revision.
pub(crate) fn is_blank(doc: &Document, revision: i64) -> bool {
    revision == 0 && !doc.differs(&Document::empty("", &doc.name, 0.))
}

/// Clients can defer discovery or omit the server instructions. Keep this
/// hint to a single confirmed blank target, never a whole list of them.
fn blank_canvas(value: &mut Value) {
    value["blank"] = json!(true);
    value["next"] = json!(concat!(
        "Only Page 1, empty. For a new screen use this ID and revision directly in ",
        "writeHtml({designId,expectedRevision,html,preview:'final'}). Omit pageId. ",
        "Compose one sized root with shared <style>. Use system-ui for system text, ",
        "<sheet-icon name='search'/> for Lucide icons and simple inline SVG for original art. ",
        "For phones add preset and fill the frame. iPhone 18 Pro 402×874 safe top/bottom 62/34, ",
        "Google Pixel 11 412×924 safe 60/24. Status bar included. Inspect the returned PNG."
    ));
}

impl Ctx<'_> {
    #[cfg(test)]
    pub(crate) fn call(&self, name: &str, args: &Value) -> Out {
        Call { ctx: self, commit: OnceCell::new(), id: None, chat_turn: None }.execute(name, args)
    }

    fn list_designs(&self, mut list: Vec<DesignHead>, compact: bool) -> Value {
        let now = now_ms();
        let single = list.len() == 1;
        list.sort_by_key(|d| d.created_at);
        Value::Array(list.into_iter().map(|d| {
            let agents: Vec<String> = self.presence.in_design(&d.id, now).into_iter()
                .filter(|a| a.agent.session != self.agent.session).map(|a| a.agent.name.clone()).collect();
            let mut entry = json!({ "id": d.id, "name": d.name, "revision": d.revision });
            if !compact { entry["updatedAt"] = json!(iso(d.updated_at)); }
            if !compact || !agents.is_empty() { entry["agents"] = json!(agents); }
            if let Ok(Some(files)) = self.db.design_files(&d.id) {
                entry["project"] = json!(files.root);
                entry["files"] = json!(files.path());
            }
            if compact { return entry; }
            // `db.get` rather than `load`: listing must not evict active snapshots.
            if d.revision == 0 && self.db.get(&d.id).is_ok_and(|r| r.document.name == d.name
                && is_blank(&r.document, r.summary.revision)) {
                if single { blank_canvas(&mut entry); } else { entry["blank"] = json!(true); }
            }
            // Keep the deep link, not the per-row instructions.
            let mut entry = with_open_info(&d.id, entry);
            if let Some(entry) = entry.as_object_mut() { entry.remove("openHint"); }
            entry
        }).collect())
    }

    fn writer(&self) -> String {
        match &self.agent.chat {
            Some(tag) => format!("{}#{tag}", self.agent.name),
            None => self.agent.name.clone(),
        }
    }

    /// Applies `tx` to the target at `expected`.
    pub(crate) fn apply_target_as(&self, design: &str, expected: i64, tx: &Transaction, receipt: Option<sheet_db::Receipt<'_>>, author: &str) -> Result<(Applied, Option<Arc<Document>>), ToolError> {
        let db = self.db;
        let before = db.snapshot_at(design, expected).or_else(|| {
            load(db, design).ok().filter(|(_, revision)| *revision == expected).map(|(doc, _)| doc)
        });
        let mut applied = db.apply_canvas(design, expected, tx, author, receipt)?;
        if let (Some(before), Applied::Applied { document, changed, .. }) = (before.as_ref(), &mut applied) {
            changed.retain(|id| before.nodes.get(id) != document.nodes.get(id));
            if tx.operations.iter().all(|op| matches!(op, Operation::NodePatch { .. })) {
                self.pages.inherit_frame(before, document, changed);
            }
        }
        Ok((applied, before))
    }


    #[cfg(test)]
    pub(crate) fn apply_ops(&self, design: &str, expected: i64, label: &str, ops: Vec<Operation>) -> Result<(i64, Vec<String>), ToolError> {
        ops_outcome(self.apply_target_as(design, expected, &Transaction::new(label, ops), None, &self.writer())?.0)
    }

    pub(crate) fn duplicate(&self, design: &str, revision: i64, mut result: Value) -> Out {
        let current = self.db.revision(design)?;
        result["duplicate"] = json!(true);
        result["revision"] = json!(revision);
        result["originalRevision"] = json!(revision);
        result["currentRevision"] = json!(current);
        if result["applied"] == false { return Ok(result); }
        result["applied"] = json!(true);
        result["changedNodeIds"] = json!([]);
        if result.get("rootIds").is_some() { result["changedNodes"] = json!(0); }
        Ok(result)
    }
}

fn ops_outcome(applied: Applied) -> Result<(i64, Vec<String>), ToolError> {
    match applied {
        Applied::Applied { revision, changed, .. } => Ok((revision, changed)),
        Applied::Stale { revision } => Err(ToolError(format!("The design changed (now at revision {revision}) so nothing was applied. Read it again and retry."))),
        Applied::Duplicate { revision } => Ok((revision, Vec::new())),
    }
}

impl crate::Shared {
    pub(super) fn call_named_design(&self, ctx: &Ctx<'_>, name: &str) -> (Out, Option<Company>) {
        let (found, doc) = match ctx.db.lookup_design(name) {
            Ok(DesignLookup::Unique(found, doc)) => (found, doc),
            Ok(DesignLookup::List(list)) => return (Ok(ctx.list_designs(list, false)), None),
            Err(error @ sheet_db::DbError::Document { source: sheet_model::ParseError::TooDeep, .. }) => {
                return (Err(ToolError(format!("{error}. To find the design ID, retry `context` with `op: \"listDesigns\"` and omit `name`."))), None);
            }
            Err(error) => return (Err(error.into()), None),
        };
        let args = json!({"designId":found.id});
        self.with_presence(ctx, "getTreeSummary", &args, |call| {
            let blank = is_blank(&doc, found.revision);
            let mut summary = call.tree_summary_at(&args, doc, found.revision)?;
            summary["designId"] = json!(found.id);
            summary["name"] = json!(found.name);
            if blank { blank_canvas(&mut summary); }
            Ok(summary)
        })
    }

    pub(super) fn call_tool(&self, ctx: &Ctx<'_>, name: &str, args: &Value) -> (Out, Option<Company>) {
        if let Err(error) = refuse_draft(args) { return (Err(error), None); }
        let mut chat_turn = None;
        if (name == "getSelection" || !is_read_only(name)) && name != "finishWork"
            && let Some(tag) = ctx.agent.chat.as_deref()
        {
            let (turn, focus) = match ctx.db.chat_turn(tag) {
                Ok(active) => active,
                Err(error) => return (Err(error.into()), None),
            };
            chat_turn = Some(turn);
            if name == "getSelection" {
                if let Some(result) = selection_guard(args, &focus) { return (result, None); }
                return (ctx.selection_at(args, Some(&(focus, sheet_db::now_ms()))), None);
            }
            if args["designId"] != focus.design_id || matches!(name, "deleteDesign" | "renameDesign" | "createDesign") {
                return (Err(ToolError("This chat can edit only its open design. Use the supplied designId.".into())), None);
            }
            if !focus.selection.is_empty() && !matches!(name, "writeHtml" | "setText" | "applyWebTransaction"
                | "editLayer" | "styleTextRange" | "setInteractions" | "replaceIcon" | "insertIcon" | "insertUiKit"
                | "insertThree" | "insertImage" | "uploadAsset" | "resetInstance" | "styleIcon") {
                return (Err(ToolError("This tool is unavailable for layer-scoped edits. Use a local layer patch.".into())), None);
            }
        }
        self.with_presence_turn(ctx, name, args, chat_turn, |call| call.execute(name, args))
    }

    fn with_presence(&self, ctx: &Ctx<'_>, name: &str, args: &Value, execute: impl FnOnce(&Call<'_>) -> Out) -> (Out, Option<Company>) {
        self.with_presence_turn(ctx, name, args, None, execute)
    }

    fn with_presence_turn(&self, ctx: &Ctx<'_>, name: &str, args: &Value, chat_turn: Option<String>, execute: impl FnOnce(&Call<'_>) -> Out) -> (Out, Option<Company>) {
        let mut call = Call { ctx, commit: OnceCell::new(), id: None, chat_turn };
        if ctx.agent.session.is_empty() || name == "finishWork" {
            return (execute(&call), None);
        }
        // getSelection normally has no designId. Resolve it once so the signal
        // and the actual read refer to the same editor, even across tab switches.
        let focus = if name == "getSelection" {
            match ctx.db.editor_focus() {
                Ok(Some(focus)) => {
                    if let Some(reply) = selection_guard(args, &focus.0) { return (reply, None); }
                    Some(focus)
                }
                Ok(None) => return (check_selection_args(args).and_then(|_| ctx.selection_at(args, None)), None),
                Err(e) => return (Err(e.into()), None),
            }
        } else { None };
        let design = match &focus {
            Some((f, _)) => f.design_id.as_str(),
            None => match opt_str(args, "designId") {
                Some(design) => design,
                None => return (execute(&call), None),
            },
        };
        let nodes = touched_nodes(name, args);
        let intent = match &focus {
            Some((f, _)) => Some(Intent {
                page: f.page_id.clone(),
                target: if f.selection.is_empty() { CanvasTarget::Canvas }
                    else { CanvasTarget::Layers(f.selection.iter().take(8).cloned().collect()) },
            }),
            None => canvas_intent(name, args, &nodes),
        };
        let keyed_upload = name == "uploadAsset" && args.get("idempotencyKey").is_some();
        let id = self.begin_call(ctx.agent, design, name, &nodes, intent, keyed_upload);
        call.id = id;
        let result = if let Some(focus) = &focus {
            ctx.selection_at(args, Some(focus))
        } else {
            execute(&call)
        };
        let success = result.as_ref().is_ok_and(|v| v["reason"] != "stale" && v["unresolved"].as_array().is_none_or(Vec::is_empty));
        let inactive = result.as_ref().is_ok_and(|v| v["applied"] == false || v["duplicate"] == true);
        let crossed = self.presence.conclude(design, id, success, inactive, call.commit.into_inner());
        if matches!(name, "writeHtml" | "insertUiKit") && args["preview"] == "final"
            && result.as_ref().is_ok_and(|v| v["preview"]["complete"] == true)
            && let Some(id) = id
        {
            self.presence.finish_if_current(design, id);
        }
        (result, self.company(ctx.agent, design, is_read_only(name), crossed))
    }

    pub(super) fn begin_call(&self, agent: &Agent, design: &str, tool: &str, nodes: &[String], intent: Option<Intent>, keyed_upload: bool) -> Option<u64> {
        // A long-running tool can outlive its session. Hold the registry lock
        // through touch, in the same order as disconnect, then format outside it.
        let mut sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        let current = sessions.active.get_mut(&agent.session)?;
        if !std::ptr::eq(current.agent.as_ref(), agent) {
            return None;
        }
        // Comment authorship, reactions and claims can outlive the badge.
        if matches!(current.participation, crate::Participation::New)
            && !matches!(tool, "claimComment" | "createComment" | "replyToComment" | "reactToComment")
        {
            current.participation = crate::Participation::OneCall(now_ms());
            return None;
        }
        let notify = !keyed_upload || !matches!(current.participation, crate::Participation::Established);
        current.participation = crate::Participation::Established;
        let call = self.presence.enter(design, agent, tool, nodes, intent, keyed_upload);
        drop(sessions);
        if notify { self.presence.changed(); }
        Some(call)
    }

    /// The note appended to a design-scoped result while another agent is there.
    /// Reads repeat it only when the company changed: the roster costs context.
    fn company(&self, agent: &Agent, design: &str, read: bool, crossed: Vec<String>) -> Option<Company> {
        let now = now_ms();
        let mut others = self.presence.in_design(design, now);
        others.retain(|other| other.agent.session != agent.session);
        // Sessions, not names: a newcomer can take a name another has released.
        let mut present: Vec<_> = others.iter().map(|a| a.agent.session.as_str()).collect();
        present.sort_unstable();
        let present = present.join(", ");
        let told = self.sessions.lock().unwrap_or_else(|e| e.into_inner()).active.get_mut(&agent.session)
            .is_some_and(|session| session.told.insert(design.to_owned(), present.clone()) == Some(present));
        if others.is_empty() || (read && told && crossed.is_empty()) {
            return None;
        }
        let roster = others.iter().map(|a| describe(a, now)).collect::<Vec<_>>().join("; ");
        Some(Company { roster, crossed })
    }
}

impl Call<'_> {
    pub(crate) fn record(&self, design: &str, revision: i64, nodes: &[String]) {
        let commit = Commit { revision, nodes: nodes.to_vec() };
        if let Some(id) = self.id { self.presence.claim(design, id, &commit); }
        let _ = self.commit.set(commit);
    }

    fn writer(&self) -> String {
        match (&self.ctx.agent.chat, &self.chat_turn) {
            (Some(tag), Some(turn)) => format!("{}#{tag}@{turn}", self.ctx.agent.name),
            _ => self.ctx.writer(),
        }
    }

    /// Applies `tx` and registers the committed edit before another writer can commit.
    pub(crate) fn apply_target(&self, design: &str, expected: i64, tx: &Transaction, receipt: Option<sheet_db::Receipt<'_>>) -> Result<(Applied, Option<Arc<Document>>), ToolError> {
        let _order = self.presence.committing();
        let applied = self.ctx.apply_target_as(design, expected, tx, receipt, &self.writer())?;
        if let Applied::Applied { revision, changed, .. } = &applied.0 {
            self.record(design, *revision, changed);
        }
        Ok(applied)
    }

    /// Applies `ops` to the target as one transaction at `expected`, the revision the caller
    /// read the document at (so a write never parses the document a second time up front).
    pub(crate) fn apply_ops(&self, design: &str, expected: i64, label: &str, ops: Vec<Operation>) -> Result<(i64, Vec<String>), ToolError> {
        ops_outcome(self.apply_target(design, expected, &Transaction::new(label, ops), None)?.0)
    }

    fn insert_shader(&self, args: &Value) -> Out {
        let db = self.db;
        let design = str_arg(args, "designId")?;
        let name = str_arg(args, "shader")?;
        let shader = sheet_shaders::get(name).ok_or_else(|| {
            let names: Vec<&str> = sheet_shaders::all().iter().map(|s| s.name.as_str()).collect();
            ToolError(format!("There is no shader called \"{name}\"; listShaders names them: {}. Nothing was inserted.", names.join(", ")))
        })?;
        let (doc, read_at) = load(db, design)?;
        let explicit = opt_str(args, "parentId");
        let parent = match (explicit, opt_str(args, "pageId")) {
            (Some(p), _) => {
                if doc.element(p).is_none() {
                    return Err(ToolError(format!("Parent \"{p}\" is not an element in this design. Nothing was inserted.")));
                }
                Some(p.to_owned())
            }
            (None, Some(page)) if doc.is_page_node(page) => Some(page.to_owned()),
            (None, Some(page)) => return Err(ToolError(format!("`{page}` is not a page of this design; call listPages for page ids. Nothing was inserted."))),
            (None, None) => None,
        };
        // With no parent a shader is its own object on the page, placed like a frame.
        let spot = if explicit.is_none() { Some(doc.free_frame_spot(parent.as_deref())) } else { None };
        let num = |k: &str| args.get(k).and_then(Value::as_f64);
        let left = num("left").or(spot.map(|s| s.0));
        let top = num("top").or(spot.map(|s| s.1));
        let size = |k: &str| num(k).filter(|v| *v > 0.0 && *v <= 8192.0);
        let node = sheet_shaders::node(shader, &sheet_shaders::Options {
            parent: parent.clone(),
            order: doc.next_order(parent.as_deref()),
            width: size("width"),
            height: size("height"),
            params: args.get("params").cloned().unwrap_or(Value::Null),
            at: left.zip(top),
        });
        let id = node.id().to_owned();
        let (revision, changed) = self.apply_ops(design, read_at, &format!("Insert {name} shader"), vec![Operation::NodeInsert { node }])?;
        Ok(json!({ "nodeId": id, "result": { "applied": true, "revision": revision, "changedNodeIds": changed } }))
    }

    fn insert_icon(&self, args: &Value) -> Out {
        let db = self.db;
        let design = str_arg(args, "designId")?;
        let library = str_arg(args, "library")?;
        let library = sheet_icons::Library::parse(library).ok_or_else(|| ToolError(format!("`library` must be {}, not \"{library}\". Nothing was inserted.", sheet_icons::Library::choices())))?;
        let name = str_arg(args, "name")?;
        let variant = icon_variant(args)?.unwrap_or_default();
        let stroke_width = icon_number(args, "strokeWidth", 8.0, "Nothing was inserted.")?;
        let size = icon_number(args, "size", 2048.0, "Nothing was inserted.")?;
        let color = icon_color(args, "Nothing was inserted.")?;
        if stroke_width.is_some() && library.stroke().is_none() {
            return Err(ToolError(no_stroke(library)));
        }
        let (doc, read_at) = load(db, design)?;
        let (parent, at) = icon_place(&doc, args)?;
        let opts = sheet_icons::Options {
            parent: parent.clone(),
            order: doc.next_order(parent.as_deref()),
            size,
            color,
            stroke_width,
            variant,
            at,
        };
        let nodes = sheet_icons::nodes(library, name, &opts).ok_or_else(|| ToolError(sheet_icons::unavailable(library, name, variant)))?;
        let id = nodes[0].id().to_owned();
        let ops = nodes.into_iter().map(|node| Operation::NodeInsert { node }).collect();
        let (revision, changed) = self.apply_ops(design, read_at, &format!("Insert {name} icon"), ops)?;
        Ok(json!({ "nodeId": id, "result": { "applied": true, "revision": revision, "changedNodeIds": changed } }))
    }

    /// An icon drawn from SVG markup the agent sends, placed as `insertIcon` places one.
    fn insert_svg(&self, args: &Value) -> Out {
        let db = self.db;
        let design = str_arg(args, "designId")?;
        let root = sheet_icons::svg::parse(str_arg(args, "svg")?)?;
        let (doc, read_at) = load(db, design)?;
        let (parent, placed) = icon_place(&doc, args)?;
        let num = |k: &str| args.get(k).and_then(Value::as_f64);
        let at = match (num("left"), num("top")) {
            (Some(l), Some(t)) => Some((l, t)),
            _ => placed,
        };
        let opts = sheet_icons::Options {
            parent: parent.clone(),
            order: doc.next_order(parent.as_deref()),
            size: icon_number(args, "size", 2048.0, "Nothing was inserted.")?,
            color: icon_color(args, "Nothing was inserted.")?,
            stroke_width: None,
            variant: Default::default(),
            at,
        };
        let name = opt_str(args, "name").unwrap_or("SVG icon");
        let nodes = sheet_icons::svg::custom_nodes(&root, name, &opts);
        let id = nodes.first().map(|n| n.id().to_owned()).unwrap_or_default();
        let ops = nodes.into_iter().map(|node| Operation::NodeInsert { node }).collect();
        let (revision, changed) = self.apply_ops(design, read_at, &format!("Insert {name} icon"), ops)?;
        Ok(json!({ "nodeId": id, "result": { "applied": true, "revision": revision, "changedNodeIds": changed } }))
    }

    /// Sets, deletes and renames design variables (theme tokens) in one undoable step.
    fn set_variables(&self, args: &Value) -> Out {
        let db = self.db;
        let design = str_arg(args, "designId")?;
        let changed_only = discovery::flag(args, "changedOnly")?;
        let bare = |k: &str| k.trim().trim_start_matches("--").to_owned();
        let values = |v: Option<&Value>| -> Result<BTreeMap<String, Option<String>>, ToolError> {
            let mut changes = BTreeMap::new();
            for (k, v) in v.and_then(Value::as_object).into_iter().flatten() {
                let value = match v {
                    Value::Null => None,
                    Value::String(s) => Some(s.clone()),
                    Value::Number(n) => Some(n.to_string()),
                    _ => return Err(ToolError(format!("The value for --{} must be a string (or null to delete it). Nothing was changed.", bare(k)))),
                };
                changes.insert(bare(k), value);
            }
            Ok(changes)
        };
        let changes = values(args.get("variables"))?;
        let mut modes: Vec<(String, BTreeMap<String, Option<String>>)> = Vec::new();
        for (mode, map) in args.get("modes").and_then(Value::as_object).into_iter().flatten() {
            if !map.is_object() {
                return Err(ToolError(format!("modes.{mode} must be an object of {{ name: value | null }}. Nothing was changed.")));
            }
            modes.push((mode.trim().to_owned(), values(Some(map))?));
        }
        let drop_modes: Vec<String> = args.get("deleteModes").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_owned).collect()).unwrap_or_default();
        let renames: Vec<(String, String)> = args
            .get("rename")
            .and_then(Value::as_object)
            .map(|m| m.iter().filter_map(|(k, v)| v.as_str().map(|to| (bare(k), bare(to)))).collect())
            .unwrap_or_default();
        if changes.is_empty() && renames.is_empty() && modes.is_empty() && drop_modes.is_empty() {
            return Err(ToolError("Pass `variables` ({ name: value | null }), `modes` ({ dark: { name: value | null } }), `deleteModes` ([\"dark\"]) and/or `rename` ({ old: new }). Nothing was changed.".into()));
        }
        let (doc, read_at) = load(db, design)?;
        // Plan step by step on a scratch copy so later steps see earlier ones.
        let mut plan = Document::clone(&doc);
        let mut ops = Vec::new();
        for (from, to) in &renames {
            let step = plan.rename_variable_ops(from, to)?;
            plan = plan.apply(&Transaction::new("plan", step.clone()))?.document;
            ops.extend(step);
        }
        // Base values first, so modes can override variables made in the same call.
        let mut step = |plan: &mut Document, next: Vec<Operation>| -> Result<(), ToolError> {
            if !next.is_empty() {
                *plan = plan.apply(&Transaction::new("plan", next.clone()))?.document;
                ops.extend(next);
            }
            Ok(())
        };
        if !changes.is_empty() {
            let next = plan.variable_ops(&changes)?;
            step(&mut plan, next)?;
        }
        for (mode, values) in &modes {
            let next = plan.mode_variable_ops(mode, values)?;
            step(&mut plan, next)?;
        }
        for mode in &drop_modes {
            let next = plan.delete_mode_ops(mode)?;
            step(&mut plan, next)?;
        }
        let mut variables = json!(plan.variables());
        let mut modes = modes_json(&plan);
        if changed_only {
            variables = variable_delta(&json!(doc.variables()), &variables);
            modes = variable_delta(&modes_json(&doc), &modes);
        }
        if ops.is_empty() {
            return Ok(json!({ "applied": false, "revision": read_at, "variables": variables, "modes": modes, "reason": "Nothing changed." }));
        }
        let (revision, _) = self.apply_ops(design, read_at, "Set variables", ops)?;
        Ok(json!({ "applied": true, "revision": revision, "variables": variables, "modes": modes }))
    }

    /// Plan the same device, editable status bar and free placement whether the
    /// content arrives with the frame or in a later write.
    pub(crate) fn plan_frame(&self, doc: &Arc<Document>, args: &Value) -> Result<(Node, Value), ToolError> {
        let preset = match opt_str(args, "preset") {
            Some(p) => Some(find_preset(p).ok_or_else(|| ToolError(format!("No frame preset is called `{p}`; call listFramePresets for the names. Nothing was inserted.")))?),
            None => None,
        };
        for key in ["left", "top", "width", "height"] {
            if args.get(key).is_some_and(|v| !v.is_number()) {
                return Err(ToolError(format!("Pass `{key}` as a number in pixels or omit it. Nothing was inserted.")));
            }
        }
        let placement = frame_placement(args, preset);
        let (width, height) = (placement.width, placement.height);
        let device = preset.and_then(|p| p.device());
        let page = opt_str(args, "pageId").map(str::to_owned);
        if let Some(p) = &page
            && !doc.is_page_node(p)
        {
            return Err(ToolError(format!("`{p}` is not a page of this design; call listPages for page ids. Nothing was inserted.")));
        }
        if width <= 0.0 || height <= 0.0 {
            return Err(ToolError("Frame width and height must be positive. Nothing was inserted.".into()));
        }
        let (left, top) = placement.resolve(self.db, doc, &page)?;
        let name = opt_str(args, "name").map(str::to_owned).or(preset.map(|p| p.name.to_owned())).unwrap_or_else(|| "Frame".into());
        let mut node = frame_node_from_preset(FrameSpec {
            parent: page.clone(),
            order: doc.next_order(page.as_deref()),
            name: &name,
            width,
            height,
            left,
            top,
        }, preset, device);
        // Preserve createFrame's existing responsive phone container.
        // A visual device choice in the editor should never add CSS.
        if device.is_some() && let Node::Element(frame) = &mut node {
            frame.styles.insert("container-type".into(), "inline-size".into());
        }
        if let Some(options) = args.get("statusBar") {
            configure_bar(&mut node, options)?;
        }
        let mockup = device.zip(node.as_element()).map(|(device, frame)| {
            let mut info = device_json(device, device.scale(width, height).max(0.));
            info["statusBar"] = json!(device.status_bar(&frame.attributes));
            info["layout"] = json!("Status bar included. Extend backgrounds to the edges, inset controls by safeArea once and check icon contrast in the preview.");
            info
        });
        let id = node.id().to_owned();
        let mut result = json!({ "frameId": id, "name": name, "left": left, "top": top, "width": width, "height": height });
        if let Some(info) = mockup {
            result["device"] = info;
        }
        Ok((node, result))
    }

    fn execute(&self, name: &str, args: &Value) -> Out {
        refuse_draft(args)?;
        check_write_args(name, args)?;
        let db = self.db;
        match name {
            "listDesigns" => {
                let compact = discovery::flag(args, "compact")?;
                let list = match args.get("name").and_then(Value::as_str) {
                    Some(name) if compact => db.active_heads_named(name)?,
                    _ => db.design_heads(Listing::Active)?,
                };
                Ok(self.list_designs(list, compact))
            }
            "getWebDocument" => {
                let id = str_arg(args, "designId")?;
                let (summary, document) = db.inspect_design(id)?;
                let (name, revision) = (summary.name, summary.revision);
                let root = discovery::optional_id(args, "rootId")?;
                let nodes_only = discovery::flag(args, "nodesOnly")? || args.get("nodeIds").is_some();
                if args.get("nodeIds").is_some() && (root.is_some() || args["nodesOnly"] == false || discovery::paging_requested(args)) {
                    return Err(ToolError("For exact `nodeIds`, omit rootId, nodesOnly:false and paging options.".into()));
                }
                if !nodes_only && ["limit", "cursor"].iter().any(|key| args.get(key).is_some()) {
                    return Err(ToolError("Pass `nodesOnly:true` and `rootId` for a paged inspection.".into()));
                }
                if nodes_only && args.get("fields").is_some() {
                    return Err(ToolError("`nodesOnly` and `nodeIds` already return only nodes. Omit `fields`, or omit them to choose fields.".into()));
                }
                // Checked first, so a bad request fails even when nothing changed.
                let fields = budget::parse_fields(args)?;
                let max = if nodes_only { None } else { budget::limit(args)? };
                if let Some(previous) = args.get("ifChangedSince") {
                    let previous = previous.as_i64().filter(|rev| *rev >= 0).ok_or("Pass a non-negative `ifChangedSince` revision.")?;
                    if previous == revision && args.get("cursor").is_none() {
                        if nodes_only {
                            discovery::node_targets(&document, revision, args)?;
                        } else if let Some(root) = root {
                            check_subtree_root(&document, root)?;
                        }
                        return Ok(json!({"status":"unchanged","designId":id,"revision":revision}));
                    }
                }
                if nodes_only { return discovery::read_nodes(&document, revision, args); }
                if let Some(root) = root {
                    check_subtree_root(&document, root)?;
                }
                let index = root.map(|_| document.index());
                let scoped = budget::ScopedDocument::new(&document, index.as_deref(), root, fields.as_deref());
                let capacity = scoped.estimated_bytes();
                #[derive(serde::Serialize)]
                #[serde(rename_all = "camelCase")]
                struct Ready<'a> {
                    status: &'static str,
                    design_id: &'a str,
                    name: &'a str,
                    revision: i64,
                    document: budget::ScopedDocument<'a>,
                }
                match budget::serialize_bounded(&Ready { status: "ready", design_id: id, name: &name, revision, document: scoped }, max, capacity)? {
                    Ok(block) => Ok(block),
                    Err(bytes) => budget::too_large(&document, revision, args, bytes, max.unwrap_or(0), "Scope with rootId, choose fields, page one subtree with nodesOnly, or raise maxBytes."),
                }
            }
            "getWebHTML" => {
                let (document, revision) = load(db, str_arg(args, "designId")?)?;
                let max = budget::limit(args)?;
                let html = match discovery::optional_id(args, "rootId")? {
                    Some(root) => {
                        check_subtree_root(&document, root)?;
                        document.node_html(root)
                    }
                    None => document.to_html(),
                };
                if let Some(max) = max {
                    let bytes = budget::reply_json_bytes("html", revision, &html);
                    if bytes > max {
                        return budget::too_large(&document, revision, args, bytes, max, "Scope with rootId, or raise maxBytes.");
                    }
                }
                Ok(json!({ "revision": revision, "html": html }))
            }
            "getWebCSS" => {
                let (document, revision) = load(db, str_arg(args, "designId")?)?;
                let max = budget::limit(args)?;
                let css = match discovery::optional_id(args, "rootId")? {
                    Some(root) => {
                        check_subtree_root(&document, root)?;
                        crate::web_export::scoped_css(&document, root)
                    }
                    None => document.to_css(),
                };
                if let Some(max) = max {
                    let bytes = budget::reply_json_bytes("css", revision, &css);
                    if bytes > max {
                        return budget::too_large(&document, revision, args, bytes, max, "Scope with rootId, or raise maxBytes.");
                    }
                }
                Ok(json!({ "revision": revision, "css": css }))
            }
            "applyWebTransaction" => self.apply_web_transaction(args),
            "getPlayState" => {
                let design = str_arg(args, "designId")?;
                let state = self.presence.play().filter(|state| state.design_id == design);
                Ok(json!({ "playing": state.is_some(), "state": state }))
            }
            "setInteractions" => self.set_interactions(args),
            "createHandOffLink" => crate::links::handoff(self, args),
            "shareDesign" => crate::share::share(self, args),
            "stopSharing" => crate::share::stop(self, args),
            "listShares" => crate::share::list(self, args),
            "getPlayUrl" => crate::links::play(self, args),
            "exportDesign" => {
                let design = str_arg(args, "designId")?;
                let format = str_arg(args, "format")?;
                // Older servers ignore unknown arguments but reject unknown formats.
                // A deck must never silently become a Page 1 replacement.
                let format = match format {
                    "pdf-deck" if args.get("rootIds").is_none() => return Err(ToolError("Pass rootIds for a PDF deck.".into())),
                    "pdf-deck" => "pdf",
                    other => other,
                };
                // Retain pdf + rootIds for callers using the original deck API.
                if args.get("rootIds").is_some() && (format != "pdf" || args.get("rootId").is_some()) {
                    return Err(ToolError("Use rootIds with pdf-deck and omit rootId.".into()));
                }
                if !matches!(format, "html" | "png" | "jpg" | "webp" | "svg" | "pdf" | "json" | "tsx" | "jsx" | "effect-ui" | "three" | "expo") {
                    return Err(ToolError(format!("`format` must be html, tsx, jsx, effect-ui, three, expo, png, jpg, webp, svg, pdf, pdf-deck or json, not \"{format}\". Nothing was exported.")));
                }
                let tailwind = match opt_str(args, "styling").unwrap_or("css") {
                    "css" => false,
                    "tailwind" => true,
                    other => return Err(ToolError(format!("`styling` must be css or tailwind, not \"{other}\". Nothing was exported."))),
                };
                // Checked before rendering so a bad or unconfirmed path never costs a capture.
                let confirmed = args["confirmed"] == true;
                let target = match args.get("path") {
                    None | Some(Value::Null) => None,
                    Some(Value::String(raw)) if raw.trim().is_empty() => {
                        return Err(ToolError("`path` cannot be empty; omit `path` to return the export inline, or pass an absolute file path. Nothing was exported.".into()));
                    }
                    Some(Value::String(raw)) => Some(export_path(raw)?),
                    Some(_) => {
                        return Err(ToolError("`path` must be an absolute file path string, or omit it to return the export inline. Nothing was exported.".into()));
                    }
                };
                if let Some(path) = &target
                    && !confirmed
                    && path.symlink_metadata().is_ok()
                {
                    return Err(export_exists_error(path));
                }
                let options = crate::web_export::Options::from_args(args, format).map_err(ToolError)?;
                let (document, revision) = load(db, design)?;
                let ext = match format { "effect-ui" | "three" => "ts", "expo" => "zip", _ => format };
                let filename = format!("{}.{ext}", slug(&document.name));
                let mut meta = json!({ "filename": filename, "revision": revision });
                let (mime, bytes, size) = match format {
                    "svg" | "pdf" => {
                        if args.get("rootId").is_some() { str_arg(args, "rootId")?; }
                        let view = crate::screenshots::View::from_args(args);
                        if format == "svg" {
                            ("image/svg+xml", view.svg(db, document, &mut meta)?, None)
                        } else if let Some(roots) = args.get("rootIds") {
                            ("application/pdf", view.pdf_pages(db, document, roots, target.is_none(), &mut meta)?, None)
                        } else {
                            ("application/pdf", view.pdf(db, document, &mut meta)?, None)
                        }
                    }
                    "three" if tailwind => return Err("Omit Tailwind styling for a Three.js module.".into()),
                    "three" => ("text/plain", document.to_three(opt_str(args,"rootId"))?.into_bytes(), None),
                    "expo" => {
                        if tailwind { return Err("Omit Tailwind styling for a native Expo project.".into()); }
                        let root = args.get("rootId").map(|_| str_arg(args, "rootId")).transpose()?;
                        let images = design_images(db, &document);
                        let project = sheet_render::workers::background(|| crate::mobile::export(&document, root, &images))?;
                        if target.is_none() && project.bytes.len() > 2 * 1024 * 1024 {
                            return Err("This Expo project is too large to return inline. Supply an absolute path for the ZIP file.".into());
                        }
                        meta["expo"] = json!(project.report);
                        ("application/zip", project.bytes, None)
                    }
                    "html" | "tsx" | "jsx" | "effect-ui" => {
                        let styling = if tailwind { sheet_model::code::Styling::Tailwind } else { sheet_model::code::Styling::Inline };
                        let target = match format {
                            "tsx" => crate::web_export::Target::React(sheet_model::code::Lang::Tsx),
                            "jsx" => crate::web_export::Target::React(sheet_model::code::Lang::Jsx),
                            "effect-ui" => crate::web_export::Target::EffectUi,
                            _ => crate::web_export::Target::Html,
                        };
                        let export = crate::web_export::export(db, &document, opt_str(args, "rootId"), styling, target, options).map_err(ToolError)?;
                        export.annotate(&mut meta);
                        (if target.is_component_code() { "text/plain" } else { "text/html" }, export.code.into_bytes(), None)
                    }
                    "json" => ("application/json", serde_json::to_string_pretty(&*document)?.into_bytes(), None),
                    _ => {
                        let image = match format { "png" => ImageFormat::Png, "webp" => ImageFormat::Webp, _ => ImageFormat::Jpeg };
                        let shot = crate::screenshots::View::from_args(args).export(db, document, image, &mut meta)?;
                        (image.mime(), shot.bytes, Some((shot.width, shot.height)))
                    }
                };
                meta["mimeType"] = json!(mime);
                meta["bytes"] = json!(bytes.len());
                if let Some((w, h)) = size {
                    meta["width"] = json!(w);
                    meta["height"] = json!(h);
                }
                if let Some(path) = target {
                    write_design_export(&path, &bytes, confirmed)?;
                    meta["path"] = json!(path.display().to_string());
                    return Ok(meta);
                }
                if matches!(format, "pdf" | "expo") {
                    meta["encoding"] = json!("base64");
                    meta["data"] = json!(crate::base64_encode(&bytes));
                    return Ok(meta);
                }
                match size {
                    // An image block, not base64 text: clients show it and models read it as an image.
                    Some(_) => Ok(json!({ CONTENT_KEY: [
                        { "type": "image", "data": crate::base64_encode(&bytes), "mimeType": mime },
                        { "type": "text", "text": meta.to_string() },
                    ] })),
                    None => {
                        meta["encoding"] = json!("utf8");
                        meta["data"] = json!(String::from_utf8_lossy(&bytes));
                        Ok(meta)
                    }
                }
            }
            "createDesign" => {
                let name = str_arg(args, "name")?;
                let project = match opt_str(args, "project") {
                    Some(folder) => {
                        let root = std::path::Path::new(folder).canonicalize().map_err(|e| ToolError(format!("Could not find the project folder {folder} ({e}). Nothing was created.")))?;
                        // An agent often works in a subfolder of the project it was started for.
                        let known = db.projects()?;
                        let open = root.ancestors().find(|p| known.iter().any(|k| k.root == **p)).map(std::path::Path::to_path_buf);
                        Some(open.ok_or_else(|| ToolError(format!("{folder} is not open in Sheet. Ask the user to open it with File > Open Folder or `sheet project open`. Nothing was created.")))?)
                    }
                    None => db.current_project()?.map(|p| p.root),
                };
                let d = db.create_in_project(name, project.as_deref())?;
                let mut created = with_open_info(&d.id, json!({ "id": d.id, "name": d.name, "revision": d.revision, "project": project }));
                blank_canvas(&mut created);
                Ok(created)
            }
            "renameDesign" => {
                let id = str_arg(args, "designId")?;
                let name = str_arg(args, "name")?;
                db.rename(id, name)?;
                Ok(json!({ "id": id, "name": name }))
            }
            "deleteDesign" => {
                if args.get("confirmed").and_then(Value::as_bool) != Some(true) {
                    return Err(ToolError("Deleting a design is permanent. Ask the user first, then pass confirmed: true. Nothing was changed.".into()));
                }
                let id = str_arg(args, "designId")?;
                db.delete_with_files(id)?;
                Ok(json!({ "id": id, "deleted": true }))
            }
            "listPages" => {
                let (doc, revision) = load(db, str_arg(args, "designId")?)?;
                Ok(json!({
                    "revision": revision,
                    "pages": doc.pages().into_iter().map(|p| {
                        let bounded = doc.is_bounded_page(&p.id);
                        json!({ "pageId": p.id, "name": p.name, "bounded": bounded })
                    }).collect::<Vec<_>>(),
                }))
            }
            "createPage" => {
                let design = str_arg(args, "designId")?;
                let (doc, read_at) = load(db, design)?;
                let n = doc.pages().len() + 1;
                let default_name = format!("Page {n}");
                let name = opt_str(args, "name").unwrap_or(&default_name);
                let width = args.get("width").and_then(Value::as_f64).unwrap_or(sheet_model::pages::DEFAULT_PAGE_WIDTH);
                let height = args.get("height").and_then(Value::as_f64).unwrap_or(sheet_model::pages::DEFAULT_PAGE_HEIGHT);
                if width <= 0.0 || height <= 0.0 {
                    return Err(ToolError("Page width and height must be positive. Nothing was inserted.".into()));
                }
                let open = args.get("open").and_then(Value::as_bool).unwrap_or(false);
                let node = page_node(PageSpec { name, order: doc.next_order(None), width, height, background: opt_str(args, "background"), open });
                let id = node.id().to_owned();
                let (revision, changed) = self.apply_ops(design, read_at, "Create page", vec![Operation::NodeInsert { node }])?;
                Ok(json!({ "pageId": id, "name": name, "bounded": !open, "revision": revision, "changedNodeIds": changed }))
            }
            "listFramePresets" => {
                let wanted = discovery::optional_id(args, "group")?;
                if let Some(id) = wanted
                    && !FRAME_PRESET_GROUPS.iter().any(|g| g.id == id)
                {
                    let ids: Vec<_> = FRAME_PRESET_GROUPS.iter().map(|g| g.id).collect();
                    return Err(ToolError(format!("Unknown preset `group`. Use one of: {}.", ids.join(", "))));
                }
                Ok(Value::Array(
                    FRAME_PRESET_GROUPS
                        .iter()
                        .filter(|g| wanted.is_none_or(|id| g.id == id))
                        .map(|g| {
                            // Rarely used sizes are listed only when asked for by group.
                            if wanted.is_none() && matches!(g.id, "smartwatch" | "paper") {
                                return json!({ "id": g.id, "label": g.label, "omitted": g.presets.len() });
                            }
                            json!({ "id": g.id, "label": g.label, "presets": g.presets.iter().map(|p| {
                                let mut item = json!({ "name": p.name, "width": p.width, "height": p.height });
                                if let Some(device) = p.device() {
                                    item["device"] = device_json(device, 1.0);
                                }
                                item
                            }).collect::<Vec<_>>() })
                        })
                        .collect(),
                ))
            }
            "captureWebsite" => {
                let order = || self.presence.committing();
                let (result, applied, _order) = crate::capture::capture(db, &self.writer(), args, order)?;
                if let Applied::Applied { revision, changed, .. } = &applied {
                    self.record(str_arg(args, "designId")?, *revision, changed);
                }
                Ok(result)
            }
            "createFrame" => {
                let design = str_arg(args, "designId")?;
                let (doc, read_at) = load(db, design)?;
                let (node, mut result) = self.plan_frame(&doc, args)?;
                let (revision, changed) = self.apply_ops(design, read_at, "Create frame", vec![Operation::NodeInsert { node }])?;
                result["revision"] = json!(revision);
                result["changedNodeIds"] = json!(changed);
                Ok(result)
            }
            "listComments" | "waitForComments" | "getCommentContext" | "createComment" | "replyToComment" | "editCommentMessage" | "reactToComment" | "claimComment" | "resolveComment" => self.comments_tool(name, args),
            "listAgents" => {
                let design = str_arg(args, "designId")?;
                let now = now_ms();
                Ok(json!({
                    "you": self.agent.name,
                    "agents": self.presence.in_design(design, now).into_iter().filter(|a| a.agent.session != self.agent.session).map(|a| json!({
                        "name": a.agent.name, "kind": a.agent.kind.label(), "doing": a.tool, "nodeIds": a.node_ids,
                        "working": a.phase == Phase::Running, "secondsAgo": (now - a.at_ms) / 1000,
                    })).collect::<Vec<_>>(),
                }))
            }
            "finishWork" => {
                let design = str_arg(args, "designId")?;
                self.presence.finish(design, &self.agent.session);
                Ok(json!({ "designId": design, "finished": true }))
            }
            "uploadAsset" => crate::upload::upload(db, args),
            "listAssets" => Ok(Value::Array(
                db.assets(opt_str(args, "designId").map_or(sheet_db::AssetScope::All, sheet_db::AssetScope::Design))?.into_iter().map(|(id, name, media, size)| json!({ "id": id, "name": name, "mediaType": media, "size": size, "url": format!("/api/asset/{id}") })).collect(),
            )),
            "getWebScreenshot" => {
                let design = str_arg(args, "designId")?;
                let (document, revision) = load(db, design)?;
                let root = opt_str(args, "rootId");
                let shot = self.screenshots.png(db, &document, revision, args)?;
                let mut meta = with_open_info(design, crate::screenshots::metadata(&shot));
                if let Some(meta) = meta.as_object_mut() { meta.remove("openHint"); }
                meta["revision"] = json!(revision);
                meta["target"] = json!({ "designId": design, "rootId": root });
                meta["name"] = json!(document.name);
                Ok(json!({ CONTENT_KEY: [
                    { "type": "image", "data": crate::base64_encode(&shot.image.bytes), "mimeType": "image/png" },
                    { "type": "text", "text": meta.to_string() },
                ] }))
            }
            "listIconLibraries" => Ok(icons::libraries()),
            "previewIcons" => icons::preview(args),
            "replaceIcon" => self.replace_icon(args),
            "searchIcons" => {
                if let Some(names) = args.get("names") { return icons::check_names(args, names); }
                let library = match opt_str(args, "library") {
                    Some(l) => Some(sheet_icons::Library::parse(l).ok_or_else(|| ToolError(format!("`library` must be {}, not \"{l}\".", sheet_icons::Library::choices()))) ?),
                    None => None,
                };
                let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(20).clamp(1, 100) as usize;
                let variant = icon_variant(args)?.unwrap_or_default();
                let found = sheet_icons::search_variant(args.get("query").and_then(Value::as_str).unwrap_or(""), library, variant, limit);
                Ok(Value::Array(found.into_iter().map(|m| json!({ "library": m.library.id(), "name": m.name })).collect()))
            }
            "insertIcon" => self.insert_icon(args),
            "insertSvg" => self.insert_svg(args),
            "listVariables" => {
                let (doc, revision) = load(db, str_arg(args, "designId")?)?;
                Ok(json!({ "revision": revision, "variables": doc.variables(), "modes": modes_json(&doc) }))
            }
            "setVariables" => self.set_variables(args),
            "styleIcon" => {
                let design = str_arg(args, "designId")?;
                let node = str_arg(args, "nodeId")?;
                let (doc, read_at) = load(db, design)?;
                if !sheet_icons::is_icon(doc.nodes.get(node)) {
                    return Err(ToolError(format!("Node \"{node}\" is not an icon. Pass the nodeId insertIcon returned; nothing was changed.")));
                }
                let style = sheet_icons::Style {
                    color: icon_color(args, "Nothing was changed.")?,
                    size: icon_number(args, "size", 2048.0, "Nothing was changed.")?,
                    stroke_width: icon_number(args, "strokeWidth", 8.0, "Nothing was changed.")?,
                };
                if style.stroke_width.is_some() && let Some((library, _)) = sheet_icons::info(doc.nodes.get(node)) && library.stroke().is_none() {
                    return Err(ToolError(no_stroke(library)));
                }
                let variant = icon_variant(args)?;
                let mut ops = match variant {
                    Some(variant) => sheet_icons::variant_operations(&doc, node, variant).map_err(ToolError)?,
                    None => Vec::new(),
                };
                ops.extend(sheet_icons::style_operation(node, &style));
                if ops.is_empty() {
                    if variant.is_some() {
                        return Ok(json!({ "applied": false, "revision": read_at, "changedNodeIds": [] }));
                    }
                    return Err(ToolError("Pass at least one of color, size, strokeWidth or variant. Nothing was changed.".into()));
                }
                let (revision, changed) = self.apply_ops(design, read_at, "Style icon", ops)?;
                Ok(json!({ "applied": true, "revision": revision, "changedNodeIds": changed }))
            }
            "listShaders" => {
                let shader = discovery::optional_id(args, "shader")?;
                // Every param spec is large, so the catalog is names unless one shader is asked for.
                let compact = match args.get("compact") {
                    None => shader.is_none(),
                    Some(_) => discovery::flag(args, "compact")?,
                };
                let shaders = match shader {
                    Some(name) => std::slice::from_ref(sheet_shaders::get(name).ok_or("Unknown shader. Use listShaders to check the name.")?),
                    None => sheet_shaders::all(),
                };
                Ok(Value::Array(shaders.iter().map(|s| {
                    if compact { json!({"name":s.name,"label":s.label}) }
                    else { json!({"name":s.name,"label":s.label,"description":s.description,"params":s.param_specs_json()}) }
                }).collect()))
            }
            "insertThree" => self.insert_three(args),
            "insertShader" => self.insert_shader(args),
            "styleShader" => {
                let design = str_arg(args, "designId")?;
                let node = str_arg(args, "nodeId")?;
                let (doc, read_at) = load(db, design)?;
                if !sheet_shaders::is_shader(doc.nodes.get(node)) {
                    return Err(ToolError(format!("Node \"{node}\" is not a shader. Pass the nodeId insertShader returned; nothing was changed.")));
                }
                let size = |k: &str| args.get(k).and_then(Value::as_f64).filter(|v| *v > 0.0 && *v <= 8192.0);
                let op = sheet_shaders::patch_operation(doc.nodes.get(node), args.get("params"), size("width"), size("height"))
                    .ok_or_else(|| ToolError("Pass at least one of params, width or height. Nothing was changed.".into()))?;
                let (revision, changed) = self.apply_ops(design, read_at, "Style shader", vec![op])?;
                Ok(json!({ "applied": true, "revision": revision, "changedNodeIds": changed }))
            }
            "writeHtml" => self.write_html(args),
            "listUiKits" => self.list_ui_kits(args),
            "addUiKit" => self.add_ui_kit(args),
            "insertUiKit" => self.insert_ui_kit(args),
            "editLayer" => self.edit_layer(args),
            "getSelection" => self.get_selection(args),
            "getTreeSummary" => self.get_tree_summary(args),
            "getComputedStyles" => self.get_computed_styles(args),
            "checkFonts" => crate::canvas_tools::check_fonts(args),
            "setText" => self.set_text(args),
            "styleTextRange" => self.style_text_range(args),
            "listComponents" => self.list_components(args),
            "importComponent" | "getComponent" | "linkComponentUsage" | "previewComponentSync"
            | "confirmComponentSync" | "resetInstance" => self.component_tool(name, args),
            "exportCode" => self.export_code(args),
            _ => Err(ToolError(format!("There is no tool called `{name}`. See tools/list for available tools and their `op` values."))),
        }
    }

    fn set_interactions(&self, args: &Value) -> Out {
        let design = str_arg(args, "designId")?;
        let node = str_arg(args, "nodeId")?;
        let (doc, revision) = load(self.db, design)?;
        if args["expectedRevision"].as_i64().is_some_and(|expected| expected != revision) {
            return Ok(json!({ "applied": false, "reason": "stale", "revision": revision }));
        }
        let interactions: Vec<sheet_model::interactions::Interaction> = serde_json::from_value(
            args.get("interactions").cloned().unwrap_or(Value::Null),
        ).map_err(|error| ToolError(format!("Invalid interactions. {error}")))?;
        if doc.element(node).is_some_and(|element| {
            match element.attributes.get(sheet_model::interactions::ATTRIBUTE) {
                Some(raw) => sheet_model::interactions::decode(raw).as_ref() == Some(&interactions),
                None => interactions.is_empty(),
            }
        }) {
            return Ok(json!({ "applied": false, "revision": revision, "interactions": interactions }));
        }
        let operation = Operation::InteractionSet { id: node.into(), interactions: interactions.clone() };
        let tx = Transaction::new("Set interactions", vec![operation]);
        let (revision, changed) = match self.apply_target(design, revision, &tx, None)?.0 {
            Applied::Applied { revision, changed, .. } => (revision, changed),
            Applied::Stale { revision } => return Ok(json!({ "applied": false, "reason": "stale", "revision": revision })),
            Applied::Duplicate { revision } => (revision, Vec::new()),
        };
        Ok(json!({ "applied": true, "revision": revision, "changedNodeIds": changed, "interactions": interactions }))
    }

    fn apply_web_transaction(&self, args: &Value) -> Out {
        let design = str_arg(args, "designId")?;
        let expected = args
            .get("expectedRevision")
            .and_then(Value::as_i64)
            .ok_or_else(|| ToolError("`expectedRevision` is required: the revision getWebDocument returned. Nothing was changed.".into()))?;
        let tx: Transaction = serde_json::from_value(args.get("transaction").cloned().unwrap_or(Value::Null))
            .map_err(|e| ToolError(format!("The transaction is not a valid WebTransaction ({e}); nothing was applied. Common shapes: {{\"type\":\"node.patch\",\"id\":\"…\",\"patch\":{{\"kind\":\"element\",\"styles\":{{\"…\":\"…\"}}}}}}, {{\"type\":\"rule.patch\",\"stylesheetId\":\"…\",\"id\":\"…\",\"patch\":{{\"declarations\":{{\"…\":\"…\"}}}}}}, {{\"type\":\"node.delete\",\"id\":\"…\"}}. For section edits, writeHtml with replaceId is often simpler.")))?;
        if tx.figma.is_some() || tx.label == "Import from Figma" {
            return Err(ToolError("Figma import records are reserved for the native importer. Nothing was applied.".into()));
        }
        if tx.id.trim().is_empty() {
            return Err(ToolError("Use a non-blank transaction id. Nothing was applied.".into()));
        }
        if tx.operations.is_empty() || tx.operations.len() > 2_000 {
            return Err(ToolError("A transaction carries 1 to 2000 operations; nothing was applied.".into()));
        }
        if tx.operations.iter().any(|op| matches!(op, Operation::LayerSetState { .. })) {
            return Err(ToolError("Layer locks and visibility are controlled by the designer in Layers. Nothing was changed.".into()));
        }
        if tx.operations.iter().any(|op| matches!(op,
            Operation::InstanceRestore { .. } | Operation::InstanceRelink { .. } | Operation::InstanceBindLayers { .. } | Operation::ComponentSetProgram { .. } | Operation::InstanceSetSource { .. }
            | Operation::SubtreeInsert { .. } | Operation::SubtreeRestore { .. } | Operation::NodeRestoreThree { .. }
            | Operation::ComponentDefine { component: sheet_model::Component { program: Some(_), .. }, .. }
        )) {
            return Err(ToolError("Use importComponent or linkComponentUsage to set source links. Restore records are reserved for undo.".into()));
        }
        if args.get("dryRun").and_then(Value::as_bool) == Some(true) {
            let frame = discovery::optional_id(args, "checkOverflowIn")?;
            let (summary, doc) = if frame.is_some() {
                // A move-only repair may inspect a legacy tree too deep to lay out.
                self.db.current_design(design)?
            } else {
                self.db.design_for_transaction(design, &tx)?
            };
            let revision = summary.revision;
            let result = (*doc).clone().apply_indexed(&tx)
                .map_err(|(operation, source)| sheet_db::DbError::Apply { design: design.into(), operation, source })?;
            let mut changed: Vec<String> = result.changed.into_iter().collect();
            changed.sort();
            let mut out = json!({ "applied": false, "dryRun": true, "valid": true, "checked": "syntax and document",
                "expectedRevision": expected, "revision": revision, "fresh": expected == revision, "changedNodeIds": changed });
            crate::component_tools::override_effects(&tx, &doc, &result.document, &mut out);
            if let Some(frame) = frame {
                out["frameOverflow"] = self.frame_overflow(&doc, result.document, frame)?;
            }
            return Ok(out);
        }
        let (applied, before) = self.apply_target(design, expected, &tx, None)?;
        match applied {
            Applied::Applied { revision, changed, document, .. } => {
                let mut out = json!({ "applied": true, "revision": revision, "changedNodeIds": changed });
                if let Some(before) = before {
                    crate::component_tools::override_effects(&tx, &before, &document, &mut out);
                }
                if args.get("verbose").and_then(Value::as_bool) == Some(true) {
                    out["document"] = serde_json::to_value::<&Document>(&document).unwrap_or(Value::Null);
                }
                Ok(out)
            }
            Applied::Stale { revision } => Ok(json!({ "applied": false, "reason": "stale", "revision": revision })),
            Applied::Duplicate { revision } => self.duplicate(design, revision, json!({})),
        }
    }
}

fn frame_placement(args: &Value, preset: Option<sheet_model::frames::FramePreset>) -> FramePlacement {
    let width = args["width"].as_f64().or(preset.map(|p| p.width)).unwrap_or(NEW_FRAME_SIZE.0);
    let height = args["height"].as_f64().or(preset.map(|p| p.height)).unwrap_or(NEW_FRAME_SIZE.1);
    // The home-button phone has more casing above and below than at the sides.
    let outset = preset.and_then(|p| p.device()).map_or(0., |d| d.outsets(width, height).into_iter().fold(0., f64::max));
    FramePlacement { left: args["left"].as_f64(), top: args["top"].as_f64(), width, height, outset }
}

/// Read-only inspection can point at layers without claiming them as edits.
fn canvas_intent(name: &str, args: &Value, nodes: &[String]) -> Option<Intent> {
    let mut page = opt_str(args, "pageId").map(str::to_owned);
    let frame = || CanvasTarget::Frame(frame_placement(args, opt_str(args, "preset").and_then(find_preset)));
    let target = match name {
        "createFrame" => frame(),
        "writeHtml" if args.get("preset").is_some() => frame(),
        "applyWebTransaction" if args["dryRun"] == true => return None,
        "applyWebTransaction" => {
            let ops = args.pointer("/transaction/operations")?.as_array()?;
            if let Some(stage) = ops.iter().find(|op| op["type"] == "page.setStage") {
                page = opt_str(stage, "pageId").map(str::to_owned);
                CanvasTarget::Page
            } else {
                let ids: Vec<_> = ops.iter().filter_map(|op| {
                    op.pointer("/node/parentId").and_then(Value::as_str)
                        .or_else(|| opt_str(op, "instanceId")).or_else(|| opt_str(op, "id"))
                }).take(8).map(str::to_owned).collect();
                if ids.is_empty() { CanvasTarget::Canvas } else { CanvasTarget::Layers(ids) }
            }
        }
        "getComputedStyles" | "getWebDocument" if args["nodeIds"].is_array() => CanvasTarget::Layers(args["nodeIds"].as_array()?.iter()
            .filter_map(Value::as_str).take(8).map(str::to_owned).collect()),
        "getTreeSummary" | "getWebDocument" | "getWebScreenshot" | "getWebHTML" | "getWebCSS" => {
            opt_str(args, "rootId").map_or(CanvasTarget::Canvas, |id| CanvasTarget::Layers(vec![id.into()]))
        }
        "writeHtml" | "editLayer" | "styleTextRange" | "setText" | "insertIcon" | "insertSvg" | "insertShader" | "insertThree" | "insertUiKit" | "styleIcon" | "replaceIcon" | "styleShader"
        | "setVariables" | "setInteractions" | "captureWebsite" => {
            let mut ids = nodes.to_vec();
            if ids.is_empty() && let Some(parent) = opt_str(args, "parentId") { ids.push(parent.into()); }
            if ids.is_empty() { CanvasTarget::Canvas } else { CanvasTarget::Layers(ids) }
        }
        _ => return None,
    };
    Some(Intent { page, target })
}

/// A small sample for the live cursor, never used as evidence of a write.
pub fn touched_nodes(name: &str, args: &Value) -> Vec<String> {
    let mut out = Vec::new();
    if name == "applyWebTransaction" && args["dryRun"] != true
        && let Some(ops) = args.pointer("/transaction/operations").and_then(Value::as_array)
    {
        for op in ops.iter().take(64) {
            if let Some(id) = op.get("id").and_then(Value::as_str) {
                out.push(id.to_owned());
            } else if let Some(id) = op.pointer("/node/id").and_then(Value::as_str) {
                out.push(id.to_owned());
            }
        }
    } else if matches!(name, "writeHtml" | "captureWebsite" | "insertThree") {
        out.extend(["replaceId", "parentId"].iter().filter_map(|k| args.get(*k).and_then(Value::as_str).map(str::to_owned)));
    } else if let Some(id) = args.get("nodeId").and_then(Value::as_str) {
        out.push(id.to_owned());
    }
    out
}

/// Whether `n` is an element (used by callers that place things under it).
pub fn is_element(doc: &Document, id: &str) -> bool {
    matches!(doc.nodes.get(id), Some(Node::Element(_)))
}
