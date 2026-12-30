//! One draft shared by the fill picker and the code editor. Parameter changes
//! update the player directly. Only Apply writes to the selected element.
use std::sync::atomic::{AtomicU64, Ordering};
use super::*;
use rune::{ScrollSpec, TextEdit};
use serde_json::{Value, json};
use sheet_db::Db;
use sheet_model::Transaction;
use sheet_shaders::{Shader, ParamValue, Param, Params, HIDDEN_ATTRIBUTE, NAME_ATTRIBUTE, PARAMS_ATTRIBUTE, custom::{self, Custom}};

static NEXT_DRAFT_TOKEN: AtomicU64 = AtomicU64::new(1);

pub(crate) struct Draft {
    pub id: String,
    token: u64,
    pub shader: &'static Shader,
    pub params: Params,
    pub code_open: bool,
    code: TextEdit,
    fields: BTreeMap<String, TextEdit>,
    error: Option<String>,
    original: [Option<String>; 4],
}

const KEYS: [&str; 4] = [NAME_ATTRIBUTE, PARAMS_ATTRIBUTE, custom::ATTRIBUTE, HIDDEN_ATTRIBUTE];

fn snapshot(e: &Editor, id: &str) -> Option<[Option<String>; 4]> {
    let node = e.doc.element(id)?;
    Some(KEYS.map(|key| node.attributes.get(key).cloned()))
}

impl Draft {
    fn new(ed: &Editor, code_open: bool) -> Option<Self> {
        let id = ed.selected.clone()?;
        let original = snapshot(ed, &id)?;
        let shader = original[0].as_deref().and_then(sheet_shaders::get).or_else(|| sheet_shaders::all().first())?;
        let code = TextEdit::new(original[2].as_deref().unwrap_or(custom::STARTER));
        let raw = original[1].as_deref().and_then(|s| serde_json::from_str(s).ok()).unwrap_or_default();
        let program = Custom::parse(&code.text);
        let error = program.as_ref().err().cloned();
        let params = shader.with_custom(&raw, program.ok());
        let token = NEXT_DRAFT_TOKEN.fetch_add(1, Ordering::Relaxed);
        let mut d = Self { id, token, original, shader, params, code_open, code, error, fields: BTreeMap::new() };
        d.sync_fields();
        Some(d)
    }

    fn sync_fields(&mut self) {
        self.fields.clear();
        for (key, value) in &self.params.values {
            let text = match value {
                ParamValue::Number(n) => n.to_string(),
                ParamValue::Image(src) => src.clone(),
                _ => continue,
            };
            self.fields.insert(key.clone(), TextEdit::new(text));
        }
    }

    fn change(&mut self, key: &str, value: Value) {
        self.params.set(self.shader, key, &value);
        let text = match self.params.get(key) {
            Some(ParamValue::Number(n)) => n.to_string(),
            Some(ParamValue::Image(src)) => src.clone(),
            _ => return,
        };
        self.fields.insert(key.to_owned(), TextEdit::new(text));
    }

    fn choose(&mut self, shader: &'static Shader) {
        let image = self.params.image().unwrap_or_default();
        self.params = shader.with_custom(&json!({"image":image}), Custom::parse(custom::STARTER).ok());
        self.shader = shader;
        self.code = TextEdit::new(custom::STARTER);
        self.error = None;
        self.sync_fields();
    }

    fn compile(&mut self) -> bool {
        if let Some(program) = &self.params.custom
            && &*program.source == self.code.text.as_str()
            && self.shader.validate_custom(program).is_ok()
        {
            self.error = None;
            return true;
        }
        match Custom::parse(&self.code.text).and_then(|p| self.shader.validate_custom(&p).map(|()| p)) {
            Ok(program) => {
                self.params = self.shader.with_custom(&self.params.to_json(), Some(program));
                self.sync_fields();
                self.error = None;
                true
            }
            Err(error) => {
                self.error = Some(error);
                self.code_open = true;
                false
            }
        }
    }

    /// The starter grades no pixels at its defaults. Keep unmodified designs
    /// on the built-in program, also when only preset parameters changed.
    pub fn preview(&self) -> Params {
        let mut params = self.params.clone();
        if params.custom.as_ref().is_some_and(|program| program.is_identity(&params)) {
            params.values.truncate(self.shader.params.len());
            params.custom = None;
        }
        params
    }
}

fn update(ed: &mut Editor, edit: impl FnOnce(&mut Draft)) {
    if let Some(d) = &mut ed.shader_draft {
        edit(d);
        ed.refresh_shader_preview();
    }
}

fn start(ed: &mut Editor, code: bool) {
    ed.shader_draft = Draft::new(ed, code);
    ed.refresh_shader_preview();
}

pub(crate) fn cancel(s: &mut App) {
    if let Some(e) = s.editor_mut() {
        e.shader_draft = None;
        e.refresh_shader_preview();
    }
}

