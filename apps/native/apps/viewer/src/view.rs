//! The viewer's interface.
use rune::{Cursor, Cx, Drag, El, Key, KeyEvent, LoopSpec, MagnifyEvent, Phase as Press, ScrollSpec, TextStyle, Tx, WheelEvent, col, el, row, text};
use sheet_model::guest::{Git, Guest};

use crate::camera::Camera;
use crate::icons::icon;
use crate::state::{Phase, Tab, Viewer};
use crate::theme::{LABEL, MEDIUM, SM, TITLE, Theme, control, gloss};

const NARROW: f32 = 720.0;
const AVATARS: [&str; 8] = ["#2563bf", "#9a417c", "#117561", "#af511e", "#734cc2", "#a03c49", "#367277", "#69652e"];

fn label(s: impl Into<String>, style: TextStyle, ink: rune::Color) -> El {
    text(s.into()).font(style).color(ink).nowrap()
}

fn button(t: &Theme, key: impl Into<String>, name: impl Into<String>, e: El) -> El {
    let name = name.into();
    e.key(key.into()).role("button").label(name.clone()).help(name).focusable(true).cursor(Cursor::Pointer).hover(t.hover).press_scale(0.97)
}

pub fn poll(s: &mut Viewer, _: f64, _: &mut Tx) -> bool {
    s.settle()
}

pub fn on_key(s: &mut Viewer, e: &KeyEvent, _: &mut Tx) -> bool {
    if e.mods.cmd || e.mods.ctrl || e.mods.alt || s.phase != Phase::Ready { return false; }
    match &e.key {
        Key::Escape => s.focus(None),
        Key::Text(k) => match k.as_str() {
            "0" | "!" => s.focus(None),
            "+" | "=" => { s.zoom(1.25, None); }
            "-" => { s.zoom(0.8, None); }
            _ => return false,
        },
        _ => return false,
    }
    true
}

pub fn view(s: &Viewer, cx: &mut Cx<Viewer>) -> El {
    let t = Theme::new(s.dark.unwrap_or_else(|| cx.system_dark()), &s.accent);
    let root = row().w_full().h_full().fill(t.window).instant_changes();
    let Some(page) = s.page.as_ref().filter(|_| s.phase == Phase::Ready) else { return root.child(status(&t, &s.phase)) };
    let (width, _) = cx.window_size();
    let narrow = width <= NARROW;
    s.narrow.set(narrow);
    let sidebar = s.sidebar.unwrap_or(!narrow);
    let scale = cx.env().scale;
    let pad = if narrow { 4.0 } else { 8.0 };
    let mut stage = el().grow(1.0).h_full().min_w(0.0).radius(if narrow { 12.0 } else { 14.0 }).clip_rounded(if narrow { 12.0 } else { 14.0 })
        .child(canvas(&t, s, page, scale));
    if !sidebar { stage = stage.child(corner(&t, s, narrow, width)); }
    stage = stage.child(controls(&t, s, narrow, sidebar)).child(toolbar(&t));
    if s.reconnecting { stage = stage.child(connection(&t)); }
    let root = root.padding(pad).gap(8.0);
    if !sidebar { return root.child(stage); }
    if !narrow { return root.child(panel(&t, s, narrow).w(240.0).h_full()).child(stage); }
    root.child(stage)
        .child(el().key("scrim").absolute(0.0, 0.0).w_full().h_full().fill(rune::Color::BLACK.alpha(0.2)).label("Close sidebar").on_press(|s: &mut Viewer| s.sidebar = Some(false)))
        .child(col().absolute(0.0, 0.0).h_full().padding(8.0).child(control(&t, panel(&t, s, narrow), 17.0).w((width - 48.0).min(280.0)).grow(1.0).min_h(0.0)))
}

pub(crate) fn magnification(e: MagnifyEvent) -> f32 {
    let factor = match (e.wheel, e.ticks) {
        (true, Some(ticks)) => 1.2_f32.powf(2.0 * ticks),
        (true, None) => (2.0 * e.delta).exp(),
        (false, _) => 1.0 + e.delta,
    };
    factor.clamp(0.2, 5.0)
}

