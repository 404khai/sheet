//! The UI kits tab: browse a component library, see every variant drawn live, and place any of
//! it as layers. Kits other than shadcn/ui come from shadcn registries, one press away.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use rune::{Color, Drag, El, Phase, ScrollSpec, TextEdit, Tx, col, el, row, text_input};
use sheet_css::StyledTree;
use sheet_css::style::Overflow;
use sheet_kits::{Kit, Layer, Place, Saved};
use sheet_layout::Layout;
use sheet_model::{Document, NodeId, PropValue, Transaction};
use sheet_render::{Images, Paint};

use crate::App;
use crate::editor::Editor;
#[cfg(not(target_arch = "wasm32"))]
use crate::editor::LeftTab;
use crate::icons::{icon, solid};
use crate::menu::{Item, Menu};
use crate::theme::{Theme, ty};
use crate::widgets::{Felt, field_input, icon_button, label};

mod add;
pub(crate) use add::add_dialog;

const PAD: f32 = 12.0;
const GAP: f32 = 8.0;
const CAPTION: f32 = 20.0;
/// A tile's height for its width, and an example's, which fills the panel.
const TILE: f32 = 0.75;
const WIDE: f32 = 0.6;

type Shown = Option<Rc<Preview>>;

pub struct Kits {
    #[cfg(not(target_arch = "wasm32"))]
    store: Option<sheet_kits::store::Store>,
    #[cfg(not(target_arch = "wasm32"))]
    stamp: Option<std::time::SystemTime>,
    /// Kits already drawn again in this session, so one that fails is not tried forever.
    #[cfg(not(target_arch = "wasm32"))]
    redrawn: std::collections::HashSet<String>,
    /// Added kits, with when each was saved.
    kits: Vec<(Saved, Rc<Kit>)>,
    /// Kits on their way from the desktop.
    #[cfg(target_arch = "wasm32")]
    asked: Vec<Saved>,
    pub current: String,
    pub query: TextEdit,
    /// The component whose variants show, or the whole kit.
    pub item: Option<String>,
    previews: RefCell<HashMap<String, Shown>>,
    images_seen: std::cell::Cell<u64>,
    pub adding: add::Adding,
}

/// A component laid out once, painted at whatever size its tile has.
struct Preview {
    doc: Document,
    styled: StyledTree,
    layout: Layout,
    bounds: [f32; 4],
    waits: bool,
}

impl Preview {
    fn new(kit: &Kit, layers: &[Layer], images: &Images) -> Option<Preview> {
        let doc = sheet_kits::stage(kit, layers, false).ok()?;
        let ((styled, layout), waits) = Images::awaiting(|| sheet_render::lay_out(&doc, &None, images));
        let page = layout.boxes.first()?;
        let bounds = page.children.iter().map(|&i| bounds(&layout, &styled, i)).reduce(union)?;
        (bounds[2] > 0.0 && bounds[3] > 0.0).then_some(Preview { doc, styled, layout, bounds, waits })
    }

    /// Centred in `w` × `h`, shrunk to fit and never enlarged.
    fn paint(&self, images: &Images, w: f32, h: f32) -> El {
        const INSET: f32 = 10.0;
        let [x, y, bw, bh] = self.bounds;
        let k = ((w - INSET * 2.0) / bw).min((h - INSET * 2.0) / bh).min(1.0);
        let paint = Paint { layout: &self.layout, styled: &self.styled, doc: &self.doc, media: &sheet_render::NoMedia, images, skip: None, scale: 2.0 };
        let mut world = el().absolute(((w - bw * k) / 2.0 - x * k).round(), ((h - bh * k) / 2.0 - y * k).round())
            .size(self.layout.size.0, self.layout.size.1).scale_xy(k, k).origin(0.0, 0.0);
        for &r in paint.roots().iter() {
            world = world.children(paint.boxed_with(r, [0.0; 2], &|_| None, &|_, _, _, content| content));
        }
        world
    }
}

fn union([x, y, w, h]: [f32; 4], [a, b, c, d]: [f32; 4]) -> [f32; 4] {
    let (left, top) = (x.min(a), y.min(b));
    [left, top, (x + w).max(a + c) - left, (y + h).max(b + d) - top]
}

