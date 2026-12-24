use std::collections::HashMap;
use std::sync::Arc;

use rune::{Color, El, Pixels, TextEdit, Tx, col, el, row, text_input};
use sheet_db::{Db, frame_grids::{Grid, LIMIT, MAX_SPACING}};
use sheet_model::{Namespace, NodeId};

use crate::{App, editor::Editor, theme::{Theme, ty}, widgets::{icon_button, label}};

#[derive(Default)]
pub(crate) struct FrameGrids {
    frames: HashMap<NodeId, Vec<Guide>>,
}

struct Guide {
    spec: Grid,
    fields: [TextEdit; 3],
    vertical: Pixels,
    horizontal: Pixels,
}

#[derive(Clone, Copy)]
enum Field {
    Size,
    Colour,
    Opacity,
}

impl Field {
    fn text(self, grid: Grid) -> TextEdit {
        TextEdit::new(match self {
            Self::Size => grid.spacing.to_string(),
            Self::Colour => format!("{:06X}", grid.rgb),
            Self::Opacity => grid.opacity.to_string(),
        })
    }

    fn apply(self, grid: &mut Grid, input: &str) -> Result<(), String> {
        let value = input.trim();
        match self {
            Self::Size => {
                grid.spacing = value.trim_end_matches("px").trim().parse::<u16>().ok()
                    .filter(|n| (1..=MAX_SPACING).contains(n))
                    .ok_or_else(|| format!("Enter a grid size from 1 to {MAX_SPACING} px."))?;
            }
            Self::Colour => {
                let digits = value.strip_prefix('#').unwrap_or(value);
                let hex = if digits.len() == 3 {
                    digits.chars().flat_map(|c| [c, c]).collect()
                } else {
                    digits.to_owned()
                };
                grid.rgb = u32::from_str_radix(&hex, 16).ok()
                    .filter(|_| hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
                    .ok_or("Enter a grid colour such as #4D6BFA.")?;
            }
            Self::Opacity => {
                grid.opacity = value.trim_end_matches('%').trim().parse::<u8>().ok()
                    .filter(|n| *n <= 100).ok_or("Enter a grid opacity from 0 to 100%.")?;
            }
        }
        Ok(())
    }
}

impl Guide {
    fn new(spec: Grid) -> Self {
        Self {
            spec,
            fields: [Field::Size, Field::Colour, Field::Opacity].map(|field| field.text(spec)),
            vertical: Pixels::new(),
            horizontal: Pixels::new(),
        }
    }

    fn sync_tile(&self, scale: f32) {
        let pixels = (f32::from(self.spec.spacing) * scale).round().clamp(1., 4096.) as u32;
        if self.vertical.size().0 == pixels {
            return;
        }
        let mut strip = vec![0; pixels as usize * 4];
        if pixels >= 3 {
            strip[..4].fill(255);
        }
        let strip: Arc<[u8]> = strip.into();
        self.vertical.set_shared(pixels, 1, strip.clone());
        self.horizontal.set_shared(1, pixels, strip);
    }
}

pub(crate) fn is_board(ed: &Editor, id: &str) -> bool {
    let Some(node) = ed.doc.element(id) else { return false };
    node.parent_id == ed.page && !ed.doc.is_page_node(id) && node.namespace == Namespace::Html
        && matches!(node.tag.as_str(), "div" | "main" | "section" | "article" | "aside" | "figure" | "header" | "footer")
        && (node.styles.get("overflow").is_some_and(|v| matches!(v.as_str(), "hidden" | "clip"))
            || ed.index.children(id).iter().any(|child| ed.doc.element(child).is_some())
            || ed.frame_grids.frames.contains_key(id))
}

impl FrameGrids {
    pub fn sync_tiles(&self, ed: &Editor, scale: f32) {
        if ed.prototype.is_some() { return; }
        for (frame, grids) in &self.frames {
            if ed.layout.by_node.contains_key(frame) {
                for guide in grids.iter().filter(|g| g.spec.visible) {
                    guide.sync_tile(ed.zoom * scale);
                }
            }
        }
    }

