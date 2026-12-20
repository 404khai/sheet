//! The design browser: one calm grid of designs, led by a blank canvas to start the next one.
//! A tile lifts toward the pointer; deleting is immediate and undoable for a few seconds.

mod previews;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use rune::{Color, Cx, El, ScrollSpec, Shadow, col, el, row};
use sheet_db::{DesignHead, Listing};

use crate::App;
use crate::icons::solid;
use crate::menu::{Anchor, Item, Menu};
use crate::theme::{Theme, mo, ty};
use crate::widgets::{Felt, chrome_glass, icon_button, kbd, label, theme_toggle};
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
    /// `None` for a file that could not be read or drawn.
    pub preview: Option<Rc<Preview>>,
}

impl Thumb {
    fn needs_redraw(&self) -> bool {
        self.awaiting.as_ref().is_some_and(|(seen, batch)| *seen != batch.generation())
    }
}

/// The most recent archive operation, while its shortcut to restore is visible.
pub struct PendingDelete {
    pub id: String,
    pub name: String,
    pub since: Instant,
}

/// How long an archived design can be brought back from its notice.
pub const UNDO_WINDOW: Duration = Duration::from_secs(6);

/// A design waiting on "Delete forever" to be confirmed: the dialog names it.
pub struct ConfirmDelete {
    pub id: String,
    pub name: String,
}

/// A widescreen cover at 2×. Other page shapes get room around the artwork.
const THUMB: (f32, f32) = (384.0, 216.0);
const THUMB_PAD: f32 = 16.0;
const INSET: f32 = 6.0;
const RADIUS: f32 = 18.0;
const CAPTION_H: f32 = 56.0;
/// The grid's widest measure and its side margin inside the card.
const MAX_W: f32 = 1240.0;
const PAD_X: f32 = 48.0;
/// Space between tiles, and the narrowest a column gets.
const GAP: f32 = 24.0;
const MIN_COL: f32 = 220.0;

fn tile_height(width: f32) -> f32 {
    INSET + (width - 2.0 * INSET) * THUMB.1 / THUMB.0 + CAPTION_H
}

pub struct Home {
    pub designs: Vec<DesignHead>,
    pub archived: bool,
    pub by_name: bool,
    pub list_view: bool,
    /// Thumbnails by design id.
    pub previews: HashMap<String, Thumb>,
    pub error: Option<String>,
    pub images: sheet_render::Images,
    pub player: sheet_shaders::Player,
    /// The tile under the pointer (`tile/<id>` or `home/new`), which lifts.
    pub hovered: Option<String>,
    pub pending_delete: Option<PendingDelete>,
    /// The design "Delete" is asking about, while its confirmation shows.
    pub confirm_delete: Option<ConfirmDelete>,
    /// Where thumbnails are kept between launches, so the file
    /// list shows without laying out and drawing every design again; `None` keeps none.
    pub thumbs: Option<PathBuf>,
    /// Row order and the viewport of a virtual grid. The New design tile is excluded.
    by_name_order: std::cell::OnceCell<Vec<usize>>,
    preview_range: std::ops::Range<usize>,
    grid_version: u64,
    loader: previews::Loader,
}