fn save(ed: &mut Editor, db: &Db) {
    let Some(mut d) = ed.shader_draft.take() else { return };
    if !d.compile() {
        ed.shader_draft = Some(d);
        return;
    }
    if ed.selected.as_ref() != Some(&d.id) || snapshot(ed, &d.id).as_ref() != Some(&d.original) {
        d.error = Some(tr!("This fill changed elsewhere. Close and reopen it to continue.").into());
        ed.shader_draft = Some(d);
        return;
    }
    let params = d.preview();
    let values = [Some(d.shader.name.clone()), Some(params.to_json_string()), params.custom.map(|p| p.source.to_string()), d.original[3].clone()];
    let mut changes = BTreeMap::new();
    for ((key, old), new) in KEYS.into_iter().zip(&d.original).zip(values) {
        if old != &new { changes.insert(key.to_owned(), new); }
    }
    if changes.contains_key(NAME_ATTRIBUTE) && let Some(previous) = d.original[0].as_deref().and_then(sheet_shaders::get)
        && ed.doc.element(&d.id).and_then(|n| n.attributes.get("aria-label")) == Some(&previous.label)
    {
        changes.insert("aria-label".into(), Some(d.shader.label.clone()));
    }
    if !changes.is_empty() {
        let ops = ed.attribute_operations(d.id.clone(), changes);
        let tx = Transaction::new("Edit shader", ops);
        if let Some(inverse) = ed.commit_with_assets(db, &tx, &[], false) {
            ed.record_undo(inverse);
        } else {
            d.error = ed.status.clone();
            ed.shader_draft = Some(d);
        }
    }
    ed.refresh_shader_preview();
}

fn apply(s: &mut App) { s.with_editor(save); }

fn open(s: &mut App, code: bool) {
    s.with_editor(|ed, db| {
        ed.refresh_assets(db);
        start(ed, code);
    });
}

pub(super) fn add_button(t: &Theme) -> El {
    icon_button(t, "shader/open", "sparkles", tr!("Add shader fill")).on_press(|s: &mut App| open(s, false))
}

pub(super) fn fill(t: &Theme, ed: &Editor) -> Option<El> {
    let id = ed.selected.as_ref()?;
    let node = ed.doc.element(id)?;
    let shader = sheet_shaders::get(node.attributes.get(NAME_ATTRIBUTE)?)?;
    let hidden = node.attributes.contains_key(HIDDEN_ATTRIBUTE);
    let shown = ed.shader_frames.nodes.get(id).map(|px| crate::editor_view::shader_tile(px, 20., 20.))
        .unwrap_or_else(|| icon("sparkles", 16., t.muted_fg));
    let button = row().key("shader/open").grow(1.).min_w(0.).h(30.).items_center().gap(7.).px(6.)
        .radius(7.).fill(t.field).border(1., t.field_edge).hover(t.hover).felt().focusable(true)
        .label(shader.label.clone()).help(tr!("Shader settings"))
        .child(el().size(20., 20.).clip_rounded(4.).center().child(shown))
        .child(label(shader.label.clone(), ty::SM, if hidden { t.muted_fg } else { t.ink }).truncate().grow(1.))
        .child(icon("chevron-down", 10., t.muted_fg)).on_press(|s: &mut App| open(s, false));
    let opacity = row().key("shader/opacity").h(30.).w(43.).center().radius(7.).fill(t.field).border(1., t.field_edge)
        .cursor(Cursor::ResizeEw).label(tr!("Fill opacity")).help(tr!("Drag to change"))
        .child(label(format!("{}%", (sheet_shaders::opacity(&node.attributes) * 100.).round()), ty::MONO_XS, t.ink))
        .on_drag(|s: &mut App, drag: &mut rune::Drag, _: &mut Tx| s.with_editor(|e, db| match drag.phase {
            rune::Phase::Down => {}
            rune::Phase::Move => e.scrub_shader_opacity(drag.dx),
            rune::Phase::Up => e.end_style_preview(db, drag.cancelled(), "Shader opacity"),
        }));
    let hide = icon_button(t, "shader/visibility", if hidden { "eye-off" } else { "eye" },
        if hidden { tr!("Show shader") } else { tr!("Hide shader") }).on_press(move |s: &mut App| s.with_editor(|e, db| {
            let Some(id) = e.selected.clone() else { return };
            let ops = e.attribute_operations(id, BTreeMap::from([(HIDDEN_ATTRIBUTE.into(), (!hidden).then(|| "true".into()))]));
            e.transact(db, Transaction::new("Toggle shader", ops));
        }));
    let remove = icon_button(t, "shader/remove", "minus", tr!("Remove shader")).on_press(|s: &mut App| s.with_editor(|e, db| {
        let Some(id) = e.selected.clone() else { return };
        let mut change: BTreeMap<_, _> = KEYS.map(|k| (k.to_owned(), None)).into();
        change.insert(sheet_shaders::OPACITY_ATTRIBUTE.to_owned(), None);
        if let Some(node) = e.doc.element(&id) && let Some(shader) = node.attributes.get(NAME_ATTRIBUTE).and_then(|n| sheet_shaders::get(n))
            && node.attributes.get("aria-label") == Some(&shader.label) { change.insert("aria-label".into(), None); }
        e.transact(db, Transaction::new("Remove shader", e.attribute_operations(id, change)));
    }));
    let selected = ed.inspection.declared.get("mix-blend-mode").cloned().unwrap_or_else(|| "normal".into());
    let modes = dropdown(t, "shader/blend", blend_label(&selected), tr!("Blend"), move |s| {
        let mut menu = Menu::new("shader/blend", |s, id, _| s.with_editor(|e, db| e.set_style(db, "mix-blend-mode", Some(id.into()))));
        for mode in ["normal", "multiply", "screen", "overlay", "darken", "lighten", "plus-lighter", "color-dodge", "color-burn",
            "hard-light", "soft-light", "difference", "exclusion", "hue", "saturation", "color", "luminosity"] {
            menu = menu.item(Item::new(mode, blend_label(mode)).checked(selected == mode));
        }
        s.open_menu(menu);
    });
    let body = col().w_full().gap(7.)
        .child(row().w_full().items_center().gap(3.).child(button).child(opacity).child(hide).child(remove))
        .child(row().w_full().items_center().gap(8.).child(label(tr!("Blend"), ty::SM, t.muted_fg)).child(el().grow(1.).min_w(0.).child(modes)))
        .child(crate::widgets::secondary(t, "shader/edit", tr!("Edit shader")).w_full().on_press(|s: &mut App| open(s, true)));
    Some(section(t, tr!("Fill"), true, None, Some(body)))
}