    pub fn paint(&self, ed: &Editor, id: &str, [_, _, w, h]: [f32; 4], mut content: El) -> El {
        let Some(grids) = self.frames.get(id) else { return content };
        if ed.prototype.is_some() || !is_board(ed, id) || w <= 0. || h <= 0. {
            return content;
        }
        for (index, guide) in grids.iter().enumerate().filter(|(_, g)| g.spec.visible && g.spec.opacity > 0) {
            let size = f32::from(guide.spec.spacing);
            let colour = Color::srgb(guide.spec.rgb).alpha(f32::from(guide.spec.opacity) / 100.);
            let lines = |strip| el().absolute(0., 0.).size(w, h)
                .pixels_tile(strip, [size, size]).pixels_tint(colour);
            content = content.child(el().key(format!("frame-grid/{id}/{index}")).absolute(0., 0.).size(w, h)
                .inert().a11y_hidden().child(lines(&guide.vertical)).child(lines(&guide.horizontal)));
        }
        content
    }
}

impl Editor {
    pub(crate) fn load_frame_grids(&mut self, db: &Db) {
        match db.frame_grids(&self.design.id) {
            Ok(saved) => {
                self.frame_grids.frames = saved.into_iter()
                    .map(|(id, specs)| (id, specs.into_iter().map(Guide::new).collect())).collect();
            }
            Err(e) => self.status = Some(format!("Could not read frame grids ({e}). Reopen the design to try again.")),
        }
    }