fn bounds(layout: &Layout, styled: &StyledTree, i: usize) -> [f32; 4] {
    let b = &layout.boxes[i];
    let style = &styled.nodes[b.styled].style;
    if style.overflow_x != Overflow::Visible || style.overflow_y != Overflow::Visible {
        return b.rect;
    }
    b.children.iter().map(|&c| bounds(layout, styled, c)).filter(|r| r[2] > 0.0 && r[3] > 0.0).fold(b.rect, union)
}

/// One thing to place: what a tile shows and what pressing it puts on the canvas.
#[derive(Clone)]
struct Choice {
    key: String,
    caption: String,
    layers: Vec<Layer>,
}

struct Section {
    title: String,
    wide: bool,
    choices: Vec<Choice>,
}

fn words(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for (i, c) in s.chars().enumerate() {
        match c {
            '-' | '_' => out.push(' '),
            c if i == 0 => out.extend(c.to_uppercase()),
            c if c.is_uppercase() => { out.push(' '); out.extend(c.to_lowercase()) }
            c => out.push(c),
        }
    }
    out
}

/// An option's name as a person reads it: `icon-sm` is "Icon small".
fn option(s: &str) -> String {
    let whole = s.split('-').map(|w| match w { "xs" => "extra small", "sm" => "small", "md" => "medium", "lg" => "large", "xl" => "extra large", w => w }).collect::<Vec<_>>().join(" ");
    words(&whole)
}

/// Every variant of a component, then the ways the kit itself uses it.
fn sections(kit: &Kit, name: &str) -> Vec<Section> {
    let Some(item) = kit.item(name) else { return Vec::new() };
    let mut out = Vec::new();
    let mut states = Vec::new();
    for prop in kit.atom_of(item).into_iter().flat_map(|a| &a.props) {
        let choice = |value: &PropValue, caption: String| Choice {
            key: format!("{name}/{}={value:?}", prop.name), caption, layers: kit.variant(item, &prop.name, value),
        };
        if prop.options.iter().all(|o| matches!(o, PropValue::Bool(_))) {
            // A state is worth a tile when it differs from how the component starts.
            states.extend(prop.options.iter().filter(|o| **o != prop.default)
                .map(|o| choice(o, if *o == PropValue::Bool(true) { words(&prop.name) } else { tr!("Not {{0}}", words(&prop.name).to_lowercase()) })));
        } else {
            let choices = prop.options.iter().map(|o| choice(o, o.as_text().map(option).unwrap_or_default())).collect();
            out.push(Section { title: words(&prop.name), wide: false, choices });
        }
    }
    if !states.is_empty() {
        out.push(Section { title: tr!("State").into(), wide: false, choices: states });
    }
    if out.is_empty() && kit.atom_of(item).is_some() {
        out.push(Section { title: tr!("Component").into(), wide: false, choices: vec![Choice { key: format!("{name}/standard"), caption: item.title.clone(), layers: kit.standard(item) }] });
    }
    if !item.examples.is_empty() {
        let choices = item.examples.iter().map(|e| Choice { key: format!("{name}/example/{}", e.name), caption: e.name.clone(), layers: e.nodes.clone() }).collect();
        out.push(Section { title: tr!("Examples").into(), wide: true, choices });
    }
    out
}

impl Kits {
    #[cfg_attr(target_arch = "wasm32", allow(unused_variables))]
    pub fn new(database: Option<std::path::PathBuf>) -> Kits {
        Kits {
            #[cfg(not(target_arch = "wasm32"))]
            store: database.as_deref().map(sheet_kits::store::Store::beside),
            #[cfg(not(target_arch = "wasm32"))]
            stamp: None,
            #[cfg(not(target_arch = "wasm32"))]
            redrawn: Default::default(),
            kits: Vec::new(),
            #[cfg(target_arch = "wasm32")]
            asked: Vec::new(),
            current: sheet_kits::DEFAULT.into(),
            query: TextEdit::new(""),
            item: None,
            previews: Default::default(),
            images_seen: Default::default(),
            adding: Default::default(),
        }
    }

