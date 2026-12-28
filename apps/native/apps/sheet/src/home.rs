//! The design browser. Grid and list share file actions. Deletion is permanent
//! and always requires confirmation.

mod header;
mod previews;

pub(crate) use previews::{Finished as Kept, first_screen_within};
#[cfg(test)]
use previews::first_screen;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use rune::{Color, Cx, El, ScrollSpec, Shadow, col, el, row};
use sheet_db::DesignHead;

use crate::App;
use crate::icons::{icon, solid};
use crate::menu::{Anchor, Item, Menu};
use crate::theme::{Theme, mo, ty};
use crate::widgets::{Felt, blank_canvas, icon_button, label};
use crate::window_material::{GUTTER, HEADER};

/// A file's thumbnail, drawn once into an image: one element per tile instead of the
/// design's thousands, so the file list commits, lays out and scrolls cheaply.
pub enum Preview {
    /// The page draws nothing.
    Empty,
    Image(rune::Pixels),
}

/// A built thumbnail and what it shows: the file's revision, and while an image it shows was
/// still loading, the image generation it was drawn with (it draws again once one arrives).
pub struct Thumb {
    pub revision: i64,
    /// `None` once it shows every image it asks for (or they failed): images that arrive
    /// for other designs then leave it alone, and it is kept on disk between launches.
    awaiting: Option<(u64, sheet_render::Images)>,
    /// An older drawing, shown until the current one is ready.
    stale: bool,
    /// The last drawing failed. It is tried again the next time the list is read.
    failed: bool,
    /// The library's asset stamp when it was drawn, if known.
    stamp: Option<i64>,
    /// `None` for a file that could not be read or drawn.
    pub preview: Option<Rc<Preview>>,
}

impl Thumb {
    fn needs_redraw(&self) -> bool {
        self.stale || self.awaiting.as_ref().is_some_and(|(seen, batch)| *seen != batch.generation())
    }
}

/// A design waiting on "Delete forever" to be confirmed: the dialog names it.
pub struct ConfirmDelete {
    pub id: String,
    pub name: String,
}

/// A widescreen cover at 2×. Other page shapes get room around the artwork.
const THUMB: (f32, f32) = (384.0, 216.0);
const THUMB_PAD: f32 = 16.0;
const RADIUS: f32 = 14.0;
const CAPTION_H: f32 = 50.0;
const ROW_H: f32 = 56.0;
/// Past this width the grid stays centred.
const MAX_W: f32 = 1760.0;
/// Space between tiles, and the narrowest a column gets.
const GAP: f32 = 20.0;
const MIN_COL: f32 = 236.0;

fn tile_height(width: f32) -> f32 {
    width * THUMB.1 / THUMB.0 + CAPTION_H
}

pub struct Home {
    pub designs: Vec<DesignHead>,
    pub projects: Vec<sheet_db::repository::projects::Project>,
    /// The current project's checked-out branch.
    pub branch: Option<String>,
    pub branch_checked: Option<rune::time::Instant>,
    pub by_name: bool,
    pub list_view: bool,
    /// Thumbnails by design id.
    pub previews: HashMap<String, Thumb>,
    pub error: Option<String>,
    pub images: sheet_render::Images,
    pub player: sheet_shaders::Player,
    /// The tile under the pointer (`tile/<id>`), which lifts.
    pub hovered: Option<String>,
    /// The design "Delete" is asking about, while its confirmation shows.
    pub confirm_delete: Option<ConfirmDelete>,
    /// Where thumbnails are kept between launches, so the file
    /// list shows without laying out and drawing every design again; `None` keeps none.
    pub thumbs: Option<PathBuf>,
    /// Row order and the viewport of a virtual grid.
    by_name_order: std::cell::OnceCell<Vec<usize>>,
    preview_range: std::ops::Range<usize>,
    grid_version: u64,
    loader: previews::Loader,
    /// The asset stamp thumbnails were last checked against.
    asset_stamp: Option<i64>,
    /// The last asset check could not read the library.
    assets_unread: bool,
    /// How often what failed was tried again, and when it is next.
    retry: (u32, Option<f64>),
}

impl Home {
    pub fn new(images: sheet_render::Images, player: sheet_shaders::Player, thumbs: Option<PathBuf>) -> Home {
        Home { designs: Vec::new(), projects: Vec::new(), branch: None, branch_checked: None, by_name: false, list_view: false, previews: HashMap::new(), error: None, images, player, hovered: None, confirm_delete: None, thumbs, by_name_order: Default::default(), preview_range: 0..0, grid_version: 0, loader: Default::default(), asset_stamp: None, assets_unread: false, retry: (0, None) }
    }

    fn design_at(&self, i: usize) -> Option<&DesignHead> {
        let index = if self.by_name {
            *self.by_name_order.get_or_init(|| {
                let mut order: Vec<_> = (0..self.designs.len()).collect();
                order.sort_by_cached_key(|&i| self.designs[i].name.to_lowercase());
                order
            }).get(i)?
        } else { i };
        self.designs.get(index)
    }

    fn preview_designs(&self) -> impl Iterator<Item = &DesignHead> {
        let range = if self.list_view {
            0..0
        } else if self.designs.len() <= VIRTUAL_FROM {
            0..self.designs.len()
        } else {
            self.preview_range.clone()
        };
        range.filter_map(|i| self.design_at(i))
    }

    /// Draw the visible rows and keep nearby pictures for scrolling back.
    /// Each decoded 2× thumbnail costs about 1.3 MiB, even on a cache hit.
    fn visible_rows(&mut self, rows: std::ops::Range<usize>, columns: usize) {
        let count = self.designs.len();
        let cell = |row: usize| (row * columns).min(count);
        let range = cell(rows.start)..cell(rows.end);
        if self.preview_range != range {
            self.preview_range = range;
            self.viewport_changed();
        }
        let pad = rows.len().max(1);
        let nearby = cell(rows.start.saturating_sub(pad))..cell(rows.end + pad);
        if !self.previews.is_empty() {
            let keep: std::collections::HashSet<_> = nearby.filter_map(|i| self.design_at(i).map(|d| d.id.clone())).collect();
            self.previews.retain(|id, _| keep.contains(id));
        }
    }

    /// Lists active files again and forgets previews of designs that are gone.
    pub fn refresh(&mut self, db: &sheet_db::Db) {
        match db.projects().and_then(|projects| Ok((projects, db.project_heads()?))) {
            Ok((projects, list)) => {
                self.projects = projects;
                self.branch_checked = None;
                self.follow_branch();
                self.replace_designs(db, list);
            }
            Err(e) => self.error = Some(format!("Your designs could not be listed: {e}. Nothing was changed. Reopen Sheet to try again.")),
        }
    }

    pub fn follow_branch(&mut self) -> bool {
        let root = self.projects.iter().find(|p| p.current).map(|p| p.root.as_path());
        crate::repository::follow(root, &mut self.branch, &mut self.branch_checked)
    }

    /// Rows of the virtual grid are kept until its version moves.
    pub fn redraw_rows(&mut self) {
        self.grid_version = self.grid_version.wrapping_add(1);
    }