pub(super) fn colour(e: &mut Editor, key: &str, index: Option<usize>, value: String) {
    update(e, |d| {
        let value = if let Some(i) = index {
            let Some(ParamValue::Colors(list)) = d.params.get(key) else { return };
            let mut list = list.clone();
            let Some(c) = list.get_mut(i) else { return };
            *c = value;
            json!(list)
        } else { json!(value) };
        d.change(key, value);
    });
}

fn blend_label(mode: &str) -> String {
    match mode {
        "normal" => tr!("Normal").into(),
        "multiply" => tr!("Multiply").into(),
        "screen" => tr!("Screen").into(),
        "overlay" => tr!("Overlay").into(),
        "darken" => tr!("Darken").into(),
        "lighten" => tr!("Lighten").into(),
        "plus-lighter" => tr!("Plus lighter").into(),
        "color-dodge" => tr!("Color dodge").into(),
        "color-burn" => tr!("Color burn").into(),
        "hard-light" => tr!("Hard light").into(),
        "soft-light" => tr!("Soft light").into(),
        "difference" => tr!("Difference").into(),
        "exclusion" => tr!("Exclusion").into(),
        "hue" => tr!("Hue").into(),
        "saturation" => tr!("Saturation").into(),
        "color" => tr!("Color").into(),
        "luminosity" => tr!("Luminosity").into(),
        other => title(other),
    }
}

fn title(key: &str) -> String {
    if key.contains(' ') { return crate::i18n::message(key); }
    let mut out = String::new();
    for (i, c) in key.chars().enumerate() {
        if i > 0 && c.is_uppercase() { out.push(' '); }
        out.push(if i == 0 { c.to_ascii_uppercase() } else { c.to_ascii_lowercase() });
    }
    crate::i18n::message(&out)
}

fn commit_field(s: &mut App, key: &str) {
    let Some(e) = s.editor_mut() else { return };
    let Some(d) = &mut e.shader_draft else { return };
    let Some(input) = d.fields.get(key) else { return };
    let raw = input.text.trim();
    let value = match d.params.get(key) {
        Some(ParamValue::Image(src)) if raw != src => json!(raw),
        Some(ParamValue::Number(n)) if raw != n.to_string() => {
            let Some(v) = raw.parse::<f64>().ok().filter(|v| v.is_finite()) else { d.sync_fields(); return };
            json!(v)
        }
        _ => return,
    };
    update(e, |d| d.change(key, value));
}

fn input(t: &Theme, d: &Draft, key: &str, name: &str) -> El {
    let Some(value) = d.fields.get(key) else { return el() };
    let id = format!("shader/value/{key}");
    let (a, b, c) = (key.to_owned(), key.to_owned(), key.to_owned());
    let edit = text_input(value, ty::MONO_XS).single_line().key(id.clone()).label(name.to_owned()).w_full().color(t.ink)
        .placeholder(if key == "image" { tr!("Image URL") } else { "" }, t.muted_fg)
        .on_edit(move |s: &mut App| s.editor_edit(|e| e.shader_draft.as_mut()?.fields.get_mut(&a)))
        .on_submit(move |s: &mut App, _| commit_field(s, &b))
        .on_focus_change(move |s: &mut App, focused, _| if !focused { commit_field(s, &c); });
    field_input(t, edit, &id)
}