    pub fn kit(&self) -> Rc<Kit> {
        thread_local!(static SHADCN: Rc<Kit> = Rc::new(sheet_kits::shadcn().clone()));
        self.kits.iter().find(|(k, _)| k.id == self.current).map(|(_, kit)| kit.clone()).unwrap_or_else(|| SHADCN.with(Rc::clone))
    }

    fn has(&self, id: &str) -> bool {
        id == sheet_kits::DEFAULT || self.kits.iter().any(|(k, _)| k.id == id)
    }

    /// Reads the kits on disk again when an agent or another window changed them.
    #[cfg(not(target_arch = "wasm32"))]
    fn refresh(&mut self) -> bool {
        let Some(store) = self.store.clone() else { return false };
        let stamp = store.stamp();
        if stamp == self.stamp {
            return false;
        }
        self.stamp = stamp;
        let saved = store.saved();
        let read: Vec<_> = saved.iter().filter(|k| !self.kits.iter().any(|(had, _)| had == *k)).filter_map(|k| match store.get(&k.id) {
            Ok(kit) => Some((k.clone(), kit)),
            Err(e) => { eprintln!("[sheet] {e}"); None }
        }).collect();
        self.keep(&saved);
        // Drawn by an older Sheet: shown as it is until its new drawing is saved.
        let old: Vec<String> = read.iter().filter(|(k, kit)| kit.drawing < sheet_kits::DRAWING && self.redrawn.insert(k.id.clone())).map(|(k, _)| k.id.clone()).collect();
        if !old.is_empty() {
            std::thread::spawn(move || for id in old {
                if let Err(e) = store.redraw(&id) { eprintln!("[sheet] {e}"); }
            });
        }
        for (k, kit) in read { self.put(k, kit); }
        true
    }

    /// Leaves out the kits that `saved` no longer lists.
    fn keep(&mut self, saved: &[Saved]) {
        self.kits.retain(|(k, _)| saved.iter().any(|s| s.id == k.id));
        if !self.has(&self.current) {
            self.show(sheet_kits::DEFAULT);
        }
    }

    fn put(&mut self, saved: Saved, kit: Kit) {
        let of = format!("{}/", saved.id);
        self.previews.get_mut().retain(|key, _| !key.starts_with(&of));
        self.kits.retain(|(k, _)| k.id != saved.id);
        self.kits.push((saved, Rc::new(kit)));
        self.kits.sort_by(|(a, _), (b, _)| a.id.cmp(&b.id));
    }

    /// Takes the desktop's list of added kits, and says which to fetch.
    #[cfg(target_arch = "wasm32")]
    pub fn follow(&mut self, saved: Vec<Saved>) -> Vec<Saved> {
        self.keep(&saved);
        let new: Vec<Saved> = saved.into_iter().filter(|k| !self.asked.contains(k) && !self.kits.iter().any(|(had, _)| had == k)).collect();
        self.asked.extend(new.iter().cloned());
        new
    }

    #[cfg(target_arch = "wasm32")]
    pub fn supply(&mut self, saved: &Saved, kit: Kit) {
        // Since asked for, it may have been removed.
        if self.asked.contains(saved) { self.put(saved.clone(), kit); }
        self.missed(saved);
    }

    #[cfg(target_arch = "wasm32")]
    pub fn missed(&mut self, saved: &Saved) {
        self.asked.retain(|k| k != saved);
    }

    /// Shows a kit that was just added.
    fn added(&mut self, kit: Kit) {
        let id = kit.id.clone();
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.stamp = None;
            self.refresh();
        }
        // The desktop's list says when it was saved.
        #[cfg(target_arch = "wasm32")]
        self.put(Saved { id: id.clone(), at: 0 }, kit);
        self.show(&id);
    }

    fn show(&mut self, id: &str) {
        self.current = id.to_owned();
        self.item = None;
        self.query = TextEdit::new("");
    }

    fn preview(&self, kit: &Kit, choice: &Choice, images: &Images) -> Shown {
        // Pictures that arrived since change how a component is laid out.
        let generation = images.generation();
        if self.images_seen.replace(generation) != generation {
            self.previews.borrow_mut().retain(|_, p| p.as_ref().is_some_and(|p| !p.waits));
        }
        let key = format!("{}/{}", kit.id, choice.key);
        if let Some(p) = self.previews.borrow().get(&key) {
            return p.clone();
        }
        let made = Preview::new(kit, &choice.layers, images).map(Rc::new);
        self.previews.borrow_mut().insert(key, made.clone());
        made
    }
}