    pub fn replace_designs(&mut self, db: &sheet_db::Db, designs: Vec<DesignHead>) {
        if self.designs != designs {
            self.viewport_changed();
        }
        self.designs = designs;
        self.by_name_order.take();
        self.redraw_rows();
        self.error = None;
        // Forget designs deleted by another client. An edited one keeps showing its last
        // thumbnail while the next is drawn.
        if !self.previews.is_empty() && let Ok(revisions) = db.design_revisions() {
            self.previews.retain(|id, _| revisions.contains_key(id));
        }
        for thumb in self.previews.values_mut().filter(|t| t.failed) { thumb.stale = true; }
        // `retry_failed` reads it again.
        let _ = self.follow_assets(db);
    }

    /// Tries again what failed while Home stays open: after 2 s, then less and less often,
    /// so a design that can never be drawn costs nothing for long. Returns when to call next.
    pub fn retry_failed(&mut self, db: &sheet_db::Db, clock: f64) -> Option<f64> {
        const TRIES: u32 = 6;
        if !self.assets_unread && !self.preview_designs().any(|d| self.previews.get(&d.id).is_some_and(|t| t.failed)) {
            self.retry = (0, None);
            return None;
        }
        let (tries, due) = &mut self.retry;
        if *tries >= TRIES { return None; }
        let at = *due.get_or_insert(clock + 2. * f64::from(1 << *tries));
        if clock < at { return Some(at); }
        *tries += 1;
        let next = clock + 2. * f64::from(1 << *tries);
        *due = Some(next);
        for thumb in self.previews.values_mut().filter(|t| t.failed) { thumb.stale = true; }
        // Still unread, it stays due.
        let _ = self.follow_assets(db);
        Some(next)
    }

    /// Draws thumbnails again when an asset changed, which moves no design's revision. The
    /// worker passes over designs that show none.
    pub fn follow_assets(&mut self, db: &sheet_db::Db) -> Result<bool, sheet_db::DbError> {
        let read = db.asset_stamp();
        self.assets_unread = read.is_err();
        let now = Some(read?);
        if now == self.asset_stamp { return Ok(false); }
        self.asset_stamp = now;
        for thumb in self.previews.values_mut().filter(|t| t.stamp.is_some() && t.stamp != now) { thumb.stale = true; }
        Ok(true)
    }

    /// Drop the preview only after the confirmed deletion commits.
    #[cfg(not(target_arch = "wasm32"))]
    fn delete_forever(&mut self, db: &sheet_db::Db, id: &str) -> Result<(), sheet_db::DbError> {
        db.delete_with_files(id)?;
        self.previews.remove(id);
        if let Some(dir) = &self.thumbs {
            remove_thumbs(dir, id, None);
        }
        Ok(())
    }

    /// Whether some listed file has no thumbnail, or one drawn before images it shows arrived.
    pub fn previews_pending(&self) -> bool {
        self.preview_designs().any(|d| self.previews.get(&d.id).is_none_or(|t| t.revision != d.revision || t.needs_redraw()))
    }

    /// Whether some thumbnail was drawn while an image it shows was still decoding.
    pub fn previews_awaiting(&self) -> bool {
        self.preview_designs().any(|d| self.previews.get(&d.id).is_some_and(|t| t.awaiting.is_some()))
    }

    /// Thumbnails are images; the file list runs no live shaders, so the player stops.
    pub fn sync_shaders(&mut self) {
        self.player.set_jobs(Vec::new());
    }
}

/// A kept thumbnail's file, by the design's revision and the asset `stamp` it was drawn
/// with. Design ids are generated (`design_…`); any other id keeps none.
fn thumb_path(dir: &Path, id: &str, revision: i64, stamp: i64) -> Option<PathBuf> {
    id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-').then(|| dir.join(format!("{id}@v3-{revision}-{stamp}.png")))
}

/// A kept thumbnail; an empty file is a page that draws nothing.
fn read_thumb(path: &Path) -> Option<Preview> {
    let bytes = std::fs::read(path).ok()?;
    if bytes.is_empty() {
        return Some(Preview::Empty);
    }
    sheet_render::capture::decode_png(&bytes).ok().map(Preview::Image)
}

/// The newest thumbnail kept for each design, with the revision and asset stamp it shows.
fn kept_thumbs(dir: &Path) -> HashMap<String, (i64, i64, PathBuf)> {
    let mut kept: HashMap<String, (i64, i64, PathBuf)> = HashMap::new();
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let Some((id, version)) = name.to_str().and_then(|n| n.strip_suffix(".png")?.split_once("@v3-")) else { continue };
        let Some((revision, stamp)) = version.split_once('-') else { continue };
        let (Ok(revision), Ok(stamp)) = (revision.parse(), stamp.parse()) else { continue };
        if kept.get(id).is_none_or(|(r, s, _)| (*r, *s) < (revision, stamp)) {
            kept.insert(id.to_owned(), (revision, stamp, entry.path()));
        }
    }
    kept
}

/// Keeps `preview` for the next launch and drops the design's older ones. A cache: when it
/// can't be written, the next launch draws this thumbnail again.
fn write_thumb(dir: &Path, id: &str, revision: i64, stamp: i64, preview: &Preview) {
    let Some(path) = thumb_path(dir, id, revision, stamp) else { return };
    let bytes = match preview {
        Preview::Empty => Vec::new(),
        Preview::Image(px) => match sheet_render::capture::encode_png(px) {
            Ok(bytes) => bytes,
            Err(e) => {
                eprintln!("[sheet] the thumbnail of design {id} could not be encoded ({e}); it draws again next launch");
                return;
            }
        },
    };
    // Written aside then renamed, so a crash mid-write never leaves a truncated (or empty,
    // which reads as a blank page) thumbnail under the real name. Each writer creates its
    // own temp file, so two processes saving the same thumbnail never truncate each other's.
    static WRITES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = WRITES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else { return };
    let tmp = dir.join(format!("{name}.{}-{n}{TMP}", std::process::id()));
    let saved = std::fs::create_dir_all(dir)
        .and_then(|()| std::fs::OpenOptions::new().write(true).create_new(true).open(&tmp))
        .and_then(|mut file| std::io::Write::write_all(&mut file, &bytes))
        .and_then(|()| std::fs::rename(&tmp, &path));
    if let Err(e) = saved {
        let _ = std::fs::remove_file(&tmp);
        eprintln!("[sheet] the thumbnail of design {id} could not be saved to {} ({e}); it draws again next launch", path.display());
        return;
    }
    remove_thumbs(dir, id, Some(name));
}

/// The ending of a thumbnail still being written.
const TMP: &str = ".tmp";