fn canvas(t: &Theme, s: &Viewer, page: &crate::page::PageView, scale: f32) -> El {
    let stage = s.doc.stage_color(&page.id).and_then(sheet_css::color::parse_color)
        .map_or(t.canvas, |c| sheet_render::color(c.resolve(sheet_css::Rgba::BLACK)));
    let (world, waits, painted) = page.paint(&s.doc, &s.images, &s.shaders, &s.held.layers, &s.held_by, s.camera.z, scale, s.bounds());
    s.painted.set(painted);
    if waits { s.paint_waits.set(true); }
    let world = el().key("camera").absolute(0.0, 0.0).size(page.layout.size.0, page.layout.size.1)
        .live_offset(&s.live_pan).live_scale(&s.live_zoom).origin(0.0, 0.0).child(world);
    el().key("canvas").absolute(0.0, 0.0).w_full().h_full().fill(stage).clip_soft(0.0).label("Design canvas")
        .cursor(if s.press.is_some() { Cursor::Grabbing } else { Cursor::Grab })
        .on_layout(|s: &mut Viewer, r| {
            if s.viewport != r {
                s.viewport = r;
                s.refit();
            }
        })
        .on_wheel(|s: &mut Viewer, e: WheelEvent, tx: &mut Tx| {
            let (dx, dy) = if e.mods.shift && e.dx == 0.0 { (e.dy, 0.0) } else { (e.dx, e.dy) };
            if s.steer(s.camera.pan(dx, dy)) { tx.live_only(); }
            true
        })
        .on_magnify(|s: &mut Viewer, e: MagnifyEvent, tx: &mut Tx| {
            if s.zoom(magnification(e), Some([e.x, e.y])) { tx.live_only(); }
            true
        })
        .on_drag(|s: &mut Viewer, d: &mut Drag, tx: &mut Tx| match d.phase {
            Press::Down if d.clicks == 2 => s.focus(None),
            Press::Down => s.press = Some(s.camera),
            Press::Move => {
                let Some(Camera { x, y, .. }) = s.press else { return };
                if s.steer(Camera { x: x + d.dx, y: y + d.dy, ..s.camera }) { tx.live_only(); }
            }
            Press::Up => s.press = None,
        })
        .child(world.inert())
}

fn avatar(g: &Guest, size: f32) -> El {
    let fill = rune::color::hex(AVATARS[g.color % AVATARS.len()]).unwrap_or(rune::Color::BLACK);
    let initials: String = g.name.split(' ').filter_map(|w| w.chars().next()).collect();
    el().size(size, size).radius(size / 2.0).fill(fill).center().help(g.name.clone())
        .child(label(initials, TextStyle { size: 9.5, weight: 600.0, ..LABEL }, rune::Color::WHITE))
}

fn toggle(t: &Theme, open: bool) -> El {
    let name = if open { "Hide layers" } else { "Show layers" };
    button(t, "sidebar", name, control(t, el().size(30.0, 30.0).center(), 15.0))
        .child(icon("sidebar", 18.0, if open { t.selection } else { t.ink.alpha(0.84) }))
        .on_press(move |s: &mut Viewer| s.sidebar = Some(!open))
}

fn page_name(s: &Viewer) -> String {
    let id = s.page.as_ref().map(|p| &p.id);
    s.doc.pages().into_iter().find(|p| Some(&p.id) == id).map_or_else(|| "Page".into(), |p| p.name)
}

fn corner(t: &Theme, s: &Viewer, narrow: bool, width: f32) -> El {
    let mut out = row().absolute(8.0, 6.0).gap(8.0).items_center().child(toggle(t, false));
    if width > 420.0 {
        let mut name = control(t, row().h(30.0).px(12.0).gap(8.0).items_center().max_w((width - if narrow { 250.0 } else { 300.0 }).max(60.0)), 15.0)
            .child(label(s.doc.name.clone(), MEDIUM, t.ink).truncate().min_w(0.0));
        if !narrow { name = name.child(label(page_name(s), SM, t.muted)); }
        out = out.child(name);
    }
    out
}