fn swatch_row(t: &Theme, p: &Param, name: &str, index: Option<usize>, css: &str) -> El {
    let paint = Paint::parse(css).unwrap_or_else(|| Paint::from_rgba(sheet_css::Rgba::BLACK));
    let key = format!("shader/colour/{}/{}", p.key, index.unwrap_or_default());
    let hex = format!("#{}", paint.hex);
    let alpha = paint.alpha;
    row().w_full().items_center().gap(7.)
        .child(label(name.to_owned(), ty::SM, t.muted_fg).grow(1.).min_w(0.).truncate())
        .child(swatch(t, key, paint, name, PaintTarget::Shader(p.key.clone(), index, css.into())))
        .child(label(hex, ty::MONO_SM, t.ink).w(58.))
        .child(label(format!("{alpha}%"), ty::MONO_XS, t.muted_fg).w(32.))
}

fn image(t: &Theme, ed: &Editor, d: &Draft, key: &str, src: &str) -> El {
    let name = ed.assets.iter().find(|a| a.src() == src).map_or(tr!("Choose image"), |a| a.name.as_str());
    let picker = dropdown(t, "shader/image", name.into(), tr!("Image"), |s| {
        let mut menu = Menu::new("shader/image", |s, id, tx| {
            if id == "upload" {
                let options = rune::FileDialogOptions { title: tr!("Choose image").into(), ..Default::default() }.filter("Images", &["png", "jpg", "jpeg", "gif", "webp"]);
                let target = s.editor().and_then(|e| {
                    let d = e.shader_draft.as_ref()?;
                    Some((e.design.id.clone(), d.id.clone(), d.token))
                });
                crate::files::pick(tx, options, move |s: &mut App, result, _| s.with_editor(|e, db| {
                    let Some(d) = &e.shader_draft else { return };
                    if !target.as_ref().is_some_and(|(design, id, token)| design == &e.design.id && id == &d.id && *token == d.token) { return; }
                    match result {
                        Ok(Some(files)) => if let Some(file) = files.first() {
                            if let Some(src) = e.upload_shader_image(db, file) { update(e, |d| d.change("image", json!(src))); }
                            else if let Some(d) = &mut e.shader_draft { d.error = e.status.clone(); }
                        },
                        Err(err) => if let Some(d) = &mut e.shader_draft { d.error = Some(err.to_string()); },
                        _ => {}
                    }
                }));
            } else if let Some(e) = s.editor_mut() {
                update(e, |d| d.change("image", json!(if id == "clear" { "" } else { id })));
            }
        }).item(Item::new("upload", tr!("Upload image"))).item(Item::new("clear", tr!("None")));
        if let Some(e) = s.editor() && !e.assets.is_empty() {
            menu = menu.separator();
            for a in &e.assets { menu = menu.item(Item::new(a.src(), a.name.clone())); }
        }
        s.open_menu(menu);
    });
    let thumb = (!src.is_empty()).then(|| ed.images.thumb(src, 64)).flatten().map(|px| el().size(28.,28.).clip_rounded(5.).pixels_fit(&px, rune::SurfaceFit::Fit));
    col().w_full().gap(5.).child(row().w_full().gap(6.).items_center()
        .child(label(tr!("Image"), ty::SM, t.muted_fg)).children(thumb)
        .child(el().grow(1.).min_w(0.).child(picker)))
        .child(input(t, d, key, tr!("Image URL")).help(tr!("Image URL")))
}