pub fn poll(s: &mut App, tx: &mut Tx) -> bool {
    let mut changed = add::poll(s, tx);
    #[cfg(not(target_arch = "wasm32"))]
    if s.editor().is_some_and(|e| e.left == LeftTab::Kits) {
        changed |= s.kits.refresh();
    }
    let _ = &mut changed;
    changed
}

fn place(kit: Rc<Kit>, choice: Choice) -> impl Fn(&mut App, Option<[f32; 2]>) {
    move |s: &mut App, at: Option<[f32; 2]>| {
        let size = s.kits.preview(&kit, &choice, &s.images).map_or([320.0, 200.0], |p| [p.bounds[2], p.bounds[3]]);
        s.with_editor(|e, db| e.place_kit(db, &kit, &choice.caption, &choice.layers, size, at));
    }
}

impl Editor {
    /// Puts a kit's layers on the canvas: at `at` when dropped there, else inside the selected
    /// frame, else beside what the page has.
    fn place_kit(&mut self, db: &sheet_db::Db, kit: &Kit, name: &str, layers: &[Layer], [w, h]: [f32; 2], at: Option<[f32; 2]>) {
        // A stylesheet can lay a frame out too, so its computed display decides.
        let flows = |ed: &Editor, id: &NodeId| ed.slots.contains(id) || ed.styled.by_id.get(id).is_some_and(|&i| {
            let display = ed.styled.nodes[i].style.display;
            display.is_flex() || display.is_grid()
        });
        let (parent, spot) = if let Some(at) = at {
            let (parent, [x, y]) = self.draw_parent(at);
            if parent.as_ref().is_some_and(|id| !self.doc.accepts_children(id)) {
                self.status = Some("Drop into an editable slot, or outside the instance.".into());
                return;
            }
            let free = !parent.as_ref().is_some_and(|id| flows(self, id));
            (parent, free.then(|| (f64::from(at[0] - x - w / 2.0).round(), f64::from(at[1] - y - h / 2.0).round())))
        } else {
            let (inside, x, y) = self.place_insert(w.into(), h.into());
            match inside.filter(|id| self.selected.as_ref() == Some(id) && self.kit_placed.as_ref() != Some(id)) {
                Some(id) if flows(self, &id) => (Some(id), None),
                Some(id) => (Some(id), Some((x, y))),
                None => match self.media_spot(w.into(), h.into()) {
                    Ok((page, x, y)) => (page, Some((x, y))),
                    Err(message) => { self.status = Some(message); return }
                },
            }
        };
        let order = self.doc.next_order(parent.as_deref());
        let planned = match sheet_kits::plan(&self.doc, kit, layers, &Place { parent, order, at: spot }) {
            Ok(planned) => planned,
            Err(message) => { self.status = Some(message); return }
        };
        let Some(root) = planned.roots.first().cloned() else { return };
        self.transact(db, Transaction::new(format!("Add {name}"), planned.operations));
        if self.select_media(root.clone()) {
            self.expand_to(&root);
            self.kit_placed = Some(root);
        }
    }
}

/// The UI kits tab.
pub(crate) fn panel(t: &Theme, kits: &Kits, width: f32) -> El {
    let kit = kits.kit();
    let body = match kits.item.as_deref().filter(|n| kit.item(n).is_some()) {
        Some(name) => component(t, &kit, name, width),
        None => browse(t, kits, &kit, width),
    };
    col().key("kits-panel").w_full().grow(1.0).min_h(0.0).child(body)
}