fn controls(t: &Theme, s: &Viewer, narrow: bool, sidebar: bool) -> El {
    let people = sidebar && s.tab == Tab::Guests;
    let mut guests = button(t, "guests", format!("Show {} guests", s.guests.len()), control(t, row().h(34.0).px(10.0).gap(3.0).items_center(), 10.0))
        .on_press(move |s: &mut Viewer| {
            s.sidebar = Some(!people);
            s.tab = Tab::Guests;
        });
    if s.guests.is_empty() { guests = guests.child(icon("users", 15.0, t.ink)); }
    let most = if narrow { 1 } else { 3 };
    guests = guests.children(s.guests.iter().take(most).map(|g| avatar(g, 22.0)));
    if s.guests.len() > most { guests = guests.child(label(format!("+{}", s.guests.len() - most), LABEL, t.muted)); }
    let z = s.camera.z * 100.0;
    let percent = if z < 1.0 { format!("{z:.1}%") } else { format!("{z:.0}%") };
    let step = |key: &str, name: &str, glyph: &str, factor: f32| {
        button(t, key, name, el().size(28.0, 28.0).radius(7.0).center()).child(icon(glyph, 14.0, t.muted)).on_press(move |s: &mut Viewer| { s.zoom(factor, None); })
    };
    let zoom = control(t, row().h(34.0).px(4.0).items_center(), 10.0)
        .child(step("zoom-out", "Zoom out (−)", "minus", 0.8))
        .child(button(t, "zoom-reset", "Actual size", el().size(if narrow { 44.0 } else { 52.0 }, 28.0).radius(6.0).center())
            .child(label(percent, MEDIUM, t.ink))
            .on_press(|s: &mut Viewer| { let z = s.camera.z; s.zoom(1.0 / z, None); }))
        .child(step("zoom-in", "Zoom in (+)", "plus", 1.25));
    let dark = t.dark;
    let theme = button(t, "theme", "Switch theme", control(t, el().size(34.0, 34.0).center(), 10.0))
        .child(icon(if dark { "sun" } else { "moon" }, 16.0, t.ink))
        .on_press(move |s: &mut Viewer| s.dark = Some(!dark));
    row().absolute(0.0, 4.0).w_full().px(10.0).justify_end().child(row().gap(8.0).items_center().child(guests).child(zoom).child(theme))
}

fn toolbar(t: &Theme) -> El {
    let hand = gloss(t, el().size(36.0, 36.0).radius(18.0).center()).label("Hand")
        .help("Drag or scroll to pan. Pinch or Ctrl/⌘ + scroll to zoom.").child(icon("hand", 18.0, t.accent_ink));
    let fit = button(t, "fit", "Fit page (0)", el().size(36.0, 36.0).radius(18.0).center())
        .child(icon("viewfinder", 18.0, t.ink)).on_press(|s: &mut Viewer| s.focus(None));
    let bar = control(t, row().h(48.0).px(6.0).gap(6.0).items_center(), 24.0).child(hand).child(el().size(1.0, 20.0).fill(t.edge)).child(fit);
    col().absolute(0.0, 0.0).w_full().h_full().pb(12.0).justify_end().items_center().child(bar)
}

fn spinner(t: &Theme, size: f32) -> El {
    icon("loader-ring", size, t.muted).looping(LoopSpec::rotation(0.85).essential(true))
}

fn connection(t: &Theme) -> El {
    let note = control(t, row().h(30.0).px(12.0).gap(7.0).items_center(), 15.0).role("status").child(spinner(t, 13.0)).child(label("Reconnecting…", SM, t.ink));
    row().absolute(0.0, 52.0).w_full().justify_center().child(note)
}

fn tab(t: &Theme, key: &str, name: String, glyph: &str, on: Tab, open: Tab) -> El {
    let on = on == open;
    let shell = row().h(30.0).gap(6.0).items_center().justify_center();
    let e = if on { control(t, shell.px(12.0), 15.0) } else { shell.grow(1.0).min_w(30.0).radius(15.0) };
    let ink = if on { t.ink } else { t.muted };
    let e = button(t, key, name.clone(), e).role("tab").a11y_selected(on).child(icon(glyph, 16.0, ink));
    let e = if on { e.child(label(name, TextStyle { weight: 530.0, ..SM }, t.ink)) } else { e };
    e.on_press(move |s: &mut Viewer| s.tab = open)
}

fn line(t: &Theme, key: String, name: &str, on: bool, narrow: bool) -> El {
    button(t, key, name, row().w_full().h(if narrow { 36.0 } else { 28.0 }).px(8.0).gap(8.0).radius(8.0).items_center()).a11y_selected(on)
}