    fn change_grids(&mut self, db: &Db, frame: &str, edit: impl FnOnce(&mut Vec<Guide>) -> Result<(), String>) {
        if !is_board(self, frame) { return; }
        let guides = self.frame_grids.frames.entry(frame.to_owned()).or_default();
        let before = guides.iter().map(|g| g.spec).collect::<Vec<_>>();
        if let Err(e) = edit(guides) {
            self.status = Some(e);
            return;
        }
        let after = guides.iter().map(|g| g.spec).collect::<Vec<_>>();
        if before == after { return; }
        if after.is_empty() {
            self.frame_grids.frames.remove(frame);
        }
        if let Some(root) = self.top_root(&self.layout, frame) {
            self.frame_gens.insert(root, crate::editor::next_frame_gen());
        }
        if let Err(e) = db.set_frame_grids(&self.design.id, frame, &after) {
            self.status = Some(format!("Could not save grids ({e}). They apply until this design closes."));
        }
    }
}

fn add(grids: &mut Vec<Guide>) -> Result<(), String> {
    if grids.len() >= LIMIT {
        return Err(format!("Each frame can have up to {LIMIT} grids."));
    }
    let spacing = [8, 32, 16, 64, 4, 12, 24, 48].into_iter()
        .find(|s| !grids.iter().any(|g| g.spec.spacing == *s)).unwrap_or(8);
    let rgb = if grids.is_empty() { 0x4d6bfa } else { 0xee4e87 };
    grids.push(Guide::new(Grid { spacing, rgb, opacity: 10, visible: true }));
    Ok(())
}

fn field(t: &Theme, frame: &str, grid: &Guide, index: usize, part: Field) -> El {
    let (id, desc, width, suffix) = match part {
        Field::Size => ("spacing", tr!("spacing in pixels"), 58., "px"),
        Field::Colour => ("colour", tr!("hex colour"), 86., ""),
        Field::Opacity => ("opacity", tr!("opacity in percent"), 48., "%"),
    };
    let key = format!("prop/grid/{frame}/{index}/{id}");
    let frame = frame.to_owned();
    let target = frame.clone();
    let cancel = frame.clone();
    let commit = move |s: &mut App, _: &mut Tx| {
        s.with_editor(|e, db| e.change_grids(db, &target, |rows| {
            let Some(row) = rows.get_mut(index) else { return Ok(()) };
            let edit = &mut row.fields[part as usize];
            let result = part.apply(&mut row.spec, &edit.text);
            *edit = part.text(row.spec);
            result
        }));
    };
    let label_text = tr!("Grid {{0}} {{1}}", index + 1, desc);
    let input = text_input(&grid.fields[part as usize], ty::MONO_SM)
        .key(key).single_line().label(label_text.clone()).grow(1.0).min_w(0.0).color(t.ink)
        .on_input_key(move |s: &mut App, key, tx| {
            if key.key != rune::Key::Escape { return false; }
            if let Some(guide) = s.editor_mut().and_then(|ed| ed.frame_grids.frames.get_mut(&cancel)?.get_mut(index)) {
                guide.fields[part as usize] = part.text(guide.spec);
            }
            tx.blur();
            true
        })
        .on_edit(move |s: &mut App| s.editor_edit(|ed| {
            let guide = ed.frame_grids.frames.get_mut(&frame)?.get_mut(index)?;
            Some(&mut guide.fields[part as usize])
        }))
        .on_submit(commit.clone()).on_focus_lost(commit);
    row().w(width).h(28.).px(6.).gap(4.).radius(6.).items_center()
        .fill(t.field).border(1., t.field_edge).help(label_text)
        .children(matches!(part, Field::Colour).then(|| el().size(14., 14.).radius(4.).fill(Color::srgb(grid.spec.rgb))))
        .child(input)
        .children((!suffix.is_empty()).then(|| label(suffix, ty::XS, t.muted_fg)))
}

pub(crate) fn controls(t: &Theme, ed: &Editor, frame: &str) -> Option<El> {
    if !is_board(ed, frame) { return None; }
    let target = frame.to_owned();
    let grids = ed.frame_grids.frames.get(frame).map(Vec::as_slice).unwrap_or_default();
    let button = icon_button(t, "grids/add", "plus", tr!("Add a design grid to this frame"))
        .label(tr!("Add design grid")).disabled(grids.len() == LIMIT)
        .on_press(move |s: &mut App| s.with_editor(|e, db| e.change_grids(db, &target, add)));
    let mut body = col().w_full().gap(6.);
    for (i, grid) in grids.iter().enumerate() {
        let (toggle, remove) = (frame.to_owned(), frame.to_owned());
        let (eye, action) = if grid.spec.visible { ("eye", tr!("Hide")) } else { ("eye-off", tr!("Show")) };
        let name = format!("{action} grid {}", i + 1);
        let visibility = icon_button(t, &format!("grids/toggle/{i}"), eye, &name).label(name)
            .on_press(move |s: &mut App| s.with_editor(|e, db| e.change_grids(db, &toggle, |rows| {
                if let Some(row) = rows.get_mut(i) { row.spec.visible = !row.spec.visible; }
                Ok(())
            })));
        let remove = icon_button(t, &format!("grids/remove/{i}"), "minus", tr!("Remove grid"))
            .label(tr!("Remove grid {{0}}", i + 1))
            .on_press(move |s: &mut App| s.with_editor(|e, db| e.change_grids(db, &remove, |rows| {
                if i < rows.len() { rows.remove(i); }
                Ok(())
            })));
        body = body.child(row().w_full().gap(4.).items_center()
            .child(field(t, frame, grid, i, Field::Size))
            .child(field(t, frame, grid, i, Field::Colour))
            .child(field(t, frame, grid, i, Field::Opacity))
            .child(visibility).child(remove));
    }
    body = body.child(label(tr!("Only visible here. Not included in exports."), ty::XS, t.muted_fg).wrap().w_full());
    Some(crate::inspector::section(t, tr!("Design grids"), !grids.is_empty(), Some(button), (!grids.is_empty()).then_some(body)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grids_stay_on_their_frame_and_out_of_the_document() {
        let mut app = App::init_at(":memory:".into(), true);
        app.create();
        app.with_editor(|ed, db| {
            ed.add_rect(db, [0., 0., 100., 100.]);
            let shape = ed.selected.as_deref().expect("shape");
            assert!(!is_board(ed, shape));
            ed.add_frame(db, 450., 320., "Poster");
            let frame = ed.selected.clone().expect("frame");
            assert!(is_board(ed, &frame));
            let [x, y, ..] = ed.displayed_rect(&frame).expect("bounds");
            ed.add_rect(db, [x + 20., y + 20., 30., 30.]);
            assert!(!is_board(ed, ed.selected.as_deref().expect("child")));
            ed.select(Some(frame));
            ed.pixel_grid = false;
            ed.rulers = false;
        });
        let ed = app.editor().expect("editor");
        let frame = ed.selected.clone().expect("frame");
        let before = ed.doc.clone();
        let revision = ed.revision();
        let canvas_gen = ed.canvas_gen;
        let mut rt = rune::Runtime::new(app, crate::view, (1440., 900.), rune::Env::default());
        rt.frame(0.);
        for _ in 0..2 {
            rt.click("grids/add");
            rt.frame(0.016);
        }
        let fine = format!("frame-grid/{frame}/0");
        let coarse = format!("frame-grid/{frame}/1");
        assert!(rt.find(&fine).is_some());
        assert!(rt.find(&coarse).is_some());
        assert_eq!(rt.state.editor().expect("editor").canvas_gen, canvas_gen);
        let opacity = format!("prop/grid/{frame}/1/opacity");
        for (value, key, saved) in [("25", rune::Key::Enter, 25), ("90", rune::Key::Escape, 25)] {
            rt.click(&opacity);
            rt.key(rune::KeyEvent { key: rune::Key::Command('a'), mods: rune::Mods { cmd: true, ..Default::default() } });
            rt.paste(value);
            rt.key(rune::KeyEvent { key, mods: Default::default() });
            rt.frame(0.016);
            let guide = &rt.state.editor().expect("editor").frame_grids.frames[&frame][1];
            assert_eq!(guide.spec.opacity, saved);
            assert_eq!(guide.fields[Field::Opacity as usize].text, saved.to_string());
        }
        rt.update(|s, _| s.editor_mut().expect("editor").start_prototype(frame.clone(), 0.));
        rt.frame(0.016);
        assert!(rt.state.editor().expect("editor").prototype.is_some());
        assert!(rt.find(&fine).is_none() && rt.find(&coarse).is_none());
        rt.update(|s, _| s.editor_mut().expect("editor").stop_prototype());
        rt.frame(0.016);
        assert!(rt.find(&fine).is_some() && rt.find(&coarse).is_some());
        rt.click("grids/toggle/0");
        rt.frame(0.016);
        assert!(rt.find(&fine).is_none());
        assert!(rt.find(&coarse).is_some());
        rt.update(|s, _| s.with_editor(|ed, db| {
            assert!(!ed.pixel_grid && !ed.rulers);
            assert_eq!(ed.revision(), revision);
            assert!(Arc::ptr_eq(&before, &ed.doc));
            ed.frame_grids = Default::default();
            ed.load_frame_grids(db);
            let rows = &ed.frame_grids.frames[&frame];
            assert_eq!(rows.len(), 2);
            assert_eq!(rows[0].spec.spacing, 8);
            assert_eq!(rows[0].spec.opacity, 10);
            assert_eq!(rows[1].spec.opacity, 25);
            assert!(!rows[0].spec.visible && rows[1].spec.visible);
            assert_ne!(rows[0].spec.spacing, rows[1].spec.spacing);
        }));
        rt.frame(0.016);
        for _ in 0..2 {
            rt.click("grids/remove/0");
            rt.frame(0.016);
        }
        let ed = rt.state.editor().expect("editor");
        assert!(ed.frame_grids.frames.is_empty());
        assert!(rt.find(&fine).is_none() && rt.find(&coarse).is_none());
        assert_eq!(ed.revision(), revision);
    }

    #[test]
    fn editing_size_colour_and_opacity_does_not_change_other_grids() {
        let mut guides = Vec::new();
        add(&mut guides).expect("fine grid");
        add(&mut guides).expect("second grid");
        let second = guides[1].spec;
        let fine = &mut guides[0];
        Field::Size.apply(&mut fine.spec, "12px").expect("size");
        Field::Colour.apply(&mut fine.spec, "#3Bd").expect("rgb");
        Field::Opacity.apply(&mut fine.spec, "25%").expect("opacity");
        assert!(Field::Opacity.apply(&mut fine.spec, "101").is_err());
        assert!(Field::Size.apply(&mut fine.spec, "0").is_err());
        assert!(Field::Colour.apply(&mut fine.spec, "000000ff").is_err());
        assert_eq!(fine.spec, Grid { spacing: 12, rgb: 0x33bbdd, opacity: 25, visible: true });
        fine.sync_tile(1.);
        assert_eq!(fine.vertical.size(), (12, 1));
        fine.sync_tile(2.);
        assert_eq!(fine.horizontal.size(), (1, 24));
        assert_eq!(guides[1].spec, second);
    }
}
