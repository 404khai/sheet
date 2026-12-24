//! The ⌘K palette: a floating search over every design, with New design and Settings beside
//! them. Arrows move, Return opens, Escape or a press outside closes.

use std::collections::HashMap;

use rune::{Color, El, Key, KeyEvent, ScrollSpec, TextEdit, Transition, Tx, col, el, row, text_input};
use sheet_db::{DesignHead, Listing};

use crate::widgets::Felt;
use crate::App;
use crate::shortcuts::{Bindings, Command};
use crate::icons::icon;
use crate::theme::{Theme, mo, ty};
use crate::widgets::{frosted_sheet, kbd, label};

pub struct Palette {
    pub query: TextEdit,
    /// The highlighted row.
    pub at: usize,
    /// Every active design, newest first, as listed when the palette opened.
    pub designs: Vec<DesignHead>,
    /// The project each design belongs to, by design id.
    pub projects: HashMap<String, String>,
}

/// One row the palette offers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Hit {
    Design { id: String, name: String, project: Option<String> },
    New,
    Settings,
    Welcome,
    GitTour,
}

impl Palette {
    /// The rows for the query: designs whose name holds every typed word, then the actions
    /// whose names match (both when nothing is typed).
    pub fn hits(&self) -> Vec<Hit> {
        let trimmed = self.query.text.trim();
        if trimmed.is_empty() {
            let mut out = Vec::with_capacity(self.designs.len().min(50) + 2);
            for d in self.designs.iter().take(50) {
                out.push(Hit::Design { id: d.id.clone(), name: d.name.clone(), project: self.projects.get(&d.id).cloned() });
            }
            out.push(Hit::New);
            out.push(Hit::Settings);
            return out;
        }
        let q = trimmed.to_lowercase();
        let words: Vec<&str> = q.split_whitespace().collect();
        let matches = |name: &str| {
            let n = name.to_lowercase();
            words.iter().all(|w| n.contains(w))
        };
        let action = |name: &'static str| matches(name) || matches(crate::i18n::text(name));
        let mut out: Vec<Hit> = self
            .designs
            .iter()
            .filter(|d| d.id.eq_ignore_ascii_case(&q) || matches(&d.name))
            .take(50)
            .map(|d| Hit::Design { id: d.id.clone(), name: d.name.clone(), project: self.projects.get(&d.id).cloned() })
            .collect();
        if action("New design") {
            out.push(Hit::New);
        }
        if action("Settings") {
            out.push(Hit::Settings);
        }
        if !crate::LINKED && (action("Show welcome") || matches("onboarding")) {
            out.push(Hit::Welcome);
        }
        if !crate::LINKED && (action("Show version control tour") || matches("git")) {
            out.push(Hit::GitTour);
        }
        out
    }
}

impl App {
    /// Opens the palette over whatever is on screen, with the field focused.
    pub fn open_palette(&mut self, tx: &mut Tx) {
        self.menu = None;
        let (designs, projects) = match &self.db {
            Ok(db) => (db.design_heads(Listing::Active).unwrap_or_default(), db.project_names().unwrap_or_default()),
            Err(_) => Default::default(),
        };
        self.palette = Some(Palette { query: TextEdit::new(""), at: 0, designs, projects });
        tx.focus("palette/input", false);
    }

    fn palette_pick(&mut self, hit: Hit, tx: &mut Tx) {
        self.palette = None;
        match hit {
            Hit::Design { id, .. } => self.open(&id),
            Hit::New => self.create(),
            Hit::Settings => self.open_settings(),
            Hit::Welcome => self.open_onboarding(tx),
            Hit::GitTour => self.open_git_tour(),
        }
    }

    /// Arrows, Return and Escape while the palette's field has focus.
    fn palette_key(&mut self, ev: &KeyEvent, tx: &mut Tx) -> bool {
        let Some(p) = self.palette.as_mut() else { return false };
        let n = p.hits().len();
        match ev.key {
            Key::Down | Key::Up if n > 0 => {
                p.at = if ev.key == Key::Down { (p.at + 1) % n } else { (p.at + n - 1) % n };
                crate::widgets::tick(tx);
                // The list follows the highlight.
                tx.scroll_into_view_in("palette/list", format!("palette/hit/{}", p.at));
                true
            }
            Key::Down | Key::Up => true,
            Key::Enter => {
                if let Some(hit) = p.hits().get(p.at).cloned() {
                    self.palette_pick(hit, tx);
                }
                true
            }
            Key::Escape => {
                self.palette = None;
                true
            }
            _ => false,
        }
    }
}

/// The list's geometry, fixed so the one highlight can be placed under any row by arithmetic
/// and glide there, instead of each row drawing (and blinking) a highlight of its own.
const ROW: f32 = 34.0;
const CAPTION: f32 = 28.0;
const LIST_PAD: f32 = 6.0;

/// Where row `n` starts in the list: its padding, the captions above it, the rows before it.
fn row_top(n: usize, designs: usize) -> f32 {
    let captions = usize::from(designs > 0) + usize::from(n >= designs);
    LIST_PAD + captions as f32 * CAPTION + n as f32 * ROW
}