fn kit_menu(kits: &Kits) -> Menu {
    let mut menu = Menu::new("kits/kit", |s: &mut App, id, _| match id {
        "+add" => add::open(s),
        "+update" => add::update(s),
        "+remove" => { let id = s.kits.current.clone(); remove(s, &id) }
        id => s.kits.show(id),
    });
    menu = menu.item(Item::new(sheet_kits::DEFAULT, sheet_kits::shadcn().name.clone()).checked(kits.current == sheet_kits::DEFAULT));
    for (_, kit) in &kits.kits {
        menu = menu.item(Item::new(kit.id.clone(), kit.name.clone()).checked(kits.current == kit.id));
    }
    menu = menu.separator().item(Item::new("+add", tr!("Add a UI kit…")).icon(&solid::PLUS));
    if kits.current != sheet_kits::DEFAULT {
        menu = menu.item(Item::new("+update", tr!("Update this kit"))).item(Item::new("+remove", tr!("Remove this kit")).destructive());
    }
    menu
}

/// Forgets an added kit. What designs already hold is theirs, and adding it again is one press.
fn remove(s: &mut App, id: &str) {
    let Some(name) = s.kits.kits.iter().find(|(k, _)| k.id == id).map(|(_, kit)| kit.name.clone()) else { return };
    let finish = move |s: &mut App, done: Result<(), String>| {
        let message = match done {
            Ok(()) => format!("Removed {name}. Designs keep the components they use."),
            Err(e) => e,
        };
        if let Some(e) = s.editor_mut() {
            e.status = Some(message);
        }
    };
    #[cfg(not(target_arch = "wasm32"))]
    {
        let Some(store) = &s.kits.store else { return };
        let done = store.remove(id);
        s.kits.refresh();
        finish(s, done);
    }
    #[cfg(target_arch = "wasm32")]
    crate::web::remove_kit(s, id.to_owned(), finish);
}

fn browse(t: &Theme, kits: &Kits, kit: &Rc<Kit>, width: f32) -> El {
    let picker = crate::inspector::dropdown(t, "kits/kit", kit.name.clone(), tr!("UI kit"), |s: &mut App| {
        let menu = kit_menu(&s.kits);
        s.open_menu(menu);
    }).has_popup(rune::HasPopup::Menu);
    let mut head = row().w_full().gap(6.0).items_center().child(col().grow(1.0).min_w(0.0).child(picker));
    if kit.id != sheet_kits::DEFAULT {
        let id = kit.id.clone();
        head = head.child(icon_button(t, "kits/remove", "trash", tr!("Remove this kit")).on_press(move |s: &mut App| remove(s, &id)));
    }
    head = head.child(icon_button(t, "kits/add", "plus", tr!("Add a UI kit")).on_press(add::open));
    let hint = tr!("Search {{0}} components", kit.items.len());
    let search = field_input(t, text_input(&kits.query, ty::SM).key("kits/search").w_full().color(t.ink)
        .placeholder(hint.clone(), t.muted_fg).label(hint).on_edit(|s: &mut App| &mut s.kits.query), "kits/search");
    let top = col().w_full().gap(6.0).px(PAD).pt(8.0).pb(8.0).child(head).child(search);

    let query = kits.query.text.trim().to_lowercase();
    let found = |name: &str, title: &str| query.is_empty() || name.contains(&query) || title.to_lowercase().contains(&query);
    let mut list = col().key("kits/list").w_full().px(PAD).pb(16.0);
    let mut any = false;
    for group in kit.groups() {
        let names: Rc<Vec<String>> = Rc::new(kit.items.iter().filter(|i| i.group == group && found(&i.name, &i.title)).map(|i| i.name.clone()).collect());
        if names.is_empty() { continue }
        any = true;
        let (columns, w) = grid(width);
        let (row_names, row_kit) = (names.clone(), kit.clone());
        list = list.child(heading(t, group_label(group), names.len())).child(
            col().key(format!("kits/group/{group}")).w_full().growth(rune::GrowthSpec::default()).virtual_rows(
                names.len().div_ceil(columns), w * TILE + CAPTION + GAP,
                move |_: &App, i| std::borrow::Cow::Owned(format!("kits/row/{}", names[i * columns])),
                move |s: &App, i| {
                    let t = &s.view_theme.get();
                    let mut cells = row().w_full().gap(GAP).pb(GAP);
                    for name in row_names.iter().skip(i * columns).take(columns) {
                        let Some(item) = row_kit.item(name) else { continue };
                        let choice = Choice { key: format!("{name}/standard"), caption: item.title.clone(), layers: row_kit.standard(item) };
                        let open = name.clone();
                        cells = cells.child(tile(t, s, &row_kit, choice, w, w * TILE, true, move |s: &mut App| s.kits.item = Some(open.clone())));
                    }
                    cells
                },
            ).virtual_rows_version((Rc::as_ptr(kit), group, &query, columns, w.to_bits(), kits.images_seen.get())),
        );
    }
    if !any {
        list = list.child(label(tr!("No components match."), ty::SM, t.muted_fg).pt(4.0));
    }
    if query.is_empty() && !kit.skipped.is_empty() {
        let names = kit.skipped.iter().take(24).map(|s| s.name.as_str()).collect::<Vec<_>>().join(", ");
        list = list.child(label(tr!("{{0}} more only work in a browser, so they are not listed.", kit.skipped.len()), ty::XS, t.muted_fg).wrap().w_full().pt(8.0).help(names));
    }
    col().w_full().grow(1.0).min_h(0.0).child(top)
        .child(col().key(format!("kits/scroll/{}/{query}", kit.id)).w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec::default()).child(list))
}