/// Removes the thumbnails kept for `id`, except the file named `keep`. Another writer's temp
/// file is left alone unless it is old enough to be one a crash left behind.
fn remove_thumbs(dir: &Path, id: &str, keep: Option<&str>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let prefix = format!("{id}@");
    let abandoned = |entry: &std::fs::DirEntry| {
        entry.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age > Duration::from_secs(3600))
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if name.starts_with(&prefix) && Some(name) != keep && (!name.ends_with(TMP) || abandoned(&entry)) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// How long ago `ms` was, in the fewest words: "just now", "5m ago", "3w ago".
pub(crate) fn ago(ms: i64) -> String {
    let secs = ((sheet_db::now_ms() - ms) / 1000).max(0);
    const DAY: i64 = 86_400;
    match secs {
        0..=59 => tr!("just now").into(),
        60..=3599 => tr!("{{0}}m ago", secs / 60),
        3600..=86_399 => tr!("{{0}}h ago", secs / 3600),
        _ if secs < 7 * DAY => tr!("{{0}}d ago", secs / DAY),
        _ if secs < 30 * DAY => tr!("{{0}}w ago", secs / (7 * DAY)),
        _ if secs < 365 * DAY => tr!("{{0}}mo ago", secs / (30 * DAY)),
        _ => tr!("{{0}}y ago", secs / (365 * DAY)),
    }
}

fn file_menu(anchor: Anchor, id: String, public: Option<bool>, projects: &[sheet_db::repository::projects::Project]) -> Menu {
    let mut menu = Menu::new(anchor, move |s: &mut App, action, tx| s.file_action(&id, action, tx))
        .item(Item::new("open", tr!("Open")).icon(&solid::FOLDER_OPEN))
        .item(Item::new("visibility", tr!("Visibility")).icon(&solid::EYE).enabled(public.is_some()).submenu([
            Item::new("private", tr!("Private")).icon(&solid::EYE_OFF).checked(public == Some(false)),
            Item::new("public", tr!("Public")).icon(&solid::GLOBE).checked(public == Some(true)),
        ]))
        .item(Item::new("copy-link", tr!("Copy design link")).icon(&solid::LINK));
    for (i, project) in projects.iter().enumerate() {
        menu = menu.item(Item::new(format!("add/{i}"), tr!("Add to {{0}}", project.name())).icon(&solid::FILE_IMPORT));
    }
    menu
        .separator()
        .item(Item::new("delete", if cfg!(target_arch = "wasm32") { tr!("Delete…") } else { tr!("Delete forever…") }).icon(&solid::TRASH).destructive())
}

impl App {
    fn file_action(&mut self, id: &str, action: &str, tx: &mut rune::Tx) {
        match action {
            "open" => self.open(id),
            "private" | "public" => self.set_visibility(id, action == "public"),
            "copy-link" => {
                let Some(link) = self.design_link(id) else {
                    return self.show_error("Connect Sheet to the web to copy a design link.".into());
                };
                tx.copy_then(link, |s: &mut App, result, _| {
                    s.show_error(if result.is_ok() { "Copied design link." } else { "Could not copy the design link. Check clipboard access and try again." }.into());
                });
            }
            "delete" => self.ask_delete(id),
            _ => {
                let Some(at) = action.strip_prefix("add/").and_then(|i| i.parse::<usize>().ok()) else { return };
                self.with_home(|h, db| {
                    let Some(root) = h.projects.get(at).map(|p| p.root.clone()) else { return };
                    let result = db.add_to_project(id, &root);
                    h.refresh(db);
                    h.error = result.err().map(|e| e.to_string());
                });
            }
        }
    }

    fn open_file_menu(&mut self, id: String, anchor: Anchor) {
        let projects = match (&self.screen, &self.db) {
            (crate::Screen::Home(h), Ok(db)) if matches!(db.design_files(&id), Ok(None)) => h.projects.clone(),
            _ => Vec::new(),
        };
        let public = self.db.as_ref().ok().and_then(|db| db.is_public(&id).ok());
        if public.is_none() {
            self.show_error("Could not read this design’s visibility. Refresh the library and try again.".into());
        }
        self.open_menu(file_menu(anchor, id, public, &projects));
    }

    /// Asks before deleting design `id` for good.
    fn ask_delete(&mut self, id: &str) {
        self.with_home(|h, _| {
            let name = h.designs.iter().find(|d| d.id == id).map_or_else(|| "Untitled".to_owned(), |d| d.name.clone());
            h.confirm_delete = Some(ConfirmDelete { id: id.to_owned(), name });
        });
    }

    /// Deletes the design the confirmation names, closing its tab first.
    fn confirm_delete(&mut self) {
        let Some(id) = (match &self.screen {
            crate::Screen::Home(h) => h.confirm_delete.as_ref().map(|c| c.id.clone()),
            _ => None,
        }) else { return };
        if self.tab_order.iter().any(|t| *t == id) {
            // The design is going away, so text still being typed in it must not hold the tab open.
            self.close_tab_inner(&id, None);
        }
        #[cfg(target_arch = "wasm32")]
        {
            self.with_home(|h, _| h.confirm_delete = None);
            return crate::web::delete(self, &id);
        }
        #[cfg(not(target_arch = "wasm32"))]
        self.with_home(|h, db| {
            h.confirm_delete = None;
            let result = h.delete_forever(db, &id);
            h.refresh(db);
            if let Err(e) = result {
                h.error = Some(format!("Could not delete this design ({e}). Refresh your library and try again."));
            }
        });
    }

    /// Lifts the tile `key` under the pointer, and lowers it when the pointer leaves.
    fn hover_tile(&mut self, key: &str, on: bool) {
        if let crate::Screen::Home(h) = &mut self.screen {
            if on {
                h.hovered = Some(key.to_owned());
                if let (Ok(db), Some(id)) = (&self.db, key.strip_prefix("tile/")) { h.read_ahead(db, id); }
            } else if h.hovered.as_deref() == Some(key) {
                h.hovered = None;
            }
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub fn scene_visibility(app: &mut App) {
    if matches!(&app.screen, crate::Screen::Home(h) if h.designs.is_empty()) {
        let Ok(db) = sheet_db::Db::in_memory() else { return };
        if db.create("Untitled").is_err() { return; }
        app.db = Ok(db);
        app.with_home(|h, db| {
            h.refresh(db);
            h.settle_previews(db);
        });
    }
    let crate::Screen::Home(h) = &app.screen else { return };
    let Some(d) = h.design_at(0) else { return };
    app.open_file_menu(d.id.clone(), Anchor::Key(format!("more/{}", d.id)));
    if let Some(menu) = &mut app.menu { menu.expanded = Some("visibility".into()); }
}

/// Covers meet the edges of the grid. A thin inner rim keeps white and dark
/// artwork distinct from the window without adding a second frame to it.
fn cover(t: &Theme, thumb: Option<&Thumb>, lifted: bool) -> El {
    let picture = match thumb.map(|t| t.preview.as_deref()) {
        Some(Some(Preview::Image(px))) => el().w_full().h_full().pixels(px)
            .scale(if lifted { 1.02 } else { 1.0 }).scale_motion(mo::LEAN),
        Some(Some(Preview::Empty)) => blank_canvas(t).child(col().gap(7.0).items_center()
            .child(el().size(40.0, 28.0).radius(4.0).fill(t.surface).border(1.0, t.edge)
                .box_shadow(Shadow { x: 0.0, y: 2.0, blur: 5.0, spread: -1.0, color: t.shadow, inset: false })
                .child(crate::icons::cursor_mark(15.0, t.muted_fg).absolute(31.0, 18.0)))
            .child(label(tr!("Blank canvas"), ty::SM, t.muted_fg))),
        Some(None) => label(tr!("Preview unavailable"), ty::SM, t.muted_fg),
        None => el(),
    };
    let rim = el().absolute(0.0, 0.0).w_full().h_full().radius(RADIUS).continuous_corners().inert()
        .border(1.0, if lifted { t.ink.alpha(0.18) } else { t.edge }).motion(mo::HOVER);
    let well = el().w_full().aspect_ratio(THUMB.0 / THUMB.1).center()
        .radius(RADIUS).continuous_corners().clip_rounded(RADIUS).fill(t.pane(t.canvas))
        .on_hover_change_any(|on: bool, tx: &mut rune::Tx| {
            if on { crate::widgets::tick(tx); }
        })
        .child(picture).child(rim);
    well.box_shadow(Shadow { x: 0.0, y: 5.0, blur: 12.0, spread: -4.0, color: if lifted { t.shadow } else { Color::TRANSPARENT }, inset: false })
        .motion(mo::HOVER)
}

fn filename(t: &Theme, d: &DesignHead, uncommitted: bool) -> El {
    let style = rune::TextStyle { weight: 550.0, tracking: -0.2, ..ty::MEDIUM };
    row().min_w(0.0).gap(6.0).items_center()
        .child(label(d.name.clone(), style, t.ink).truncate_fade().min_w(0.0).shrink().help_when_truncated(&d.name))
        .children(uncommitted.then(|| crate::widgets::uncommitted_dot(t).key(format!("uncommitted/{}", d.id))))
}

fn detail(t: &Theme, d: &DesignHead) -> El {
    label(ago(d.updated_at), ty::SM, t.muted_fg)
}

fn more_button(t: &Theme, d: &DesignHead, open: bool) -> El {
    let key = format!("more/{}", d.id);
    let id = d.id.clone();
    icon_button(t, &key, "more", tr!("More"))
        .fill(if open { t.hover } else { Color::TRANSPARENT })
        .group_opacity(if open { 1.0 } else { 0.62 }, 1.0)
        .label(tr!("More options for {{0}}", d.name))
        .has_popup(rune::HasPopup::Menu).expanded(open).press_on_return()
        .on_press(move |s: &mut App, tx: &mut rune::Tx| {
            s.open_file_menu(id.clone(), Anchor::Key(key.clone()));
            tx.focus("menu/item/0/open", tx.by_keys());
        })
}

fn tile(t: &Theme, d: &DesignHead, thumb: Option<&Thumb>, lifted: bool, uncommitted: bool, more: El, order: usize) -> El {
    let footer = row().w_full().h(CAPTION_H).pl(2.0).pt(5.0).gap(6.0).items_center()
        .child(col().grow(1.0).min_w(0.0).gap(2.0).child(filename(t, d, uncommitted)).child(detail(t, d)))
        .child(more);
    // Move the artwork and caption together, leaving the pointer target in place.
    col().w_full().min_w(0.0).radius(RADIUS)
        .press_scale(0.985).motion(mo::HOVER)
        .transition(rune::Transition::offset(0.0, 6.0).combined(rune::Transition::opacity()))
        .transition_motion(mo::ENTER, mo::EXIT).enter_delay(order.min(8) as f32 * 0.02)
        .child(col().w_full().min_w(0.0).offset(0.0, if lifted { -2.0 } else { 0.0 }).offset_motion(mo::LIFT)
            .child(cover(t, thumb, lifted)).child(footer))
}
fn library(t: &Theme, s: &App, home: &Home, width: f32) -> El {
    let columns = (((width + GAP) / (MIN_COL + GAP)).floor() as usize).clamp(1, 6);
    if home.designs.len() > VIRTUAL_FROM {
        return virtual_grid(home, columns, (width - GAP * (columns - 1) as f32) / columns as f32);
    }
    let mut grid = col().w_full().key(if home.list_view { "home/list" } else { "home/grid" });
    if !home.list_view {
        grid = grid.grid_columns(&vec![rune::GridTrack::new(0.0, 1.0); columns]).gaps(GAP, GAP).animated_changes();
    }
    for i in 0..home.designs.len() {
        if let Some(d) = home.design_at(i) {
            grid = grid.child(design_cell(t, s, home, d, i));
        }
    }
    grid
}

pub fn view(s: &App, home: &Home, cx: &mut Cx<App>) -> El {
    let t = &s.theme(cx);
    s.view_theme.set(*t);
    #[cfg(target_os = "macos")]
    let leading = crate::window_material::page_header(cx, s.prefs.ui_scale);
    #[cfg(not(target_os = "macos"))]
    let leading = cx.chrome_insets().leading;
    let window_w = cx.window_width();

    let compact = window_w < 800.0 || cx.window_size().1 < 540.0;
    let current = home.projects.iter().find(|p| p.current).map(|p| &p.root);
    let place = row().h(30.0).min_w(0.0).shrink().gap(2.0).items_center()
        .child(if crate::LINKED { label(tr!("All designs"), ty::MEDIUM, t.muted_fg).px(8.0) } else { crate::breadcrumb::project(t, current, 200.0) })
        .children(home.branch.as_deref().map(|name| row().min_w(0.0).shrink().gap(2.0).items_center()
            .child(crate::breadcrumb::slash(t)).child(crate::breadcrumb::branch(t, name, 180.0))));
    let tools = row().h(32.0).gap(2.0).items_center()
        .child(icon_button(t, "search", "search", &s.prefs.shortcuts.hint(crate::Command::Search, tr!("Search designs"))).on_press(|s: &mut App, tx: &mut rune::Tx| s.open_palette(tx)))
        .child(icon_button(t, "settings", "settings", &s.prefs.shortcuts.hint(crate::Command::Settings, tr!("Settings"))).on_press(|s: &mut App| s.open_settings()))
        .child(header::options(t, home));
    #[cfg(target_arch = "wasm32")]
    let tools = row().gap(8.0).items_center().children(crate::web::connection(t, s)).child(tools);
    let actions = row().items_center().gap(8.).child(tools)
        .child(el().w(1.).h(16.).fill(t.edge));
    #[cfg(not(target_arch = "wasm32"))]
    let actions = actions.child(crate::pairing::button(t, s, compact));
    let actions = actions.child(header::import(t, s, window_w < 600.))
        .child(header::new_design(t, s, compact));
    let bar = row().w_full().h(HEADER).items_center().gap(10.0).window_drag();
    #[cfg(not(target_os = "macos"))]
    let bar = bar.pl(leading + 12.).pr(cx.chrome_insets().trailing + 12.);
    #[cfg(target_os = "macos")]
    let bar = bar.pl(leading.max(12.) + 14.).pr(12.);
    #[cfg(not(target_os = "macos"))]
    let bar = bar.child(crate::menu::file_button(t));
    #[cfg(target_os = "macos")]
    let open_tabs = None::<El>;
    #[cfg(not(target_os = "macos"))]
    let open_tabs = Some(crate::tabs::strip(t, s, None, cx.is_reduced_motion()));
    let bar = bar
        .child(row().grow(1.0).min_w(0.0).gap(10.0).items_center().child(place).children(open_tabs))
        .child(actions);

    let pad = if compact { 16.0 } else { 24.0 };
    let width = (window_w - 2.0 * (GUTTER + pad)).min(MAX_W);
    let empty = home.designs.is_empty();
    let mut main = col().w(width).self_center();
    if empty {
        main = main.grow(1.0).justify_center().pb(HEADER);
    } else {
        main = main.pt(if home.list_view { 6.0 } else { GAP }).pb(36.0);
    }
    if let Some(err) = &home.error {
        let ink = if crate::widgets::Notice::of(err) == crate::widgets::Notice::Success { t.success } else { t.destructive };
        main = main.child(row().w_full().mb(16.0).px(12.0).py(8.0).radius(10.0).continuous_corners().fill(ink.alpha(0.1))
            .child(label(crate::i18n::message(err), ty::SM, ink).wrap().grow(1.0).min_w(0.0)));
    }
    main = main.child(if empty {
        #[cfg(target_arch = "wasm32")]
        let unavailable = crate::web::unavailable(t, s);
        #[cfg(not(target_arch = "wasm32"))]
        let unavailable = None;
        unavailable.unwrap_or_else(|| header::empty(t, home, compact))
    } else {
        library(t, s, home, width)
    });

    let content = col().grow(1.0).min_w(0.0).min_h(0.0);
    #[cfg(not(target_os = "macos"))]
    let content = crate::widgets::card(t, content.h_full());
    let content = content
        .child(col().key("home/scroll").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec::default()).child(main));
    #[cfg(target_os = "macos")]
    let root = {
        let tint = if t.vibrant_window() { t.vibrancy_tint } else { t.card };
        let pane = el().key("home/surface").w_full().h_full().fill(tint);
        let page = crate::window_material::raised(t, pane, col().child(bar).child(content));
        col().w_full().h_full().padding(GUTTER).child(page)
    };
    #[cfg(not(target_os = "macos"))]
    let root = col().w_full().h_full().child(bar).child(row().w_full().grow(1.0).min_h(0.0).px(GUTTER).pb(GUTTER).child(content));
    match &home.confirm_delete {
        Some(c) => root.child(crate::widgets::modal(t, "home/confirm-delete", delete_dialog(t, &c.name), |s: &mut App| s.with_home(|h, _| h.confirm_delete = None))),
        None => root,
    }
}

/// Past this many designs the grid builds only the rows in view. Below it every tile is
/// built, so tiles keep their arrival and reorder animations.
const VIRTUAL_FROM: usize = 20;

fn file_row(t: &Theme, d: &DesignHead, uncommitted: bool) -> El {
    row().w_full().h(ROW_H).px(8.0).gap(12.0).items_center().radius(14.0)
        .continuous_corners().hover(t.hover).motion(mo::HOVER)
        .child(el().size(32.0, 32.0).center().radius(6.0).continuous_corners().fill(t.field)
            .child(icon("file", 17.0, t.muted_fg)))
        .child(filename(t, d, uncommitted).grow(1.0))
}

/// Grid and list offer the same actions, including the right-click menu.
fn design_cell(t: &Theme, s: &App, home: &Home, d: &DesignHead, order: usize) -> El {
    let key = format!("tile/{}", d.id);
    let open = matches!(s.menu.as_ref().map(|m| &m.anchor), Some(Anchor::Key(k)) if k.strip_prefix("more/") == Some(d.id.as_str()));
    let more = more_button(t, d, open);
    let uncommitted = s.uncommitted.ids.contains(&d.id);
    let entry = if home.list_view {
        file_row(t, d, uncommitted).child(detail(t, d)).child(more)
    } else {
        let lifted = open || home.hovered.as_ref() == Some(&key);
        let hover_key = key.clone();
        tile(t, d, home.previews.get(&d.id), lifted, uncommitted, more, order)
            .on_hover_change(move |s: &mut App, on: bool, _tx: &mut rune::Tx| s.hover_tile(&hover_key, on))
    };
    let (id, menu_id) = (d.id.clone(), d.id.clone());
    entry.key(key).hover_group_pointer().focusable(true).label(d.name.clone()).felt()
        .on_press(move |s: &mut App| s.open(&id))
        .on_secondary_press(move |s: &mut App, p: rune::PointerPress, tx: &mut rune::Tx| {
            s.open_file_menu(menu_id.clone(), p.into());
            tx.focus("menu/item/0/open", tx.by_keys());
        })
}

/// Virtual rows have the same dimensions and design indices as the small grid.
fn virtual_grid(home: &Home, columns: usize, cell_w: f32) -> El {
    let list = home.list_view;
    let per_row = if list { 1 } else { columns };
    let cells = home.designs.len();
    let row_h = if list { ROW_H } else { tile_height(cell_w) + GAP };
    col().key(if list { "home/list-rows" } else { "home/rows" }).w_full().growth(rune::GrowthSpec::default())
        .virtual_rows(
            cells.div_ceil(per_row),
            row_h,
            |_: &App, i| std::borrow::Cow::Owned(format!("home/row/{i}")),
            move |s: &App, i| {
                let crate::Screen::Home(home) = &s.screen else { return el() };
                let t = &s.view_theme.get();
                let mut cells_row = row().w_full().gap(GAP).pb(if list { 0.0 } else { GAP });
                for at in i * per_row..((i + 1) * per_row).min(cells) {
                    let Some(d) = home.design_at(at) else { continue };
                    let cell = design_cell(t, s, home, d, 0);
                    cells_row = cells_row.child(if list { cell } else { col().w(cell_w).min_w(0.0).child(cell) });
                }
                cells_row
            },
        )
        .virtual_fill(rune::VirtualFill::Lazy)
        .virtual_rows_version((list, columns, cell_w.to_bits(), home.by_name, home.grid_version))
        .on_visible_rows(move |s: &mut App, rows| {
            if !list && let crate::Screen::Home(home) = &mut s.screen {
                home.visible_rows(rows, columns);
                if s.headless && let Ok(db) = &s.db {
                    return home.settle_previews(db);
                }
            }
            false
        })
}

fn delete_dialog(t: &Theme, name: &str) -> El {
    let (title, description, action) = if cfg!(target_arch = "wasm32") {
        (tr!("Delete design?"), tr!("If Sheet is online, this permanently deletes the design and its files. If it’s offline, the design moves to Archived when it reconnects."), tr!("Delete"))
    } else {
        (tr!("Delete design forever?"), tr!("All pages, comments and synced design files will be deleted. You can’t undo this."), tr!("Delete forever"))
    };
    let file = row().w_full().items_center().px(12.0).py(11.0).gap(9.0)
        .radius(10.0).continuous_corners().fill(if t.dark { t.field } else { t.surface })
        .child(icon("file", 17.0, t.muted_fg))
        .child(label(name.to_owned(), ty::MEDIUM, t.ink).grow(1.0).min_w(0.0)
            .wrap().max_lines(3).elide_middle().help_when_truncated(name));
    col().w(392.0).padding(20.0).gap(14.0)
        .key("home/confirm-delete/dialog").role("dialog").label(if cfg!(target_arch = "wasm32") { tr!("Delete {{0}}?", name) } else { tr!("Delete {{0}} forever?", name) })
        .modal(true, |s: &mut App| s.with_home(|h, _| h.confirm_delete = None))
        .child(label(title, ty::TITLE, t.ink).role("heading"))
        .child(file)
        .child(label(description, ty::SM, t.muted_fg).wrap().w_full())
        .child(row().w_full().gap(8.0).pt(4.0)
            .child(el().grow(1.0))
            .child(crate::widgets::ghost(t, "home/confirm-delete/cancel", tr!("Cancel")).h(32.0).px(14.0)
                .on_press(|s: &mut App| s.with_home(|h, _| h.confirm_delete = None)))
            .child(crate::widgets::filled_shell(t, t.destructive_fill, row().key("home/confirm-delete/ok").h(32.0).px(14.0).radius(9.0).continuous_corners().items_center())
                .child(label(action, ty::MEDIUM, Color::WHITE))
                .on_press(|s: &mut App| s.confirm_delete())))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::time::Instant;

    fn home_with(db: &sheet_db::Db) -> Home {
        let mut home = Home::new(sheet_render::Images::default(), sheet_shaders::Player::spawn(), None);
        home.refresh(db);
        home
    }

    fn listed(home: &Home) -> Vec<&str> {
        home.designs.iter().map(|d| d.name.as_str()).collect()
    }

    #[test]
    fn visibility_from_more_supports_keyboard_navigation_and_escape() {
        use rune::Key;
        let mut app = App::init_at(":memory:".into(), true);
        let id = app.db.as_ref().expect("db").create("Board").expect("design").id;
        app.with_home(|h, db| h.refresh(db));
        let mut rt = rune::Runtime::new(app, crate::view, (960., 620.), rune::Env::default());
        rt.on_key = Some(crate::on_key);
        rt.frame(0.);
        let more = format!("more/{id}");
        rt.update(|_, tx| tx.focus(&more, true));
        rt.frame(0.016);
        for (key, expected) in [
            (Key::Enter, "menu/item/0/open"),
            (Key::Down, "menu/item/1/visibility"),
            (Key::Right, "menu/item/0/private"),
            (Key::Down, "menu/item/1/public"),
            (Key::Left, "menu/item/1/visibility"),
            (Key::Enter, "menu/item/0/private"),
            (Key::Escape, "menu/item/1/visibility"),
            (Key::Escape, more.as_str()),
        ] {
            rt.key(rune::KeyEvent { key, mods: Default::default() });
            rt.frame(0.016);
            let focused = rt.elements().into_iter().find(|e| e.focused).and_then(|e| e.key);
            assert_eq!(focused.as_deref(), Some(expected));
        }
        assert!(rt.state.menu.is_none());
        assert!(!rt.state.db.as_ref().expect("db").is_public(&id).expect("visibility"));
        let (x, y) = rt.find(&format!("tile/{id}")).expect("design");
        rt.secondary_down(x, y);
        rt.secondary_up(x, y);
        rt.frame(0.016);
        rt.click("menu/item/1/visibility");
        rt.frame(0.016);
        assert!(rt.find("menu/item/2/copy-link").is_some());
        assert!(rt.find("menu/item/0/private").is_some() && rt.find("menu/item/1/public").is_some());
    }

    #[test]
    fn visibility_flips_at_the_right_edge_and_marks_the_current_choice() {
        use rune::rune_json::Value;
        fn node<'a>(tree: &'a Value, key: &str) -> Option<&'a Value> {
            if tree["key"] == key { return Some(tree); }
            tree["children"].as_array()?.iter().find_map(|child| node(child, key))
        }
        for public in [false, true] {
            let mut app = App::init_at(":memory:".into(), true);
            let mut menu = file_menu(Anchor::Point([950., 610.]), "board".into(), Some(public), &[]);
            menu.pick = Rc::new(|s, id, _| s.show_error(id.into()));
            app.open_menu(menu);
            let mut rt = rune::Runtime::new(app, crate::view, (960., 620.), rune::Env::default());
            rt.frame(0.);
            rt.settle_all();
            let (x, y) = rt.find("menu/item/1/visibility").expect("visibility");
            rt.pointer_move(x, y);
            for _ in 0..16 { rt.frame(0.016); }
            let ([left, top, width, height], _) = rt.presented("menu/submenu").expect("flyout");
            let ([main, ..], _) = rt.presented("menu/panel").expect("main menu");
            assert!(left >= 0. && left + width <= main && top >= 0. && top + height <= 620.);
            let tree = rt.accessibility_json();
            for (key, checked) in [("menu/item/0/private", !public), ("menu/item/1/public", public)] {
                let choice = node(&tree, key).expect("choice");
                assert_eq!(choice["role"], "menu-item-radio");
                assert_eq!(choice["states"].as_array().expect("states").iter().any(|v| v == "checked"), checked);
            }
            rt.click("menu/item/1/public");
            assert!(rt.state.menu.is_none());
            assert!(matches!(&rt.state.screen, crate::Screen::Home(h) if h.error.as_deref() == Some("public")));
        }
    }

    #[test]
    fn virtual_rows_preview_every_design_from_the_first_cell_to_the_partial_last_row() {
        let db = sheet_db::Db::in_memory().expect("db");
        for i in 0..23 {
            db.create(&format!("Design {i:02}")).expect("create");
        }
        let mut home = home_with(&db);
        home.by_name = true;
        let visible = |h: &Home| h.preview_designs().map(|d| d.name.clone()).collect::<Vec<_>>();
        home.visible_rows(0..1, 4);
        assert_eq!(visible(&home), ["Design 00", "Design 01", "Design 02", "Design 03"]);
        home.visible_rows(5..6, 4);
        assert_eq!(visible(&home), ["Design 20", "Design 21", "Design 22"]);
        home.list_view = true;
        assert!(visible(&home).is_empty());
    }

    #[test]
    fn import_sits_below_its_button_and_leaves_sort_and_layout_in_more() {
        for width in [1100., 800., 640., 540.] {
            let app = App::init_at(":memory:".into(), true);
            let mut rt = rune::Runtime::new(app, crate::view, (width, 620.), rune::Env::default());
            rt.on_key = Some(crate::on_key);
            rt.frame(0.);
            let mut right = 0.;
            for key in ["home/options", "home/pair", "home/import", "home/new"] {
                let ([x, _, w, _], _) = rt.presented(key).expect(key);
                assert!(x >= right && x + w <= width, "{width}: {key} at {x} + {w}");
                right = x + w;
            }
            rt.click("home/options");
            rt.frame(0.016);
            assert_eq!(rt.state.menu.as_ref().unwrap().ids().collect::<Vec<_>>(), ["recent", "name", "grid", "list"]);
            rt.key(rune::KeyEvent { key: rune::Key::Escape, mods: Default::default() });
            rt.frame(0.032);
            rt.click("home/import");
            rt.frame(0.048);
            rt.settle_all();
            rt.frame(0.3);
            assert_eq!(rt.state.menu.as_ref().unwrap().ids().collect::<Vec<_>>(), ["figma", "paper", "sketch", "penpot"]);
            let ([x, y, w, h], _) = rt.presented("home/import").unwrap();
            let ([mx, my, mw, _], _) = rt.presented("menu/panel").unwrap();
            assert!(my >= y + h && mx >= 0. && (mx + mw - x - w).abs() < 2., "menu below the trigger at {width}");
        }
    }

    #[test]
    fn import_from_the_keyboard_opens_paper_and_escape_cancels() {
        use rune::Key;
        let app = App::init_at(":memory:".into(), true);
        let mut rt = rune::Runtime::new(app, crate::view, (960., 620.), rune::Env::default());
        rt.on_key = Some(crate::on_key);
        rt.frame(0.);
        rt.update(|_, tx| tx.focus("home/import", true));
        rt.frame(0.016);
        for (key, expected) in [
            (Key::Enter, "menu/item/0/figma"),
            (Key::Escape, "home/import"),
            (Key::Enter, "menu/item/0/figma"),
            (Key::Down, "menu/item/1/paper"),
            (Key::Enter, "paper/url"),
        ] {
            rt.key(rune::KeyEvent { key, mods: Default::default() });
            rt.frame(0.016);
            let focused = rt.elements().into_iter().find(|e| e.focused).and_then(|e| e.key);
            assert_eq!(focused.as_deref(), Some(expected));
        }
        assert!(rt.state.menu.is_none() && rt.find("figma/choose-file").is_none());
        rt.key(rune::KeyEvent { key: Key::Escape, mods: Default::default() });
        rt.frame(0.032);
        assert!(rt.state.figma_import.link_dialog.is_none());
    }

    #[test]
    fn import_dialog_settles_and_respects_reduced_motion() {
        for reduced in [false, true] {
            let app = App::init_at(":memory:".into(), true);
            let mut rt = rune::Runtime::new(app, crate::view, (960., 620.), rune::Env::default());
            rt.set_system_reduced_motion(reduced);
            rt.frame(0.);
            rt.click("home/import");
            rt.frame(0.016);
            rt.settle_all();
            rt.frame(0.016);
            rt.click("menu/item/1/paper");
            rt.frame(0.016);
            let start = rt.presented("figma/link-dialog").unwrap();
            rt.frame(0.05);
            let during = rt.presented("figma/link-dialog").unwrap();
            rt.settle_all();
            rt.frame(0.016);
            let end = rt.presented("figma/link-dialog").unwrap();
            if reduced {
                assert_eq!(start.0, end.0, "no movement with reduced motion");
            } else {
                assert!(start.0[1] > during.0[1] && during.0[1] > end.0[1], "{start:?} {during:?} {end:?}");
            }
            rt.click("figma/cancel");
            rt.frame(0.016);
            assert!(rt.state.figma_import.link_dialog.is_none());
        }
    }

    #[test]
    fn grid_and_list_delete_only_after_confirmation() {
        let mut app = App::init_at(":memory:".into(), true);
        let id = app.db.as_ref().expect("db").create("Board").expect("design").id;
        app.with_home(|h, db| h.refresh(db));
        let mut rt = rune::Runtime::new(app, crate::view, (960., 620.), rune::Env::default());
        rt.frame(0.);
        let more = format!("more/{id}");
        rt.click(&more);
        rt.frame(0.016);
        assert_eq!(rt.state.menu.as_ref().expect("file menu").ids().collect::<Vec<_>>(), ["open", "visibility", "copy-link", "delete"]);
        rt.click("menu/item/4/delete");
        rt.frame(0.032);
        rt.click("home/confirm-delete/cancel");
        rt.frame(0.048);
        assert!(rt.state.db.as_ref().expect("db").get(&id).expect("cancel keeps the file").summary.archived_at.is_none());

        rt.click("home/options");
        rt.frame(0.064);
        rt.click("menu/item/4/list");
        rt.frame(0.080);
        assert!(matches!(&rt.state.screen, crate::Screen::Home(h) if h.list_view));
        rt.click(&more);
        rt.frame(0.096);
        rt.click("menu/item/4/delete");
        rt.frame(0.112);
        assert!(rt.state.db.as_ref().expect("db").get(&id).is_ok());
        rt.click("home/confirm-delete/ok");
        rt.frame(0.128);
        assert!(matches!(rt.state.db.as_ref().expect("db").get(&id), Err(sheet_db::DbError::NotFound { .. })));
        assert!(rt.find("home/new").is_some());
        assert!(rt.find("home/archive").is_none() && rt.find("home/undo").is_none());
    }

    #[test]
    fn a_worker_result_for_an_old_revision_cannot_replace_a_newer_tile() {
        let dir = tempfile::tempdir().expect("directory");
        let db = sheet_db::Db::open(&dir.path().join("sheet.db")).expect("open");
        let design = db.create("Catalog").expect("create");
        let mut h = home_with(&db);
        let (wake, ready) = std::sync::mpsc::channel();
        h.on_previews_ready(move || { let _ = wake.send(std::thread::current().id()); });
        assert!(!h.build_previews(&db, Duration::ZERO));
        let worker = ready.recv_timeout(Duration::from_secs(5)).expect("worker wake");
        assert_ne!(worker, std::thread::current().id());
        assert!(h.previews.is_empty(), "publication happens on the UI thread");

        let record = db.get(&design.id).expect("record");
        db.save(&design.id, &record.document, 0).expect("agent edit");
        h.refresh(&db);
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            h.build_previews(&db, Duration::ZERO);
            if let Some(thumb) = h.previews.get(&design.id) {
                assert_eq!(thumb.revision, 1);
                assert!(matches!(thumb.preview.as_deref(), Some(Preview::Empty)));
                break;
            }
            ready.recv_timeout(deadline.saturating_duration_since(Instant::now())).expect("new result");
        }
        assert!(!h.previews_pending());
        h.park();
    }

    #[test]
    fn only_permanent_deletion_removes_a_design() {
        let db = sheet_db::Db::in_memory().expect("db");
        let a = db.create("A").expect("design");
        let b = db.create("B").expect("design");
        let prior = db.create("Previous archive").expect("previous");
        db.set_archived(&prior.id, true).expect("prior archive");
        let mut home = home_with(&db);
        assert!(matches!(db.delete(&a.id), Err(sheet_db::DbError::NotArchived { .. })));
        home.delete_forever(&db, &a.id).expect("delete active design");
        home.refresh(&db);
        assert_eq!(listed(&home), ["B"]);
        assert!(matches!(db.get(&a.id), Err(sheet_db::DbError::NotFound { .. })));
        assert!(db.get(&b.id).is_ok());
        assert!(db.get(&prior.id).expect("prior archive is untouched").summary.archived_at.is_some());
    }

    /// A library on disk with `n` drawn designs, their thumbnails kept.
    fn kept_library(n: usize) -> (tempfile::TempDir, sheet_db::Db, Vec<String>) {
        let dir = tempfile::tempdir().expect("directory");
        let db = sheet_db::Db::open(&dir.path().join("sheet.db")).expect("open");
        let ids: Vec<_> = (0..n).map(|i| db.create(&format!("Design {i}")).expect("create").id).collect();
        let picture = Preview::Image(rune::Pixels::from_rgba(2, 1, vec![9; 8]));
        for id in &ids {
            write_thumb(&dir.path().join("thumbnails"), id, 0, db.asset_stamp().expect("stamp"), &picture);
        }
        (dir, db, ids)
    }

    fn live_home(db: &sheet_db::Db, dir: &Path) -> (Home, std::sync::mpsc::Receiver<()>) {
        let mut home = Home::new(sheet_render::Images::default(), sheet_shaders::Player::spawn(), Some(dir.join("thumbnails")));
        let (wake, ready) = std::sync::mpsc::channel();
        home.on_previews_ready(move || { let _ = wake.send(()); });
        home.refresh(db);
        (home, ready)
    }

    #[test]
    fn the_first_frame_has_every_kept_thumbnail_and_draws_none_again() {
        let (dir, db, ids) = kept_library(12);
        let (mut home, _) = live_home(&db, dir.path());
        home.show_kept(first_screen(&db, &dir.path().join("thumbnails")));
        assert!(ids.iter().all(|id| matches!(home.previews[id].preview.as_deref(), Some(Preview::Image(_)))));
        assert!(!home.previews_pending());
    }

    #[test]
    fn an_edited_design_shows_its_last_thumbnail_until_the_new_one_is_drawn() {
        let (dir, db, ids) = kept_library(3);
        let record = db.get(&ids[1]).expect("record");
        db.save(&ids[1], &record.document, 0).expect("edit");
        let (mut home, ready) = live_home(&db, dir.path());
        let mut shown = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(10);
        while home.previews_pending() {
            home.build_previews(&db, Duration::ZERO);
            shown.extend(home.previews.get(&ids[1]).map(|t| (t.stale, matches!(t.preview.as_deref(), Some(Preview::Image(_))))));
            let _ = ready.recv_timeout(Duration::from_millis(20));
            assert!(Instant::now() < deadline);
        }
        assert_eq!(home.previews.len(), 3);
        assert!(!home.previews[&ids[1]].stale && matches!(home.previews[&ids[1]].preview.as_deref(), Some(Preview::Empty)));
        assert!(shown.iter().filter(|(stale, _)| *stale).all(|(_, picture)| *picture));
        // Editing it again while Home is open leaves the picture up too.
        db.save(&ids[1], &record.document, 1).expect("edit");
        home.refresh(&db);
        assert!(home.previews.contains_key(&ids[1]) && home.previews_pending());
    }

    #[test]
    fn a_failed_thumbnail_keeps_the_last_one_and_is_tried_again_once_per_refresh() {
        let (dir, db, ids) = kept_library(1);
        let (mut home, _) = live_home(&db, dir.path());
        home.show_kept(first_screen(&db, &dir.path().join("thumbnails")));
        let shows_picture = |home: &Home| matches!(home.previews[&ids[0]].preview.as_deref(), Some(Preview::Image(_)));
        for _ in 0..2 {
            home.show_failed(&ids[0], 0);
            assert!(shows_picture(&home) && !home.previews_pending(), "a failure is not drawn in a loop");
            home.refresh(&db);
            assert!(shows_picture(&home) && home.previews_pending());
        }
        // With Home left open it is tried again too, but not forever.
        home.show_failed(&ids[0], 0);
        let (mut clock, mut tries) = (0., 0);
        while let Some(at) = home.retry_failed(&db, clock) {
            clock = at;
            if home.previews_pending() {
                tries += 1;
                home.show_failed(&ids[0], 0);
            }
        }
        assert!(tries == 6 && clock < 300., "{tries} tries in {clock} s");
        home.refresh(&db);
        home.loader = Default::default();
        while home.previews_pending() { home.build_previews(&db, Duration::MAX); }
        home.refresh(&db);
        assert!(!home.previews_pending(), "a drawing that worked is left alone");
    }

    #[test]
    fn the_window_does_not_wait_for_slow_thumbnails() {
        let (dir, _db, ids) = kept_library(3);
        let (path, thumbs) = (dir.path().join("sheet.db"), dir.path().join("thumbnails"));
        assert_eq!(first_screen_within(&path, &thumbs, Duration::from_secs(10)).len(), ids.len());
        let (release, stalled) = std::sync::mpsc::channel::<()>();
        let late = previews::within(Duration::from_millis(20), move || { let _ = stalled.recv(); vec![1] });
        assert!(late.is_empty());
        drop(release);
    }

    #[test]
    fn a_replaced_asset_draws_an_unchanged_design_again() {
        let (dir, db, ids) = kept_library(2);
        let dot = |c: u8| sheet_render::capture::encode_png(&rune::Pixels::from_rgba(1, 1, vec![c, c, c, 255])).expect("png");
        let asset = db.create_asset(None, "dot.png", "image/png", &dot(1)).expect("asset");
        let doc = db.get(&ids[0]).expect("record").document;
        let html = format!("<img src='/api/asset/{asset}' style='width:40px;height:40px'>");
        let plan = doc.import_html(&html, sheet_model::html::Target::Append { parent: None }).expect("html");
        let doc = doc.apply(&sheet_model::Transaction::new("Dot", plan.operations)).expect("apply").document;
        db.save(&ids[0], &doc, 0).expect("save");
        let (mut home, _) = live_home(&db, dir.path());
        home.loader = Default::default();
        while home.previews_pending() { home.build_previews(&db, Duration::MAX); }
        db.create_asset(None, "other.png", "image/png", &dot(2)).expect("asset");
        assert!(home.follow_assets(&db).expect("stamp") && home.previews_pending());
        assert!(matches!(home.previews[&ids[0]].preview.as_deref(), Some(Preview::Image(_))), "the old picture stays up");
        while home.previews_pending() { home.build_previews(&db, Duration::MAX); }
        assert!(!home.follow_assets(&db).expect("stamp") && !home.previews_pending());
    }

    #[test]
    fn a_new_asset_leaves_designs_without_one_alone() {
        let (dir, db, ids) = kept_library(2);
        db.create_asset(None, "dot.png", "image/png", &sheet_render::capture::encode_png(&rune::Pixels::from_rgba(1, 1, vec![1; 4])).expect("png")).expect("asset");
        let thumbs = dir.path().join("thumbnails");
        assert!(!db.mentions_assets(&ids[0]).expect("read"));
        let kept = first_screen(&db, &thumbs);
        assert_eq!(kept.len(), 2, "the old pictures show at once");
        let (mut home, _) = live_home(&db, dir.path());
        home.loader = Default::default();
        while home.previews_pending() { home.build_previews(&db, Duration::MAX); }
        for id in &ids {
            assert!(matches!(home.previews[id].preview.as_deref(), Some(Preview::Image(_))), "a blank page would draw as empty");
            assert_eq!(kept_thumbs(&thumbs)[id].1, db.asset_stamp().expect("stamp"));
        }
    }

    #[test]
    #[ignore = "release benchmark, see docs/performance.md"]
    fn kept_thumbnails() {
        let (dir, db, ids) = kept_library(24);
        let thumbs = dir.path().join("thumbnails");
        let (w, h) = (THUMB.0 as u32 * 2, THUMB.1 as u32 * 2);
        let pixels = (0..w * h).flat_map(|i| { let v = (i / 7 % 251) as u8 ^ (i / w) as u8; [v, v / 2, 255 - v, 255] }).collect();
        let picture = Preview::Image(rune::Pixels::from_rgba(w, h, pixels));
        for id in &ids { write_thumb(&thumbs, id, 0, db.asset_stamp().expect("stamp"), &picture); }
        for _ in 0..3 {
            let start = Instant::now();
            assert_eq!(first_screen(&db, &thumbs).len(), ids.len());
            let together = start.elapsed();
            let start = Instant::now();
            for (_, _, path) in kept_thumbs(&thumbs).values() { assert!(read_thumb(path).is_some()); }
            println!("kept thumbnails, together {}us, one at a time {}us", together.as_micros(), start.elapsed().as_micros());
        }
    }
}