fn hit_row(t: &Theme, hit: &Hit, n: usize, bindings: &Bindings) -> El {
    let (glyph, title, meta): (&'static str, String, String) = match hit {
        Hit::Design { name, project, .. } => ("file", name.clone(), project.clone().unwrap_or_default()),
        Hit::New => ("plus", tr!("New design").into(), bindings.display(Command::New)),
        Hit::Settings => ("settings", tr!("Settings").into(), bindings.display(Command::Settings)),
        Hit::Welcome => ("sparkles", tr!("Show welcome").into(), bindings.display(Command::Welcome)),
        Hit::GitTour => ("branch", tr!("Show version control tour").into(), bindings.display(Command::GitTour)),
    };
    let pick = hit.clone();
    let r = row().key(format!("palette/hit/{n}")).w_full().h(ROW).px(10.0).gap(10.0).items_center().focusable(true).felt()
        .label(title.clone())
        // A moving pointer takes the highlight as the arrows do. Only real movement counts:
        // the list scrolling under a resting pointer leaves the keyboard's row alone.
        .on_pointer_move(move |s: &mut App, _: rune::PointerPress| {
            if let Some(p) = s.palette.as_mut()
                && p.at != n
            {
                p.at = n;
            }
        })
        .on_press(move |s: &mut App, tx: &mut Tx| s.palette_pick(pick.clone(), tx))
        .child(icon(glyph, 14.0, t.muted_fg))
        .child(label(title, ty::SM, t.ink).truncate().grow(1.0).min_w(0.0));
    if meta.is_empty() { r } else { r.child(label(meta, ty::XS, t.muted_fg)) }
}

pub fn view(t: &Theme, p: &Palette, bindings: &Bindings) -> El {
    let input = text_input(&p.query, rune::TextStyle { size: 15.0, weight: 400.0, ..ty::MEDIUM })
        .key("palette/input")
        .w_full()
        .color(t.ink)
        .placeholder(tr!("Search designs and actions"), t.muted_fg)
        .label(tr!("Search designs"))
        .on_edit(|s: &mut App| match s.palette.as_mut() {
            Some(p) => &mut p.query,
            None => &mut s.scratch,
        })
        // A new query starts at the top.
        .on_input_change(|s: &mut App, _tx: &mut Tx| {
            if let Some(p) = s.palette.as_mut() {
                p.at = 0;
            }
        })
        .on_input_key(|s: &mut App, ev: &KeyEvent, tx: &mut Tx| s.palette_key(ev, tx));
    let hits = p.hits();
    let at = p.at.min(hits.len().saturating_sub(1));
    let designs = hits.iter().filter(|h| matches!(h, Hit::Design { .. })).count();
    let mut list = col().w_full().px(6.0).py(LIST_PAD);
    if !hits.is_empty() {
        // One soft slab under the rows. It glides to the highlighted row on a quick spring with
        // no overshoot; the rows' text never changes colour, so nothing flickers as it passes.
        let fill = if t.dark { Color::WHITE.alpha(0.08) } else { Color::BLACK.alpha(0.055) };
        list = list.child(el().key("palette/highlight").pin(Some(6.0), Some(0.0), Some(6.0), None).h(ROW).radius(8.0).continuous_corners().fill(fill)
            .offset(0.0, row_top(at, designs)).offset_motion(rune::Spring::new(0.16, 0.0)));
    }
    let caption = |s: &'static str| row().h(CAPTION).px(10.0).pt(6.0).items_center().child(label(s, ty::LABEL, t.muted_fg));
    if designs > 0 {
        list = list.child(caption(if p.query.text.trim().is_empty() { tr!("Recent") } else { tr!("Designs") }));
    }
    for (n, h) in hits.iter().enumerate() {
        if n == designs {
            list = list.child(caption(tr!("Actions")));
        }
        list = list.child(hit_row(t, h, n, bindings));
    }
    if hits.is_empty() {
        list = list.child(label(tr!("Nothing is named like “{{0}}”.", p.query.text.trim()), ty::SM, t.muted_fg).px(10.0).py(14.0));
    }
    let panel = frosted_sheet(t, col().key("palette").w(540.0).clip_rounded(14.0), 14.0, 0.76)
        .child(row().w_full().h(48.0).px(16.0).gap(10.0).items_center()
            .child(icon("search", 15.0, t.muted_fg))
            .child(el().grow(1.0).min_w(0.0).child(input))
            .child(kbd(t, "esc")))
        .child(el().w_full().h(1.0).fill(t.line.alpha(0.5)))
        .child(col().key("palette/list").w_full().max_h(400.0).scroll(ScrollSpec::default()).child(list))
        .animated_changes()
        .transition(Transition::scale(0.98).combined(Transition::opacity()))
        .transition_motion(mo::MENU_IN, mo::MENU_OUT)
        .enter_in_instant()
        .on_press(|_: &mut App| {});
    // Spotlight sits in the upper third, not the middle: the list grows down from the field.
    el().key("palette/backdrop").absolute(0.0, 0.0).w_full().h_full()
        .child(col().w_full().h_full().items_center().pt(120.0).child(panel))
        .fill(Color::BLACK.alpha(if t.dark { 0.3 } else { 0.1 }))
        .animated_changes()
        .transition(Transition::opacity())
        .transition_motion(mo::FADE_IN, mo::FADE_OUT)
        .on_press(|s: &mut App| s.palette = None)
}