fn group_label(group: &str) -> &'static str {
    match group {
        "Actions" => tr!("Actions"),
        "Forms" => tr!("Forms"),
        "Navigation" => tr!("Navigation"),
        "Overlays" => tr!("Overlays"),
        "Feedback" => tr!("Feedback"),
        "Data" => tr!("Data"),
        "Layout" => tr!("Layout"),
        _ => tr!("More"),
    }
}

fn grid(width: f32) -> (usize, f32) {
    let inner = width - PAD * 2.0;
    let columns = ((inner + GAP) / (104.0 + GAP)).floor().max(1.0);
    (columns as usize, ((inner - GAP * (columns - 1.0)) / columns).floor())
}

fn heading(t: &Theme, title: impl Into<String>, count: usize) -> El {
    row().w_full().h(28.0).gap(6.0).items_center().child(label(title.into(), ty::LABEL, t.ink)).child(label(count.to_string(), ty::XS, t.muted_fg))
}

/// One component: its variants, states and examples.
fn component(t: &Theme, kit: &Rc<Kit>, name: &str, width: f32) -> El {
    let Some(item) = kit.item(name) else { return el() };
    let back = |s: &mut App| s.kits.item = None;
    let head = row().w_full().px(PAD - 6.0).pt(8.0).pb(4.0).gap(2.0).items_center()
        .child(icon_button(t, "kits/back", "chevron-left", tr!("All components")).on_press(back))
        .child(label(item.title.clone(), ty::MEDIUM, t.ink).truncate().grow(1.0).min_w(0.0))
        .child(label(kit.name.clone(), ty::XS, t.muted_fg).pr(6.0));
    let hint = label(tr!("Click to add, or drag onto the canvas."), ty::XS, t.muted_fg).wrap().w_full().px(PAD).pb(6.0);
    let mut list = col().w_full().px(PAD).pb(16.0);
    for section in sections(kit, name) {
        let (columns, w) = if section.wide { (1, width - PAD * 2.0) } else { grid(width) };
        let h = if section.wide { (w * WIDE).round() } else { w * TILE };
        let count = section.choices.len();
        let (choices, key, row_kit) = (Rc::new(section.choices), section.title.clone(), kit.clone());
        list = list.child(heading(t, section.title, count)).child(
            col().key(format!("kits/{name}/{key}")).w_full().growth(rune::GrowthSpec::default()).virtual_rows(
                count.div_ceil(columns), h + CAPTION + GAP,
                { let (key, name) = (key.clone(), name.to_owned()); move |_: &App, i| std::borrow::Cow::Owned(format!("kits/{name}/{key}/{i}")) },
                move |s: &App, i| {
                    let t = &s.view_theme.get();
                    let mut cells = row().w_full().gap(GAP).pb(GAP);
                    for choice in choices.iter().skip(i * columns).take(columns) {
                        let add = place(row_kit.clone(), choice.clone());
                        cells = cells.child(tile(t, s, &row_kit, choice.clone(), w, h, false, move |s: &mut App| add(s, None)));
                    }
                    cells
                },
            ).virtual_rows_version((Rc::as_ptr(kit), name, &key, columns, w.to_bits())),
        );
    }
    col().w_full().grow(1.0).min_h(0.0).child(head).child(hint)
        .child(col().key(format!("kits/component/{}/{name}", kit.id)).w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec::default()).child(list))
}