fn control(t: &Theme, ed: &Editor, d: &Draft, p: &Param, name: String) -> El {
    let Some(value) = d.params.get(&p.key) else { return el() };
    let key = p.key.clone();
    let id = format!("shader/param/{key}");
    let caption = || label(name.clone(), ty::SM, t.muted_fg).w(94.).truncate().help(name.clone());
    let line = || row().w_full().gap(6.).items_center().child(caption());
    match value {
        ParamValue::Number(n) => {
            let (lo, hi) = (p.min.unwrap_or(0.), p.max.unwrap_or(1.));
            // A frame is a millisecond offset. Keep the track useful for short animations.
            let hi = if key == "frame" { n.max(30000.) } else { hi };
            let discrete = hi - lo >= 100. || matches!(key.as_str(), "count" | "bandCount" | "colorSteps" | "noiseIterations" | "swirlIterations" | "octaveCount" | "stepsPerColor");
            let step = p.step.unwrap_or(if discrete { 1. } else { 0.01 });
            let initial = *n;
            let track = crate::widgets::slider_track(t, &id, &name, ((*n-lo)/(hi-lo)) as f32, 20, move |s, v, phase, _| {
                let v = match phase {
                    Slide::Moving if v >= 1. => hi,
                    Slide::Moving => lo + (f64::from(v) * (hi-lo) / step).round() * step,
                    Slide::Done { cancelled: true } => initial,
                    Slide::Done { cancelled: false } => return,
                };
                if let Some(e) = s.editor_mut() { update(e, |d| d.change(&key, json!((v * 10000.).round() / 10000.))); }
            });
            line().child(el().grow(1.).min_w(0.).child(track)).child(el().w(64.).child(input(t, d, &p.key, &name)))
        }
        ParamValue::Toggle(on) => line().child(el().grow(1.)).child(crate::widgets::switch(t, &id, &name, *on, move |s, v, _| {
            if let Some(e) = s.editor_mut() { update(e, |d| d.change(&key, json!(v))); }
        })),
        ParamValue::Choice(value) => {
            let current = value.clone();
            let options = p.options.clone();
            let anchor = id.clone();
            line().child(el().min_w(0.).grow(1.).child(dropdown(t, &id, title(value), &name, move |s| {
                let key = key.clone();
                let mut menu = Menu::new(anchor.as_str(), move |s, v, _| {
                    if let Some(e) = s.editor_mut() { update(e, |d| d.change(&key, json!(v))); }
                });
                for choice in &options { menu = menu.item(Item::new(choice, title(choice)).checked(*choice == current)); }
                s.open_menu(menu);
            })))
        }
        ParamValue::Image(src) => image(t, ed, d, &key, src),
        ParamValue::Color(c) => swatch_row(t, p, &name, None, c),
        ParamValue::Colors(colors) => {
            let mut rows = col().w_full().gap(5.);
            for (i, c) in colors.iter().enumerate() {
                let mut r = row().w_full().items_center().gap(4.)
                    .child(el().min_w(0.).grow(1.).child(swatch_row(t, p, &format!("{} {}", tr!("Colour"), i + 1), Some(i), c)));
                if colors.len() > 1 {
                    let mut list = colors.clone();
                    list.remove(i);
                    let key = key.clone();
                    r = r.child(icon_button(t, &format!("{id}/remove/{i}"), "minus", tr!("Remove colour")).on_press(move |s: &mut App| {
                        if let Some(e) = s.editor_mut() { update(e, |d| d.change(&key, json!(list))); }
                    }));
                }
                rows = rows.child(r);
            }
            if colors.len() < p.max.unwrap_or(10.).min(10.) as usize {
                let mut list = colors.clone();
                list.push("#ffffff".into());
                rows = rows.child(ghost(t, &format!("{id}/add"), tr!("Add colour")).on_press(move |s: &mut App| {
                    if let Some(e) = s.editor_mut() { update(e, |d| d.change(&key, json!(list))); }
                }));
            }
            rows
        }
    }
}

fn parameters(t: &Theme, ed: &Editor, d: &Draft) -> El {
    let mut list = col().w_full().gap(7.);
    let mut params: Vec<_> = d.shader.params.iter().map(|p| (p, title(&p.key))).collect();
    if let Some(program) = &d.params.custom {
        params.extend(program.params.iter().zip(&program.labels).map(|(p, name)| {
            let name = title(name);
            let name = if d.shader.params.iter().any(|base| p.key.strip_prefix("custom.") == Some(base.key.as_str())) {
                format!("{name} · WGSL")
            } else { name };
            (p, name)
        }));
    }
    params.sort_by_key(|(p, _)| match p.key.as_str() {
        "image" => 0,
        "colorTint" | "colors" => 1,
        "custom.highlight" | "custom.shadow" => 2,
        "speed" | "scale" | "custom.contrast" | "custom.dispersion" => 3,
        "frame" => 6,
        _ if p.key.starts_with("custom.") => 1,
        _ => 5,
    });
    for (p, name) in params {
        let name = match p.key.as_str() {
            "colorTint" => tr!("Tint").to_owned(),
            "colorBack" => tr!("Background").to_owned(),
            "frame" => tr!("Time offset (ms)").to_owned(),
            _ => name,
        };
        list = list.child(el().w_full().key(format!("shader/row/{}", p.key)).child(control(t, ed, d, p, name)));
    }
    list
}