impl Home {
    pub fn new(images: sheet_render::Images, player: sheet_shaders::Player, thumbs: Option<PathBuf>) -> Home {
        Home { designs: Vec::new(), archived: false, by_name: false, list_view: false, previews: HashMap::new(), error: None, images, player, hovered: None, pending_delete: None, confirm_delete: None, thumbs, by_name_order: Default::default(), preview_range: 0..0, grid_version: 0, loader: Default::default() }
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
        let range = if self.archived || self.list_view {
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
        let cell = |row: usize| (row * columns).saturating_sub(1).min(count);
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

    pub fn listing(&self) -> Listing {
        if self.archived { Listing::Archived } else { Listing::Active }
    }

    /// Lists the files again and drops previews that are out of date. The previews themselves
    /// are built by [`Home::build_previews`] after the window appears.
    pub fn refresh(&mut self, db: &sheet_db::Db) {
        match db.design_heads(self.listing()) {
            Ok(list) => self.replace_designs(db, list),
            Err(e) => self.error = Some(format!("Your designs could not be listed: {e}. Nothing was changed; reopen Sheet to try again.")),
        }
    }

    pub fn replace_designs(&mut self, db: &sheet_db::Db, designs: Vec<DesignHead>) {
        if self.designs != designs {
            self.viewport_changed();
        }
        self.designs = designs;
        self.by_name_order.take();
        self.grid_version = self.grid_version.wrapping_add(1);
        self.error = None;
        // Keep thumbnails until their design changes or is permanently deleted, so an undone
        // delete shows its tile again at once.
        if !self.previews.is_empty() && let Ok(revisions) = db.design_revisions() {
            self.previews.retain(|id, thumb| revisions.get(id) == Some(&thumb.revision));
        }
    }

    /// Archives design `id`: off the grid, recoverable with [`Home::undo_delete`] for
    /// [`UNDO_WINDOW`], and from the Archived view after that.
    pub fn archive(&mut self, db: &sheet_db::Db, id: &str) -> Result<(), sheet_db::DbError> {
        let name = self.designs.iter().find(|d| d.id == id).map_or_else(|| "Untitled".to_owned(), |d| d.name.clone());
        db.set_archived(id, true)?;
        self.pending_delete = Some(PendingDelete { id: id.to_owned(), name, since: Instant::now() });
        Ok(())
    }

    /// Deletes design `id` for good. The store hard-deletes only archived designs, so it is
    /// archived first (again, if it already was). Its archive notice, if showing, goes too.
    pub fn delete_forever(&mut self, db: &sheet_db::Db, id: &str) -> Result<(), sheet_db::DbError> {
        db.set_archived(id, true)?;
        db.delete(id)?;
        if self.pending_delete.as_ref().is_some_and(|p| p.id == id) {
            self.pending_delete = None;
        }
        self.previews.remove(id);
        if let Some(dir) = &self.thumbs {
            remove_thumbs(dir, id, None);
        }
        Ok(())
    }

    /// Brings the last deleted design back. Returns whether there was one.
    pub fn undo_delete(&mut self, db: &sheet_db::Db) -> Result<bool, sheet_db::DbError> {
        let Some(p) = self.pending_delete.take() else { return Ok(false) };
        if let Err(e) = db.set_archived(&p.id, false) {
            self.pending_delete = Some(p);
            return Err(e);
        }
        Ok(true)
    }

    /// Dismisses the undo notice after its timeout. The document stays in Archived.
    pub fn expire_undo(&mut self, now: Instant) -> bool {
        if self.pending_delete.as_ref().is_some_and(|p| now.duration_since(p.since) >= UNDO_WINDOW) {
            self.pending_delete = None;
            return true;
        }
        false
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

/// The thumbnail kept for `id` at `revision` and `stamp`; an empty file is a page that draws nothing.
fn read_thumb(dir: &Path, id: &str, revision: i64, stamp: i64) -> Option<Preview> {
    let bytes = std::fs::read(thumb_path(dir, id, revision, stamp)?).ok()?;
    if bytes.is_empty() {
        return Some(Preview::Empty);
    }
    sheet_render::capture::decode_png(&bytes).ok().map(Preview::Image)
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
fn ago(ms: i64) -> String {
    let secs = ((sheet_db::now_ms() - ms) / 1000).max(0);
    const DAY: i64 = 86_400;
    match secs {
        0..=59 => "just now".into(),
        60..=3599 => format!("{}m ago", secs / 60),
        3600..=86_399 => format!("{}h ago", secs / 3600),
        _ if secs < 7 * DAY => format!("{}d ago", secs / DAY),
        _ if secs < 30 * DAY => format!("{}w ago", secs / (7 * DAY)),
        _ if secs < 365 * DAY => format!("{}mo ago", secs / (30 * DAY)),
        _ => format!("{}y ago", secs / (365 * DAY)),
    }
}

fn file_menu(anchor: Anchor, id: String) -> Menu {
    Menu::new(anchor, move |s: &mut App, action, _| s.file_action(&id, action))
        .item(Item::new("open", "Open").icon(&solid::FOLDER_OPEN))
        .item(Item::new("archive", "Archive").icon(&solid::ARCHIVE))
        .separator()
        .item(Item::new("delete", "Delete\u{2026}").icon(&solid::TRASH).destructive())
}

impl App {
    fn file_action(&mut self, id: &str, action: &str) {
        match action {
            "open" => self.open(id),
            "archive" => self.archive_design(id),
            "delete" => self.ask_delete(id),
            _ => {}
        }
    }

    fn open_file_menu(&mut self, id: String, anchor: Anchor) {
        self.open_menu(file_menu(anchor, id));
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
            self.close_tab(&id);
        }
        self.with_home(|h, db| {
            h.confirm_delete = None;
            let result = h.delete_forever(db, &id);
            h.refresh(db);
            if let Err(e) = result {
                h.error = Some(format!("This design could not be deleted: {e}. It is in Archived, unchanged; try again from there."));
            }
        });
    }

    /// Lifts the tile `key` under the pointer, and lowers it when the pointer leaves.
    fn hover_tile(&mut self, key: &str, on: bool) {
        if let crate::Screen::Home(h) = &mut self.screen {
            if on {
                h.hovered = Some(key.to_owned());
            } else if h.hovered.as_deref() == Some(key) {
                h.hovered = None;
            }
        }
    }
}

/// The artwork and caption lift together, leaving the pointer target in place.
fn frame(t: &Theme, lifted: bool, picture: El, caption: El) -> El {
    let radius = RADIUS - INSET;
    let well = el().w_full().aspect_ratio(THUMB.0 / THUMB.1)
        .radius(radius).continuous_corners().clip_rounded(radius)
        .fill(t.pane(t.canvas)).center()
        .on_hover_change_any(|on: bool, tx: &mut rune::Tx| {
            if on {
                crate::widgets::tick(tx);
            }
        })
        .child(picture);
    let shell = col().w_full().min_w(0.0).pt(INSET).px(INSET)
        .radius(RADIUS).continuous_corners();
    let shell = if t.vibrant_window() {
        // The window already supplies the blur. Rune paints outer shadows under
        // the whole card, so use a light-catching rim instead on clear surfaces.
        let (rest, raised, rim) = if t.dark { (0.055, 0.09, 0.14) } else { (0.26, 0.36, 0.48) };
        shell.fill(Color::WHITE.alpha(if lifted { raised } else { rest }))
            .border(0.5, Color::WHITE.alpha(rim))
    } else {
        let (y, blur, spread) = if lifted { (8.0, 18.0, -5.0) } else { (3.0, 8.0, -3.0) };
        shell.fill(if t.dark { t.surface_2 } else { t.surface })
            .box_shadow(Shadow { x: 0.0, y, blur, spread, color: t.shadow, inset: false })
            .box_shadow(Shadow { x: 0.0, y: 1.0, blur: 2.0, spread: 0.0, color: t.shadow.alpha(if t.dark { 0.22 } else { 0.045 }), inset: false })
            .box_shadow(Shadow { x: 0.0, y: 0.0, blur: 0.0, spread: 0.5, color: t.edge, inset: false })
    };
    shell.offset(0.0, if lifted { -3.0 } else { 0.0 }).offset_motion(mo::LIFT)
        .motion(mo::HOVER)
        .child(well)
        .child(caption)
}

fn caption(t: &Theme, title: &str, detail: String, action: El) -> El {
    let name = rune::TextStyle { weight: 550.0, tracking: -0.25, ..ty::MEDIUM };
    let secondary = if t.vibrant_window() { t.ink.alpha(0.72) } else if t.dark { t.muted_fg } else { t.muted_fg.alpha(0.88) };
    row().w_full().h(CAPTION_H).pl(8.0).pr(6.0).gap(6.0).items_center()
        .child(col().grow(1.0).min_w(0.0).gap(2.0)
            .child(label(title.to_owned(), name, t.ink).truncate_fade().help_when_truncated(title))
            .child(label(detail, ty::SM, secondary).truncate()))
        .child(action)
}

/// Reuse a single 2× dot tile across all blank canvases.
fn blank_canvas(t: &Theme) -> El {
    static DOT: std::sync::OnceLock<rune::Pixels> = std::sync::OnceLock::new();
    let dot = DOT.get_or_init(|| {
        let mut rgba = vec![0; 24 * 24 * 4];
        for y in 11..=12 {
            for x in 11..=12 {
                rgba[(y * 24 + x) * 4 + 3] = 255;
            }
        }
        rune::Pixels::from_rgba(24, 24, rgba)
    });
    let paper = if t.dark { t.well } else { t.surface_2 };
    el().w_full().h_full().center().fill(if t.vibrant_window() { paper.alpha(0.32) } else { paper })
        .pixels_tile(dot, [12.0, 12.0]).pixels_tint(t.ink.alpha(0.17))
}

/// Two loose sheets fan apart as the pointer approaches the plus.
fn new_picture(t: &Theme, hovered: bool) -> El {
    let paper = |fill| el().size(36.0, 44.0).radius(7.0).continuous_corners().center()
        .fill(fill)
        .box_shadow(Shadow { x: 0.0, y: 0.0, blur: 0.0, spread: 0.5, color: t.edge, inset: false })
        .box_shadow(Shadow { x: 0.0, y: 2.0, blur: 5.0, spread: -1.0, color: t.shadow, inset: false })
        .rotate_motion(mo::LIFT);
    let front = if t.dark { t.input.mix(t.ink, 0.04) } else { t.surface };
    blank_canvas(t).child(el().size(44.0, 48.0)
        .child(paper(if t.dark { t.input } else { t.surface_2 })
            .absolute(0.0, 1.0).rotate(if hovered { -0.34 } else { -0.21 }))
        .child(paper(front).absolute(8.0, 3.0).rotate(if hovered { 0.12 } else { 0.0 })
            .child(crate::icons::icon("plus", 18.0, t.ink))))
}

/// Fades a tile in a beat after the one before it, so the grid settles in reading order.
fn arrive(e: El, order: usize) -> El {
    e.transition(rune::Transition::offset(0.0, 8.0).combined(rune::Transition::opacity()))
        .transition_motion(mo::ENTER, mo::EXIT)
        .enter_delay(order.min(12) as f32 * 0.03)
}

/// The first tile starts a new design.
fn new_tile(t: &Theme, hovered: bool) -> El {
    const KEY: &str = "home/new";
    let footer = caption(t, "New design", "Blank canvas".into(), kbd(t, "⌘N"));
    arrive(
        col().key(KEY).w_full().min_w(0.0).radius(RADIUS)
            .hover_group_pointer()
            .focusable(true).label("New design")
            .felt().press_scale(0.985).motion(mo::HOVER)
            .on_hover_change(|s: &mut App, on: bool, _tx: &mut rune::Tx| s.hover_tile(KEY, on))
            .on_press(|s: &mut App, tx: &mut rune::Tx| {
                s.create();
                crate::tabs::reveal_active(s, tx);
            })
            .child(frame(t, hovered, new_picture(t, hovered), footer)),
        0,
    )
}

/// Keep the menu visible and the card raised while its menu is open.
fn tile(t: &Theme, d: &DesignHead, thumb: Option<&Thumb>, hovered: bool, menu_key: Option<&str>, order: usize) -> El {
    let key = format!("tile/{}", d.id);
    let (id_open, id_menu, id_more, hover_key) = (d.id.clone(), d.id.clone(), d.id.clone(), key.clone());
    let more_key = format!("more/{}", d.id);
    let menu_open = menu_key == Some(more_key.as_str());
    let lifted = hovered || menu_open;
    let picture = match thumb.map(|t| t.preview.as_deref()) {
        Some(Some(Preview::Image(px))) => el().w_full().h_full().pixels(px)
            .scale(if lifted { 1.02 } else { 1.0 }).scale_motion(mo::LEAN),
        Some(Some(Preview::Empty)) => blank_canvas(t).child(label("Blank canvas", ty::SM, t.muted_fg)),
        Some(None) => label("Preview unavailable", ty::SM, t.muted_fg),
        None => el(),
    };
    let more = el().key(more_key.clone()).size(28.0, 28.0).radius(9.0).center().hover(t.hover).focusable(true).felt().press_scale(mo::PRESS).motion(mo::HOVER)
        .fill(if menu_open { t.hover } else { Color::TRANSPARENT })
        .group_opacity(if menu_open { 0.9 } else { 0.54 }, 0.9)
        .label(format!("More options for {}", d.name))
        .help("More")
        .child(crate::icons::icon("more", 16.0, t.ink))
        .on_press(move |s: &mut App| s.open_file_menu(id_more.clone(), Anchor::Key(more_key.clone())));
    let note = if d.has_proposal { "Review draft in History".into() } else { format!("Edited {}", ago(d.updated_at)) };
    let footer = caption(t, &d.name, note, more);
    arrive(
        col().key(key).w_full().min_w(0.0).radius(RADIUS)
            .hover_group_pointer()
            .focusable(true).label(d.name.clone())
            .felt().press_scale(0.985).motion(mo::HOVER)
            .on_hover_change(move |s: &mut App, on: bool, _tx: &mut rune::Tx| s.hover_tile(&hover_key, on))
            .on_press(move |s: &mut App| s.open(&id_open))
            .on_secondary_press(move |s: &mut App, p: rune::PointerPress, _tx: &mut rune::Tx| s.open_file_menu(id_menu.clone(), p.into()))
            .child(frame(t, lifted, picture, footer)),
        order,
    )
}

/// What the header says under its title: how much is here and how fresh it is, or an
/// invitation when nothing is.
/// "Good evening, Deepanshu.": the part of the day on this computer's clock and the first
/// name on its account. Without a name it is just the greeting.
fn greeting() -> String {
    greet(jiff::ZonedDateTime::now().hour(), first_name())
}

fn greet(hour: i8, name: Option<&str>) -> String {
    let part = match hour {
        5..=11 => "Good morning",
        12..=16 => "Good afternoon",
        17..=21 => "Good evening",
        _ => "Up late",
    };
    match name {
        Some(n) => format!("{part}, {n}."),
        None => format!("{part}."),
    }
}

/// The first word of the account's full name (macOS, Windows and Linux all keep one), read
/// once. `None` when the account has no full name.
fn first_name() -> Option<&'static str> {
    static NAME: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    NAME.get_or_init(|| whoami::realname().ok().and_then(|n| n.split_whitespace().next().map(str::to_owned)))
        .as_deref()
}

fn summary(designs: &[DesignHead]) -> String {
    match designs {
        [] => "Nothing here yet. Start with a blank canvas, or ask your agent to make something.".into(),
        [d] => format!("1 design \u{b7} edited {}", ago(d.updated_at)),
        [d, ..] => format!("{} designs \u{b7} last edited {}", designs.len(), ago(d.updated_at)),
    }
}

pub fn view(s: &App, home: &Home, cx: &mut Cx<App>) -> El {
    let t = &s.theme(cx);
    s.view_theme.set(*t);
    #[cfg(target_os = "macos")]
    let leading = crate::window_material::page_header(cx, s.prefs.ui_scale);
    #[cfg(not(target_os = "macos"))]
    let leading = cx.chrome_insets().leading;
    let window_w = cx.window_width();

    // Search opens the ⌘K palette: a glass field leading the bar, the open tabs right after it.
    const SEARCH_W: f32 = 300.0;
    let search = chrome_glass(t, row().key("search").w(SEARCH_W).min_w(160.0).shrink().h(30.0).pl(10.0).pr(6.0).radius(10.0).continuous_corners().items_center().gap(8.0), 10.0)
        .hover(t.hover).focusable(true).felt().motion(mo::HOVER).label("Search designs")
        .child(crate::icons::icon("search", 14.0, t.muted_fg))
        .child(label("Search designs", ty::SM, t.muted_fg).grow(1.0))
        .child(kbd(t, "⌘K"))
        .on_press(|s: &mut App, tx: &mut rune::Tx| s.open_palette(tx));
    let tools = chrome_glass(t, row().h(32.0).px(2.0).gap(0.0).radius(10.0).continuous_corners().items_center(), 10.0)
        .child(theme_toggle(t, "theme"))
        .child(icon_button(t, "settings", "settings", "Settings  ⌘,").on_press(|s: &mut App| s.open_settings()));
    let bar = row().w_full().h(HEADER).pl(leading.max(12.0) + 14.0).pr(12.0).items_center().gap(10.0).window_drag();
    #[cfg(not(target_os = "macos"))]
    let bar = bar.child(crate::menu::file_button(t));
    let bar = bar
        .child(search)
        .child(row().grow(1.0).min_w(0.0).items_center().child(crate::tabs::strip(t, s, None)))
        .child(tools);

    // As many columns as fit; they share the width, so the grid's edges line up with the header.
    let content_w = (window_w - 2.0 * GUTTER).min(MAX_W) - 2.0 * PAD_X;
    let columns = (((content_w + GAP) / (MIN_COL + GAP)).floor() as usize).clamp(1, 6);
    let list = home.list_view || home.archived;
    let grid = if home.designs.len() > VIRTUAL_FROM {
        virtual_grid(home, columns, (content_w - GAP * (columns - 1) as f32) / columns as f32)
    } else {
        let mut grid = col().w_full().gap(6.0);
        if !list {
            grid = grid.grid_columns(&vec![rune::GridTrack::new(0.0, 1.0); columns]).gaps(GAP, GAP)
                .animated_changes().child(new_tile(t, home.hovered.as_deref() == Some("home/new")));
        }
        for (order, d) in (0..home.designs.len()).filter_map(|i| home.design_at(i)).enumerate() {
            grid = grid.child(design_cell(t, s, home, d, order + 1));
        }
        grid
    };

    let mut main = col().w_full().max_w(MAX_W).px(PAD_X).pt(44.0).pb(72.0).self_center();
    if let Some(err) = &home.error {
        main = main.child(row().w_full().mb(20.0).px(12.0).py(8.0).radius(10.0).continuous_corners().fill(t.destructive.alpha(0.1))
            .child(label(err.clone(), ty::SM, t.destructive).wrap().grow(1.0).min_w(0.0)));
    }
    if s.figma_import.importing_from_home() {
        main = main.child(label("Reading Figma layers…", ty::SM, t.muted_fg).key("home/figma-importing").mb(20.0));
    }
    main = main
        .child(col().w_full().gap(10.0).pb(36.0)
            .child(row().w_full().items_center().gap(8.0).flex_wrap()
                // A line to the person, not a label: the mono line below already counts designs.
                .child(label(if home.archived { "Archived, not forgotten.".to_owned() } else { greeting() }, ty::DISPLAY, t.ink).grow(1.0).min_w(0.0).wrap())
                .child(row().items_center().gap(8.0)
                    .child(crate::widgets::ghost(t, "home/archive", if home.archived { "Designs" } else { "Archived" })
                        .on_press(|s: &mut App| s.with_home(|home, db| {
                            home.archived = !home.archived;
                            home.refresh(db);
                        })))
                    .children((!home.archived).then(|| crate::menu::import_button(t)))))
            // The count and last edit as a quiet mono line; the empty hint stays a sentence.
            .child(if home.designs.is_empty() {
                label(summary(&home.designs), ty::SM, t.muted_fg).wrap()
            } else {
                label(summary(&home.designs).to_uppercase(), ty::MONO_CAPS, t.muted_fg).wrap()
            }))
        .child(grid);

    // The undo notice rises from the bottom of the card while an archive can still be taken back.
    let notice = home.pending_delete.as_ref().map(|p| {
        let undo = crate::widgets::ghost(t, "home/undo", "Undo").on_press(|s: &mut App| s.undo_delete());
        crate::widgets::toast_with(t, "home/archived", &format!("Archived \u{201c}{}\u{201d}", p.name), crate::widgets::Notice::Info, Some(undo), |s: &mut App| s.dismiss_delete())
    });
    let content = col().grow(1.0).min_w(0.0).min_h(0.0);
    #[cfg(not(target_os = "macos"))]
    let content = crate::widgets::card(t, content.h_full());
    let content = content
        .child(col().key("home/scroll").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec::default()).child(main))
        .child(col().pin(Some(0.0), None, Some(0.0), Some(20.0)).px(16.0).items_center().child(notice.unwrap_or_else(el)));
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

/// One design in the grid: a tile, or a line in the list and archive views.
fn design_cell(t: &Theme, s: &App, home: &Home, d: &DesignHead, order: usize) -> El {
    let id = d.id.clone();
    if home.archived {
        let forget = id.clone();
        return row().key(format!("archive/{id}")).w_full().items_center().gap(8.0)
            .child(label(d.name.clone(), ty::SM, t.ink).truncate().grow(1.0))
            .child(crate::widgets::ghost(t, &format!("delete/{id}"), "Delete forever")
                .on_press(move |s: &mut App| s.ask_delete(&forget)))
            .child(crate::widgets::ghost(t, &format!("restore/{id}"), "Restore")
                .on_press(move |s: &mut App| s.with_home(|h, db| {
                    if let Err(error) = db.set_archived(&id, false) {
                        h.error = Some(error.to_string());
                    } else {
                        if h.pending_delete.as_ref().is_some_and(|p| p.id == id) {
                            h.pending_delete = None;
                        }
                        h.refresh(db);
                    }
                })));
    }
    if home.list_view {
        return row().key(format!("tile/{id}")).w_full().h(34.0).px(8.0).items_center().gap(8.0)
            .hover(t.hover).focusable(true).label(d.name.clone())
            .child(label(d.name.clone(), ty::SM, t.ink).truncate().grow(1.0))
            .children(d.has_proposal.then(|| label("Review draft in History", ty::XS, t.accent)))
            .child(label(crate::panels::ago(d.updated_at), ty::XS, t.muted_fg))
            .on_press(move |s: &mut App| s.open(&id));
    }
    let menu_key = match s.menu.as_ref().map(|m| &m.anchor) {
        Some(Anchor::Key(k)) => Some(k.as_str()),
        _ => None,
    };
    let lifted = home.hovered.as_deref().is_some_and(|k| k.strip_prefix("tile/") == Some(d.id.as_str()));
    tile(t, d, home.previews.get(&d.id), lifted, menu_key, order)
}

/// The grid of a large library: only rows in view are built. A grid row holds `columns`
/// cells `cell_w` wide, the New design card first; the list and archive views hold one line.
fn virtual_grid(home: &Home, columns: usize, cell_w: f32) -> El {
    let list = home.list_view || home.archived;
    let per_row = if list { 1 } else { columns };
    let cells = home.designs.len() + usize::from(!list);
    let row_h = if list { 40.0 } else { tile_height(cell_w) + GAP };
    col().key("home/rows").w_full().growth(rune::GrowthSpec::default())
        .virtual_rows(
            cells.div_ceil(per_row),
            row_h,
            |_: &App, i| std::borrow::Cow::Owned(format!("home/row/{i}")),
            move |s: &App, i| {
                let crate::Screen::Home(home) = &s.screen else { return el() };
                let t = &s.view_theme.get();
                let mut cells_row = row().w_full().gap(GAP).pb(if list { 6.0 } else { GAP });
                for at in i * per_row..((i + 1) * per_row).min(cells) {
                    let cell = match at.checked_sub(usize::from(!list)) {
                        None => new_tile(t, home.hovered.as_deref() == Some("home/new")),
                        Some(k) => match home.design_at(k) {
                            Some(d) => design_cell(t, s, home, d, 0),
                            None => continue,
                        },
                    };
                    cells_row = cells_row.child(if list { cell } else { col().w(cell_w).min_w(0.0).child(cell) });
                }
                cells_row
            },
        )
        .virtual_fill(rune::VirtualFill::Lazy)
        .virtual_rows_version((list, columns, home.by_name, home.grid_version))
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

/// "Delete forever?": names the design and says it cannot come back.
fn delete_dialog(t: &Theme, name: &str) -> El {
    col().w(380.0).padding(18.0).gap(10.0)
        .key("home/confirm-delete/dialog").role("dialog").label(format!("Delete {name} forever?"))
        .modal(true, |s: &mut App| s.with_home(|h, _| h.confirm_delete = None))
        .child(label(format!("Delete \u{201c}{name}\u{201d} forever?"), ty::TITLE, t.ink).wrap().w_full())
        .child(label("Its pages, versions, drafts and comments are removed from this Mac. This cannot be undone. To keep it out of the way instead, archive it.", ty::SM, t.muted_fg).wrap().w_full())
        .child(row().w_full().gap(6.0).pt(6.0)
            .child(el().grow(1.0))
            .child(crate::widgets::ghost(t, "home/confirm-delete/cancel", "Cancel").on_press(|s: &mut App| s.with_home(|h, _| h.confirm_delete = None)))
            .child(crate::theme::gloss(t, t.destructive, row().key("home/confirm-delete/ok").h(28.0).px(12.0).radius(9.0).continuous_corners().items_center())
                .focusable(true).felt().press_scale(mo::PRESS).motion(mo::HOVER).hover_brightness(1.07)
                .child(label("Delete forever", ty::MEDIUM, Color::WHITE))
                .on_press(|s: &mut App| s.confirm_delete())))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn home_with(db: &sheet_db::Db) -> Home {
        let mut home = Home::new(sheet_render::Images::default(), sheet_shaders::Player::spawn(), None);
        home.refresh(db);
        home
    }

    fn listed(home: &Home) -> Vec<&str> {
        home.designs.iter().map(|d| d.name.as_str()).collect()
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
        let Ok(db) = sheet_db::Db::in_memory() else { panic!("db") };
        let (Ok(a), Ok(b)) = (db.create("A"), db.create("B")) else { panic!("create") };
        let mut home = home_with(&db);
        assert!(matches!(db.delete(&a.id), Err(sheet_db::DbError::NotArchived { .. })));
        home.archive(&db, &a.id).expect("archive");
        home.refresh(&db);
        assert_eq!(listed(&home), ["B"]);
        assert!(home.undo_delete(&db).expect("restore"));
        assert!(!home.undo_delete(&db).expect("already restored"));
        home.refresh(&db);
        assert!(listed(&home).contains(&"A"));

        home.archive(&db, &a.id).expect("archive again");
        home.archive(&db, &b.id).expect("archive next design");
        assert!(db.get(&a.id).is_ok(), "the earlier archived design still exists");
        let Some(since) = home.pending_delete.as_ref().map(|p| p.since) else { panic!("pending") };
        assert!(!home.expire_undo(since + Duration::from_secs(1)), "still undoable");
        assert!(db.get(&b.id).is_ok());
        assert!(home.expire_undo(since + UNDO_WINDOW));
        assert!(db.get(&b.id).is_ok(), "the archived design still exists");
        assert!(home.pending_delete.is_none() && home.error.is_none());

        db.set_archived(&a.id, false).expect("restore to active");
        home.delete_forever(&db, &a.id).expect("delete active design");
        home.delete_forever(&db, &b.id).expect("delete archived design");
        assert!(db.get(&a.id).is_err() && db.get(&b.id).is_err());
    }
}