/// A live preview with its name. `quick` adds a corner button that places it without opening it.
#[allow(clippy::too_many_arguments)]
fn tile(t: &Theme, s: &App, kit: &Rc<Kit>, choice: Choice, w: f32, h: f32, quick: bool, press: impl Fn(&mut App) + 'static) -> El {
    let preview = s.kits.preview(kit, &choice, &s.images);
    // Kits draw on their own light page, as they land on the canvas.
    let mut stage = el().size(w, h).radius(8.0).continuous_corners().clip_rounded(8.0).fill(Color::WHITE)
        .border(1.0, t.line).group_border(t.component.alpha(0.6));
    stage = match &preview {
        Some(p) => stage.child(el().absolute(0.0, 0.0).size(w, h).inert().a11y_hidden().child(p.paint(&s.images, w, h))),
        None => stage.center().child(icon("component", 18.0, Color::BLACK.alpha(0.2))),
    };
    let caption = choice.caption.clone();
    if quick {
        let add = place(kit.clone(), choice.clone());
        stage = stage.child(el().key(format!("kit-add/{}", choice.key)).absolute(w - 28.0, 4.0).size(24.0, 24.0).radius(7.0).center()
            .group_fill(t.component).focusable(true).label(tr!("Add {{0}}", caption)).help(tr!("Add {{0}} to the canvas", caption))
            .child(icon("plus", 14.0, Color::TRANSPARENT).group_color(Color::WHITE))
            .on_press(move |s: &mut App| add(s, None)));
    }
    let drop = place(kit.clone(), choice.clone());
    let name = caption.clone();
    col().key(format!("kit/{}", choice.key)).w(w).gap(4.0).focusable(true).label(caption.clone()).hover_group_pointer()
        .felt()
        .child(stage)
        .child(label(caption, ty::XS, t.muted_fg).w(w).h(CAPTION - 4.0).truncate().group_color(t.ink))
        .on_press(press)
        .on_drag(move |s: &mut App, d: &mut Drag, tx: &mut Tx| {
            let Some(ed) = s.editor_mut() else { return };
            let [x, y] = d.window_point();
            let [vx, vy, w, h] = ed.viewport;
            let at = (x >= vx && x < vx + w && y >= vy && y < vy + h).then(|| ed.to_page([x - vx, y - vy]));
            match d.phase {
                Phase::Down => ed.kit_drag = None,
                Phase::Move => ed.kit_drag = at.map(|p| (name.clone(), p)),
                Phase::Up => {
                    let dragged = ed.kit_drag.take().is_some() && !d.cancelled();
                    if let Some(at) = at.filter(|_| dragged) {
                        crate::widgets::thud(tx);
                        drop(s, Some(at));
                    }
                }
            }
        })
}

/// The tab on a copy of a library: `SHEET_SCENE_KIT` picks the kit and `SHEET_SCENE_COMPONENT`
/// opens one component.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn scene(s: &mut App, dark: bool) {
    crate::scene_editor(s);
    if s.editor().is_none() {
        s.create();
    }
    s.kits.refresh();
    if let Ok(kit) = std::env::var("SHEET_SCENE_KIT") {
        s.kits.show(&kit);
    }
    s.kits.item = std::env::var("SHEET_SCENE_COMPONENT").ok();
    if let Ok(place_all) = std::env::var("SHEET_SCENE_PLACE") {
        let kit = s.kits.kit();
        for name in place_all.split(',') {
            let Some(item) = kit.item(name) else { continue };
            place(kit.clone(), Choice { key: format!("{name}/standard"), caption: item.title.clone(), layers: kit.standard(item) })(s, None);
        }
    }
    if dark {
        s.theme_choice = crate::ThemeChoice::Dark;
    }
    if let Some(e) = s.editor_mut() {
        e.left_open = true;
        e.set_left(LeftTab::Kits);
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn scene_add(s: &mut App) {
    scene(s, false);
    add::open(s);
    s.kits.adding.settle();
}

#[cfg(test)]
mod tests;