fn panel(t: &Theme, s: &Viewer, narrow: bool) -> El {
    let head = row().h(42.0).pl(4.0).pr(8.0).gap(8.0).items_center().child(toggle(t, true))
        .child(label(s.doc.name.clone(), MEDIUM, t.ink).truncate().grow(1.0).min_w(0.0));
    let tabs = row().h(48.0).px(10.0).gap(4.0).items_center().role("tablist")
        .child(tab(t, "tab/layers", "Layers".into(), "layers", s.tab, Tab::Layers))
        .child(tab(t, "tab/guests", format!("Guests · {}", s.guests.len()), "users", s.tab, Tab::Guests));
    let tabs = if s.git == Git::default() { tabs } else { tabs.child(tab(t, "tab/history", "History".into(), "history", s.tab, Tab::History)) };
    let mut foot = row().h(46.0).px(6.0).gap(6.0).items_center()
        .child(control(t, row().h(30.0).px(10.0).gap(6.0).items_center(), 10.0).help("Anyone with the link can view")
            .child(icon("eye", 13.0, t.ink)).child(label("View only", TextStyle { weight: 500.0, ..SM }, t.ink)));
    if let Some(branch) = &s.git.branch {
        let note = if s.git.uncommitted { format!("On {branch}, with uncommitted changes") } else { format!("On {branch}") };
        let mut chip = button(t, "branch", note, row().h(30.0).min_w(0.0).px(8.0).gap(5.0).radius(10.0).items_center())
            .child(icon("git-branch", 13.0, t.muted)).child(label(branch.clone(), SM, t.muted).truncate().min_w(0.0));
        if s.git.uncommitted { chip = chip.child(dot(t)); }
        foot = foot.child(chip.on_press(|s: &mut Viewer| s.tab = Tab::History));
    }
    let list = |key: &str| col().key(key.to_owned()).w_full().px(8.0).gap(1.0).scroll(ScrollSpec::default());
    let body = if s.tab == Tab::History {
        history(t, s, list)
    } else if s.tab == Tab::Guests {
        col().grow(1.0).min_h(0.0).w_full()
            .child(el().px(16.0).pt(4.0).pb(6.0).child(label("Viewing now", LABEL, t.muted)))
            .child(list("guest-list").grow(1.0).min_h(0.0).children(s.guests.iter().map(|g| {
                let r = row().key(format!("guest/{}", g.name)).w_full().h(28.0).px(8.0).gap(8.0).items_center()
                    .child(avatar(g, 20.0)).child(label(g.name.clone(), SM, t.ink).truncate().grow(1.0).min_w(0.0));
                if g.name == s.you { r.child(label("You", LABEL, t.muted)) } else { r }
            })))
    } else {
        layers(t, s, narrow, list)
    };
    col().min_h(0.0).child(head).child(tabs).child(body).child(foot)
}

fn dot(t: &Theme) -> El {
    el().size(6.0, 6.0).radius(3.0).fill(t.selection)
}

fn now_ms() -> i64 {
    #[cfg(target_arch = "wasm32")]
    return js_sys::Date::now() as i64;
    #[cfg(not(target_arch = "wasm32"))]
    std::time::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_millis() as i64)
}

fn ago(ms: i64) -> String {
    match (now_ms() - ms) / 1000 {
        ..60 => "just now".into(),
        secs @ 60..3600 => format!("{}m ago", secs / 60),
        secs @ 3600..86_400 => format!("{}h ago", secs / 3600),
        secs => format!("{}d ago", secs / 86_400),
    }
}

/// The design's commits, as the owner's History shows them. Nothing here can be restored.
fn history(t: &Theme, s: &Viewer, list: impl Fn(&str) -> El) -> El {
    let git = &s.git;
    let mut out = col().grow(1.0).min_h(0.0).w_full().child(row().px(16.0).pt(4.0).pb(6.0).gap(5.0).items_center()
        .child(icon("git-branch", 12.0, t.muted))
        .child(label(git.branch.clone().unwrap_or_else(|| "No branch checked out".into()), LABEL, t.muted).truncate().min_w(0.0)));
    if git.uncommitted {
        out = out.child(row().key("uncommitted").h(28.0).px(16.0).gap(8.0).items_center().child(dot(t)).child(label("Uncommitted changes", SM, t.ink)));
    }
    let mut rows = list("commit-list").grow(1.0).min_h(0.0).pb(8.0).children(git.commits.iter().map(|c| {
        col().key(format!("commit/{}", c.id)).w_full().px(8.0).py(5.0).gap(2.0).help(c.subject.clone())
            .child(label(c.subject.clone(), SM, t.ink).truncate().w_full())
            .child(row().w_full().gap(6.0)
                .child(label(c.author.clone(), LABEL, t.muted).truncate().min_w(0.0))
                .child(label(ago(c.at_ms), LABEL, t.muted)).child(el().grow(1.0)).child(label(c.id.clone(), LABEL, t.muted)))
    }));
    if git.commits.is_empty() {
        rows = rows.child(el().padding(8.0).child(label("No commits have this design yet.", SM, t.muted).wrap()));
    }
    out.child(rows)
}