fn gallery(t: &Theme, ed: &Editor, d: &Draft) -> El {
    let mut grid = row().w_full().flex_wrap().gap(5.);
    for shader in sheet_shaders::all() {
        let selected = shader.name == d.shader.name;
        let preview = ed.shader_frames.gallery.get(shader.name.as_str())
            .map(|px| crate::editor_view::shader_tile(px, 40., 32.))
            .unwrap_or_else(|| label(shader.label.clone(), ty::XS, t.muted_fg).w(38.).truncate());
        let tile = el().size(44., 36.).radius(8.).center().focusable(true).felt().hover(t.hover)
            .border(if selected { 2. } else { 1. }, if selected { t.accent } else { t.edge })
            .key(format!("shader/preset/{}", shader.name)).label(shader.label.clone()).help(shader.label.clone())
            .child(el().size(40., 32.).clip_rounded(6.).center().child(preview))
            .on_press(move |s: &mut App| {
                if !selected && let Some(e) = s.editor_mut() { update(e, |d| d.choose(shader)); }
            });
        grid = grid.child(tile);
    }
    grid
}

fn preview(s: &mut App) {
    if let Some(e) = s.editor_mut() { update(e, |d| { d.compile(); }); }
}

fn back(s: &mut App) {
    if let Some(e) = s.editor_mut() { update(e, |d| if d.compile() { d.code_open = false; }); }
}

fn show_code(s: &mut App) {
    if let Some(e) = s.editor_mut() { update(e, |d| d.code_open = true); }
}

pub(crate) fn panel(t: &Theme, ed: &Editor, d: &Draft, (width, height): (f32, f32)) -> El {
    let h = (height - 72.).clamp(240., if d.code_open { 620. } else { 740. });
    let w = (width - 32.).clamp(285., if d.code_open { 990. } else { 322. });
    let split = d.code_open && w >= 660.;
    let head = row().w_full().h(46.).px(14.).gap(8.).items_center().border_sides([0.,0.,1.,0.], t.line)
        .child(icon("sparkles", 16., t.ink))
        .child(label(if d.code_open { format!("{} · WGSL", d.shader.label) } else { tr!("Fill").to_owned() }, ty::MEDIUM, t.ink).grow(1.).min_w(0.).truncate())
        .child(icon_button(t, "shader/reset", "reset", tr!("Reset shader")).on_press(|s: &mut App| {
            if let Some(e) = s.editor_mut() { update(e, |d| d.choose(d.shader)); }
        }))
        .child(icon_button(t, "shader/close", "close", tr!("Close")).on_press(cancel));
    let mut foot = row().w_full().h(52.).px(12.).items_center().gap(8.).border_sides([1.,0.,0.,0.], t.line);
    if d.code_open {
        foot = foot.child(ghost(t, "shader/back", tr!("Back to fill")).on_press(back))
            .child(el().grow(1.)).child(ghost(t, "shader/preview", tr!("Preview")).on_press(preview));
    } else {
        foot = foot.child(ghost(t, "shader/cancel", tr!("Cancel")).on_press(cancel)).child(el().grow(1.));
    }
    foot = foot.child(primary(t, "shader/apply", tr!("Apply")).on_press(apply));
    let mut panel = col().w(w).h(h).child(head);
    let error = d.error.as_ref().map(|msg| col().w_full().h(68.).px(12.).py(6.).scroll(ScrollSpec::default())
        .child(label(msg.clone(), ty::MONO_XS, t.destructive).wrap_anywhere().w_full()));
    let body_h = (h - 98. - if error.is_some() { 68. } else { 0. }).max(72.);
    let mut side = col().key(format!("shader/controls/{}/{}", d.shader.name, d.code_open))
        .h(body_h).w(if split { 300. } else { w }).scroll(ScrollSpec::default());
    let mut list = col().w_full().padding(14.).gap(12.);
    if d.code_open {
        if let Some(frame) = ed.shader_frames.nodes.get(&d.id) {
            let [_, _, width, height] = ed.displayed_rect(&d.id).unwrap_or([0., 0., 4., 3.]);
            let fit = (272. / width.max(1.)).min(132. / height.max(1.));
            list = list.child(el().w_full().h(132.).radius(8.).clip_rounded(8.).fill(t.well).center()
                .child(crate::editor_view::shader_tile(frame, width * fit, height * fit)));
        }
    } else {
        list = list.child(gallery(t, ed, d)).child(row().w_full().items_center().gap(4.)
            .child(label(d.shader.label.clone(), ty::MEDIUM, t.ink).min_w(0.).grow(1.).truncate())
            .child(crate::widgets::secondary(t, "shader/wgsl", tr!("Edit WGSL")).on_press(show_code)));
    }
    if d.code_open {
        let mut kit = Kit::neutral(t.dark);
        kit.c.layer_01 = t.field;
        let code_h = if split { body_h } else { (body_h * 0.7).max(145.) };
        let code = el().key("shader/code").w_full().h(code_h).fill(t.field).child(
            CodeEditor::new(&d.code).language("wgsl").syntax_theme(svg_syntax(t, &kit).with(Syntax::Comment, t.muted_fg))
                .style(TextStyle { size: 13., ..ty::MONO_SM }).plain().wrap_anywhere(true).tab_width(4).auto_close_pairs(true).height(code_h)
                .on_edit(|s: &mut App| s.editor_edit(|e| Some(&mut e.shader_draft.as_mut()?.code)))
                .on_submit(|s: &mut App, _: &mut Tx| preview(s)).build(&kit));
        if split {
            side = side.child(list.child(parameters(t, ed, d)));
            panel = panel.child(row().w_full().h(body_h)
                .child(el().grow(1.).min_w(0.).border_sides([0.,1.,0.,0.], t.line).child(code)).child(side));
        } else {
            panel = panel.child(side.child(code).child(list.child(parameters(t, ed, d))));
        }
    } else {
        panel = panel.child(side.child(list.child(parameters(t, ed, d))));
    }
    panel = panel.children(error).child(foot);
    if d.code_open {
        crate::widgets::modal(t, "shader/editor", panel, |_: &mut App| {})
    } else {
        solid_sheet(t, panel.key("shader/fill").clip_rounded(14.), 14.).label(tr!("Shader settings"))
            .focus_return("shader/open").anchored_fit("shader/open", Side::Left, Align::Start, 10.).modal(true, cancel)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sheet_css::effects::Kind;

    fn design() -> App {
        let mut app = App::init_at(":memory:".into(), true);
        app.create_named("Liquid metal");
        app.with_editor(|e, db| e.insert_shader(db, "liquid-metal"));
        app
    }

    #[test]
    fn shader_draft_previews_and_applies_once_including_code() {
        let mut app = design();
        app.with_editor(|e, db| {
            let id = e.selected.clone().expect("shader");
            let before = e.doc.clone();
            let rev = e.revision();
            start(e, true);
            update(e, |d| {
                d.change("scale", json!(1.75));
                d.change("image", json!("/api/asset/mark"));
                d.code = TextEdit::new("fn shade() {");
            });
            assert_eq!(e.shader_boxes.1[0].3.number("scale"), 1.75);
            save(e, db);
            assert!(e.shader_draft.as_ref().is_some_and(|d| d.error.is_some()));
            assert_eq!(e.revision(), rev);
            assert_eq!(e.doc, before);
            let source = "// @param name=invert type=bool default=true\nfn shade(uv:vec2f,t:f32,res:vec2f)->vec4f { return select(base,1. - base,u_params[0].x > 0.); }";
            update(e, |d| {
                d.code = TextEdit::new(source);
                assert!(d.compile());
                d.change("custom.invert", json!(false));
            });
            save(e, db);
            assert!(e.shader_draft.is_none(), "{:?}", e.status);
            assert_eq!(e.revision(), rev + 1);
            let (_, params) = sheet_shaders::info(e.doc.nodes.get(&id)).expect("applied");
            assert_eq!(params.number("scale"), 1.75);
            assert_eq!(params.image(), Some("/api/asset/mark"));
            assert_eq!(params.get("custom.invert"), Some(&ParamValue::Toggle(false)));
            assert_eq!(&*params.custom.expect("program").source, source);
            e.undo(db);
            assert_eq!(before.element(&id), e.doc.element(&id));
            e.redo(db);
            assert_eq!(e.doc.element(&id).expect("shader").attributes[custom::ATTRIBUTE], source);
        });
    }

    #[test]
    fn shader_picker_switches_in_place_and_cancel_restores_the_original() {
        let mut rt = rune::Runtime::new(design(), crate::view, (1360., 960.), rune::Env::default());
        rt.frame(0.);
        rt.update(|_, tx| tx.scroll_into_view_in("inspector", "shader/edit"));
        rt.frame(0.25);
        let doc = rt.state.editor().expect("editor").doc.clone();
        rt.click("shader/open");
        rt.frame(0.5);
        assert!(rt.find("shader/image").is_some());
        rt.click("shader/preset/mesh-gradient");
        rt.frame(0.75);
        assert!(rt.find("shader/colour/colors/0").is_some());
        rt.click("shader/wgsl");
        rt.frame(1.);
        assert!(rt.find("shader/code").is_some());
        rt.click("shader/back");
        rt.frame(1.25);
        rt.click("shader/cancel");
        rt.frame(1.5);
        let e = rt.state.editor().expect("editor");
        assert!(e.shader_draft.is_none());
        assert_eq!(doc, e.doc);
        assert_eq!(e.shader_boxes.1[0].2.name, "liquid-metal");
    }

    #[test]
    fn a_shader_fill_preserves_the_box_and_its_prior_paint() {
        let mut app = App::init_at(":memory:".into(), true);
        app.create();
        app.with_editor(|e, db| {
            assert!(e.paste_html(db, "<div style='background:#125687;width:180px;height:120px'><b>Label</b></div>"));
            let id = e.doc.roots[0].clone();
            e.select(Some(id.clone()));
            let original = e.doc.clone();
            start(e, false);
            let metal = sheet_shaders::get("liquid-metal").expect("metal");
            update(e, |d| d.choose(metal));
            assert_eq!(e.shader_boxes.1[0].2.name, metal.name);
            save(e, db);
            let node = e.doc.element(&id).expect("same box");
            assert_eq!(node.styles, original.element(&id).expect("original").styles);
            assert!(!node.attributes.contains_key(custom::ATTRIBUTE));
            assert_eq!(e.doc.nodes.len(), original.nodes.len());
            e.scrub_shader_opacity(-10.);
            e.scrub_shader_opacity(-35.);
            e.end_style_preview(db, false, "Shader opacity");
            assert_eq!(sheet_shaders::opacity(&e.doc.element(&id).expect("box").attributes), 0.65);
            e.undo(db);
            assert_eq!(sheet_shaders::opacity(&e.doc.element(&id).expect("box").attributes), 1.);
            e.undo(db);
            assert_eq!(e.doc.element(&id), original.element(&id));
        });
    }

    #[test]
    fn effects_menu_adds_hides_and_removes_a_single_effect() {
        let mut rt = rune::Runtime::new(design(), crate::view, (1360., 960.), rune::Env::default());
        let reveal = |rt: &mut rune::Runtime<App>, key: &str| {
            rt.update(|_, tx| tx.scroll_into_view_in("inspector", key));
            rt.frame(0.3);
        };
        rt.frame(0.);
        reveal(&mut rt, "effects/add");
        rt.click("effects/add");
        rt.frame(0.3);
        assert_eq!(rt.state.menu.as_ref().expect("menu").ids().collect::<Vec<_>>(), Kind::ALL.map(Kind::name));
        rt.click("menu/item/0/drop-shadow");
        rt.frame(0.3);
        assert!(rt.find("effect/0/blur").is_some());
        reveal(&mut rt, "effect/0/visible");
        rt.click("effect/0/visible");
        rt.frame(0.3);
        assert!(effects::layers(rt.state.editor().expect("editor"))[0].hidden);
        rt.click("effect/0/remove");
        rt.frame(0.3);
        assert!(effects::layers(rt.state.editor().expect("editor")).is_empty());
        rt.state.with_editor(|e, db| e.undo(db));
        assert!(effects::layers(rt.state.editor().expect("editor"))[0].hidden);
    }

    #[test]
    fn layer_effect_controls_preview_cancel_and_undo() {
        let mut app = design();
        app.with_editor(|e, db| {
            e.set_style(db, "filter", Some("brightness(.8)".into()));
            for kind in Kind::ALL { effects::add(e, db, kind); }
            assert_eq!(effects::layers(e).len(), 9);
            let revision = e.revision();
            for x in [7., 8., 9.] { effects::preview(e, 0, |l| l.x = x); }
            assert_eq!(effects::layers(e)[0].x, 9.);
            e.end_style_preview(db, true, "Edit effect");
            assert_eq!(effects::layers(e)[0].x, 0.);
            assert_eq!(e.revision(), revision);
            effects::preview(e, 0, |l| l.x = -20.);
            e.end_style_preview(db, false, "Edit effect");
            assert_eq!(effects::layers(e)[0].x, -20.);
            e.undo(db);
            assert_eq!(effects::layers(e)[0].x, 0.);
            assert_eq!(e.style("filter"), Some("brightness(.8)"));
        });
    }

    #[test]
    fn applying_unchanged_hidden_shader_keeps_it_hidden() {
        let mut app = design();
        app.with_editor(|e, db| {
            let id = e.selected.clone().expect("selected");
            let ops = e.attribute_operations(id.clone(), BTreeMap::from([(HIDDEN_ATTRIBUTE.into(), Some("true".into()))]));
            e.transact(db, Transaction::new("Hide shader", ops));
            assert!(e.doc.element(&id).expect("el").attributes.contains_key(HIDDEN_ATTRIBUTE));
            start(e, false);
            save(e, db);
            assert!(e.doc.element(&id).expect("el").attributes.contains_key(HIDDEN_ATTRIBUTE));
        });
    }

    #[test]
    fn removing_final_stylesheet_effect_writes_none() {
        let mut app = App::init_at(":memory:".into(), true);
        app.create();
        app.with_editor(|e, db| {
            assert!(e.paste_html(db, "<style>.fx { -sheet-effects: blur(8px); }</style><div class='fx' style='width:80px;height:80px'></div>"));
            let id = e.doc.roots.iter().find(|r| e.doc.element(r).is_some_and(|el| el.tag == "div")).expect("div").clone();
            e.select(Some(id));
            assert_eq!(effects::layers(e).len(), 1);
            effects::edit(e, db, 0, true);
            assert_eq!(e.style(sheet_css::effects::PROPERTY), Some("none"));
            assert!(effects::layers(e).is_empty());
        });
    }
}