fn layers(t: &Theme, s: &Viewer, narrow: bool, list: impl Fn(&str) -> El) -> El {
    let pages = s.doc.pages();
    let open = s.pages_open.unwrap_or(pages.len() > 1);
    let current = s.page.as_ref().map(|p| &p.id);
    let heading = if open { "Pages".to_owned() } else { page_name(s) };
    let switch = button(t, "pages", if open { "Hide pages" } else { "Switch page" }, row().h(28.0).px(6.0).gap(5.0).radius(8.0).items_center())
        .child(label(heading, MEDIUM, t.ink)).child(icon(if open { "chevron-down" } else { "chevron-right" }, 10.0, t.muted))
        .on_press(move |s: &mut Viewer| s.pages_open = Some(!open));
    let mut out = col().grow(1.0).min_h(0.0).w_full().child(row().h(36.0).px(8.0).items_center().child(switch));
    if open {
        out = out.child(list("page-list").max_h(116.0).children(pages.into_iter().map(|p| {
            let on = current == Some(&p.id);
            let ink = if on { t.ink } else { t.muted };
            let r = line(t, format!("page/{}", p.id.as_deref().unwrap_or_default()), &p.name, on, narrow)
                .child(icon("file", 13.0, ink)).child(label(p.name.clone(), SM, ink).truncate().grow(1.0).min_w(0.0));
            let r = if on { r.fill(t.hover).child(icon("check", 13.0, t.muted)) } else { r };
            r.on_press(move |s: &mut Viewer| {
                s.open_page(p.id.clone());
                fold(s);
            })
        })));
    }
    out = out.child(el().h(1.0).w_full().px(12.0).py(5.0).h(11.0).child(el().w_full().h(1.0).fill(t.edge)));
    let rows = s.page.iter().flat_map(|p| &p.outline.layers).map(|l| {
        let on = s.selected.as_ref() == Some(&l.id);
        let (mark, ink) = match (on, l.glyph == "hash") {
            (true, _) => (t.selection, t.ink),
            (_, true) => (t.muted, t.ink.alpha(0.94)),
            _ => (t.muted.alpha(0.78), t.ink.alpha(0.82)),
        };
        let r = line(t, format!("layer/{}", l.id), &l.name, on, narrow).child(icon(l.glyph, 13.0, mark))
            .child(label(l.name.clone(), if on { TextStyle { weight: 540.0, ..SM } } else { SM }, ink).truncate().grow(1.0).min_w(0.0));
        let r = if on { r.fill(t.selection.alpha(if t.dark { 0.19 } else { 0.11 })) } else { r };
        let id = l.id.clone();
        r.on_press(move |s: &mut Viewer| {
            s.focus(Some(id.clone()));
            fold(s);
        })
    });
    let mut list = list("layer-list").grow(1.0).min_h(0.0).pb(8.0).children(rows);
    if s.page.as_ref().is_some_and(|p| p.outline.layers.is_empty()) {
        list = list.child(el().padding(8.0).child(label("This page has no visible layers.", SM, t.muted).wrap()));
    }
    out.child(list)
}

/// On a phone the list covers the design, so choosing from it closes it.
fn fold(s: &mut Viewer) {
    if s.narrow.get() { s.sidebar = Some(false); }
}

fn status(t: &Theme, phase: &Phase) -> El {
    let (mark, title, note) = match phase {
        Phase::Failed(message) => (icon("alert-circle", 24.0, t.ink), "Design unavailable", message.as_str()),
        Phase::Opening { slow: true } => (spinner(t, 24.0), "Preparing the first page…", "Large designs can take a few seconds to load from the owner’s computer."),
        _ => (spinner(t, 24.0), "Opening design…", ""),
    };
    let mut out = col().role("status").w_full().h_full().center().gap(6.0).child(mark).child(el().pt(6.0).child(label(title, TITLE, t.ink)));
    if !note.is_empty() { out = out.child(label(note, SM, t.muted).wrap().align(rune::Align::Center).max_w(310.0)); }
    if matches!(phase, Phase::Failed(_)) {
        let again = el().key("retry").role("button").h(30.0).px(14.0).radius(10.0).center().fill(t.ink).focusable(true).press_scale(0.97)
            .cursor(Cursor::Pointer).child(label("Try again", TextStyle { weight: 500.0, ..SM }, t.window));
        #[cfg(target_arch = "wasm32")]
        let again = again.on_press(|_: &mut Viewer| crate::net::reload());
        out = out.child(el().pt(10.0).child(again));
    }
    out
}
