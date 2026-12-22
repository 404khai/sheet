//! The picker is local once a page arrives. Index names once, filter only on
//! input, and let Rune build just the rows inside the dropdown.
use super::{App, Done, Target, connect_folder, run, status};
use crate::{
    icons::icon,
    theme::{Theme, ty},
    widgets::{Felt, Seg, field_input, icon_button, label, modal, primary, segmented_commit},
};
use rune::{El, Key, KeyEvent, ScrollSpec, TextEdit, Tx, col, el, row, text_input};
use sheet_db::repository::connect::{Page, Remote, Repository, github_page};
use std::{
    borrow::Cow,
    collections::HashSet,
    sync::mpsc,
    time::{Duration, Instant},
};

#[cfg(test)]
mod tests;

const SEARCH: &str = "git/search";
const URL: &str = "git/url";
const LIST: &str = "git/repos";
const ROW: f32 = 34.;
const HEIGHT: f32 = ROW * 5.;

#[derive(Default)]
pub struct Picker {
    dialog: Option<Dialog>,
    catalog: Catalog,
    pending: Option<mpsc::Receiver<Result<Page, String>>>,
    error: Option<String>,
}

#[derive(Default)]
struct Catalog {
    login: String,
    rows: Vec<(String, Repository)>,
    seen: HashSet<String>,
    loaded: Option<Instant>,
}

#[derive(PartialEq)]
enum Source {
    GitHub,
    Url,
}

struct Dialog {
    target: Target,
    source: Source,
    query: TextEdit,
    url: TextEdit,
    invalid: Option<String>,
    expanded: bool,
    matches: Vec<usize>,
    at: usize,
}

impl Dialog {
    fn new(target: Target, catalog: &Catalog) -> Self {
        Self {
            target,
            source: Source::GitHub,
            query: TextEdit::new(""),
            url: TextEdit::new(""),
            invalid: None,
            expanded: true,
            matches: (0..catalog.rows.len()).collect(),
            at: 0,
        }
    }

    fn filter_from(&mut self, catalog: &Catalog, start: usize) {
        let query = self.query.text.to_ascii_lowercase();
        let words: Vec<_> = query.split_whitespace().collect();
        self.matches
            .extend(catalog.rows[start..].iter().enumerate().filter(|(_, (key, _))| words.iter().all(|word| key.contains(word))).map(|(i, _)| i + start));
    }

    fn move_selection(&mut self, catalog: &Catalog, down: bool) {
        let n = self.matches.len();
        for _ in 0..n {
            self.at = if down { (self.at + 1) % n } else { (self.at + n - 1) % n };
            if catalog.rows[self.matches[self.at]].1.restriction().is_none() {
                return;
            }
        }
    }

    fn highlight_writable(&mut self, catalog: &Catalog, tx: &mut Tx) {
        if let Some(i) = self.matches.get(self.at)
            && catalog.rows[*i].1.restriction().is_some()
        {
            self.move_selection(catalog, true);
            tx.scroll_to_instant(LIST, 0., self.at.saturating_sub(2) as f32 * ROW);
        }
    }
}

pub fn open(app: &mut App, tx: &mut Tx) {
    if app.git_job.is_some() {
        status(app, "Wait for the current History action to finish.".into());
        return;
    }
    let Some(target) = app.editor().map(Target::of) else { return };
    let picker = &mut app.git_picker;
    picker.dialog = Some(Dialog::new(target, &picker.catalog));
    if let Some(d) = &mut picker.dialog {
        d.highlight_writable(&picker.catalog, tx);
    }
    if picker.catalog.loaded.is_none_or(|at| at.elapsed() >= Duration::from_secs(60)) {
        refresh(app, tx);
    }
    tx.focus(SEARCH, false);
}

pub fn dismiss(app: &mut App) {
    app.git_picker.dialog = None;
    app.git_picker.pending = None;
}

fn refresh(app: &mut App, tx: &mut Tx) {
    let picker = &mut app.git_picker;
    if picker.pending.is_some() {
        return;
    }
    picker.catalog = Catalog::default();
    picker.error = None;
    if let Some(d) = picker.dialog.as_mut() {
        d.matches.clear();
        d.at = 0;
        d.expanded = true;
    }
    tx.scroll_to_instant(LIST, 0., 0.);
    fetch(app, None);
}

fn fetch(app: &mut App, cursor: Option<String>) {
    let wake = app.save_wake.clone();
    let (send, receive) = mpsc::channel();
    let result = std::thread::Builder::new().name("sheet-github".into()).spawn(move || {
        sheet_render::workers::background_thread();
        let _ = send.send(github_page(cursor.as_deref()).map_err(|e| e.to_string()));
        if let Some(wake) = wake {
            wake();
        }
    });
    match result {
        Ok(_) => app.git_picker.pending = Some(receive),
        Err(_) => app.git_picker.error = Some("Could not start GitHub discovery. Try refreshing.".into()),
    }
}

pub fn poll(app: &mut App, tx: &mut Tx) -> bool {
    let Some(dialog) = &app.git_picker.dialog else { return false };
    if app.editor().is_none_or(|ed| ed.design.id != dialog.target.design || ed.branch.as_ref().map(|b| &b.id) != dialog.target.draft.as_ref()) {
        dismiss(app);
        return true;
    }
    let picker = &mut app.git_picker;
    let Some(pending) = &picker.pending else { return false };
    let result = match pending.try_recv() {
        Ok(result) => result,
        Err(mpsc::TryRecvError::Empty) => {
            if app.save_wake.is_none() {
                tx.wake_after(Duration::from_millis(100));
            }
            return false;
        }
        Err(_) => Err("Could not finish loading repositories. Try refreshing.".into()),
    };
    picker.pending = None;
    match result {
        Err(error) => picker.error = Some(error),
        Ok(page) => {
            if !picker.catalog.login.is_empty() && picker.catalog.login != page.login {
                picker.catalog = Catalog::default();
                if let Some(d) = &mut picker.dialog {
                    d.matches.clear();
                }
                picker.error = Some("GitHub account changed. Refresh to switch accounts.".into());
                return true;
            }
            picker.catalog.login = page.login;
            let start = picker.catalog.rows.len();
            for repo in page.repositories {
                let key = repo.name_with_owner.to_ascii_lowercase();
                if picker.catalog.seen.insert(key.clone()) {
                    picker.catalog.rows.push((key, repo));
                }
            }
            if let Some(d) = &mut picker.dialog {
                d.filter_from(&picker.catalog, start);
                d.highlight_writable(&picker.catalog, tx);
            }
            if page.next.is_some() {
                fetch(app, page.next);
            } else {
                picker.catalog.loaded = Some(Instant::now());
            }
        }
    }
    true
}

fn choose(app: &mut App, index: usize) {
    let picker = &app.git_picker;
    let Some((_, repo)) = picker.catalog.rows.get(index) else { return };
    if repo.restriction().is_some() {
        return;
    }
    match Remote::github(&picker.catalog.login, repo) {
        Ok(remote) => connect(app, remote),
        Err(e) => app.git_picker.error = Some(e.to_string()),
    }
}

fn submit(app: &mut App, tx: &mut Tx) {
    let Some(dialog) = app.git_picker.dialog.as_mut() else { return };
    match Remote::parse(&dialog.url.text) {
        Ok(remote) => connect(app, remote),
        Err(e) => {
            dialog.invalid = Some(e.to_string());
            tx.focus(URL, true);
        }
    }
}

fn connect(app: &mut App, remote: Remote) {
    let Some(dialog) = app.git_picker.dialog.take() else { return };
    app.git_picker.pending = None;
    let target = dialog.target;
    if app.editor().map(Target::of).as_ref() != Some(&target) {
        return;
    }
    run(app, "Connecting repository…", move |db| {
        let link = db.connect_remote(&target.design, target.draft.as_deref(), &remote).map_err(|e| e.to_string())?;
        Ok(Done::Linked(format!("Connected to {}. Saved versions stay local until you write them.", link.tree.branch)))
    });
}

fn search_key(app: &mut App, event: &KeyEvent, tx: &mut Tx) -> bool {
    let Some(d) = &mut app.git_picker.dialog else { return false };
    let count = d.matches.len();
    match event.key {
        Key::Up | Key::Down => {
            if d.expanded && count > 0 {
                d.move_selection(&app.git_picker.catalog, event.key == Key::Down);
                tx.scroll_to_instant(LIST, 0., d.at.saturating_sub(2) as f32 * ROW);
            }
            d.expanded = true;
        }
        Key::Enter => {
            if !d.expanded {
                d.expanded = true;
            } else if let Some(&index) = d.matches.get(d.at) {
                choose(app, index);
            }
        }
        _ => return false,
    }
    true
}

impl Picker {
    pub fn visible(&self) -> bool {
        self.dialog.is_some()
    }

    pub fn view(&self, t: &Theme) -> Option<El> {
        let d = self.dialog.as_ref()?;
        let github = d.source == Source::GitHub;
        let choices = [("github", "GitHub"), ("url", "Repository URL")]
            .into_iter()
            .map(|(id, name)| Seg { id: id.into(), label: name.into(), icon: None, help: None })
            .collect();
        let tabs = segmented_commit(t, "git/source", choices, if github { "github" } else { "url" }, |app, id, tx| {
            if let Some(d) = &mut app.git_picker.dialog {
                d.source = if id == "github" { Source::GitHub } else { Source::Url };
                tx.focus(if id == "github" { SEARCH } else { URL }, false);
            }
        });
        let heading = row()
            .w_full()
            .items_center()
            .child(label("Connect repository", ty::TITLE, t.ink).grow(1.))
            .child(icon_button(t, "git/close", "close", "Close").label("Close").on_press(dismiss));
        let content = if github { self.search(t, d) } else { url_field(t, d) };
        let folder = row()
            .key("git/local")
            .items_center()
            .h(28.)
            .gap(6.)
            .radius(7.)
            .px(6.)
            .focusable(true)
            .felt()
            .hover(t.hover)
            .label("Choose local folder")
            .child(icon("folder-open", 15., t.muted_fg))
            .child(label("Choose local folder…", ty::SM, t.ink))
            .on_press(|app: &mut App, tx: &mut Tx| {
                dismiss(app);
                connect_folder(app, tx);
            });
        let mut footer = row().w_full().items_center().gap(6.).child(folder).child(el().grow(1.));
        if github {
            if !self.catalog.login.is_empty() {
                footer = footer.child(label(format!("@{}", self.catalog.login), ty::SM, t.muted_fg).truncate().min_w(0.).shrink());
            }
            footer = footer.child(
                icon_button(t, "git/refresh", "rotate", "Refresh repositories")
                    .label("Refresh repositories")
                    .disabled(self.pending.is_some())
                    .opacity(if self.pending.is_some() { 0.4 } else { 1. })
                    .on_press(refresh),
            );
        } else {
            let empty = d.url.text.trim().is_empty();
            footer = footer.child(primary(t, "git/submit", "Connect").disabled(empty).opacity(if empty { 0.45 } else { 1. }).on_press(submit));
        }
        let panel = col()
            .key("git/picker/content")
            .role("dialog")
            .label("Connect repository")
            .modal(true, dismiss)
            .w(432.)
            .padding(18.)
            .gap(14.)
            .child(heading)
            .child(tabs)
            .child(content)
            .child(footer);
        Some(modal(t, "git/picker", panel, dismiss))
    }

    fn search(&self, t: &Theme, d: &Dialog) -> El {
        let input = text_input(&d.query, ty::SM)
            .key(SEARCH)
            .label("Search repositories")
            .color(t.ink)
            .w_full()
            .placeholder("Search repositories", t.muted_fg)
            .on_edit(|app: &mut App| match app.git_picker.dialog.as_mut() {
                Some(d) => &mut d.query,
                None => &mut app.scratch,
            })
            .on_input_change(|app: &mut App, tx: &mut Tx| {
                let picker = &mut app.git_picker;
                if let Some(d) = picker.dialog.as_mut() {
                    d.expanded = true;
                    d.at = 0;
                    d.matches.clear();
                    d.filter_from(&picker.catalog, 0);
                    tx.scroll_to_instant(LIST, 0., 0.);
                    d.highlight_writable(&picker.catalog, tx);
                }
            })
            .on_input_key(search_key);
        let toggle = icon_button(t, "git/toggle", "chevron-down", "Toggle repositories")
            .label("Toggle repositories")
            .rotate(if d.expanded { std::f32::consts::PI } else { 0. })
            .on_press(|app: &mut App, tx: &mut Tx| {
                if let Some(d) = &mut app.git_picker.dialog {
                    d.expanded = !d.expanded;
                }
                tx.focus(SEARCH, false);
            });
        let mut block = col().w_full().radius(10.).continuous_corners().fill(t.field).border(1., t.field_edge).child(
            row()
                .w_full()
                .h(38.)
                .pl(11.)
                .pr(5.)
                .items_center()
                .gap(8.)
                .child(icon("search", 15., t.muted_fg))
                .child(el().min_w(0.).grow(1.).child(input))
                .child(toggle),
        );
        if !d.expanded {
            return block;
        }
        block = block.child(el().w_full().h(1.).fill(t.line.alpha(0.65)));
        if d.matches.is_empty() {
            let message = if let Some(error) = &self.error {
                error.as_str()
            } else if self.pending.is_some() {
                "Loading repositories…"
            } else if self.catalog.rows.is_empty() {
                "No repositories on this account."
            } else {
                "No matching repositories."
            };
            return block.child(el().w_full().h(HEIGHT + 10.).px(24.).center().child(label(message.to_owned(), ty::SM, t.muted_fg).wrap().max_w(330.)));
        }
        let list = col()
            .w_full()
            .growth(rune::GrowthSpec::default())
            .virtual_rows(
                d.matches.len(),
                ROW,
                |_: &App, i| Cow::Owned(format!("git/row/{i}")),
                |app: &App, i| app.git_picker.repository_row(&app.view_theme.get(), i),
            )
            .virtual_rows_version((&d.query.text, d.at, self.catalog.rows.len(), &self.catalog.login));
        block = block.child(col().w_full().py(5.).child(col().key(LIST).w_full().h(HEIGHT).scroll(ScrollSpec::default()).child(list)));
        if let Some(message) = &self.error {
            block = block.child(label(message.clone(), ty::XS, t.destructive).w_full().wrap().px(10.).py(6.));
        }
        block
    }

    fn repository_row(&self, t: &Theme, n: usize) -> El {
        let Some(d) = &self.dialog else { return el() };
        let Some(&index) = d.matches.get(n) else { return el() };
        let Some((_, repo)) = self.catalog.rows.get(index) else { return el() };
        let disabled = repo.restriction().is_some();
        let detail = repo.restriction().or(repo.is_private.then_some("Private"));
        let key = format!("git/row/{n}");
        let name = &repo.name_with_owner;
        let mut hit = row()
            .h(ROW)
            .w_full()
            .px(9.)
            .items_center()
            .gap(8.)
            .radius(7.)
            .focusable(true)
            .felt()
            .label(name.clone())
            .a11y_selected(n == d.at)
            .hover(t.hover)
            .disabled(disabled)
            .opacity(if disabled { 0.55 } else { 1. })
            .on_pointer_move(move |app: &mut App, _: rune::PointerPress| {
                if let Some(d) = &mut app.git_picker.dialog {
                    d.at = n;
                }
            })
            .on_press(move |app: &mut App| choose(app, index))
            .child(icon("folder-branch", 15., t.muted_fg))
            .child(label(name.clone(), ty::SM, t.ink).truncate().min_w(0.).grow(1.).help_when_truncated(name));
        if n == d.at && !disabled {
            hit = hit.fill(t.hover);
        }
        if let Some(detail) = detail {
            hit = hit.child(label(detail, ty::XS, t.muted_fg));
        }
        el().key(key).w_full().h(ROW).px(5.).child(hit)
    }
}

fn url_field(t: &Theme, d: &Dialog) -> El {
    let input = text_input(&d.url, ty::SM)
        .key(URL)
        .label("Repository URL")
        .w_full()
        .color(t.ink)
        .placeholder("https://github.com/owner/repository", t.muted_fg)
        .on_edit(|app: &mut App| match app.git_picker.dialog.as_mut() {
            Some(d) => &mut d.url,
            None => &mut app.scratch,
        })
        .on_input_change(|app: &mut App, _: &mut Tx| {
            if let Some(d) = &mut app.git_picker.dialog {
                d.invalid = None;
            }
        })
        .on_submit(submit);
    let mut group = col().w_full().gap(7.).child(field_input(t, input, URL).h(36.));
    group = group.child(if let Some(error) = &d.invalid {
        label(error.clone(), ty::SM, t.destructive).wrap().w_full()
    } else {
        label("Paste an HTTPS or SSH clone URL.", ty::SM, t.muted_fg)
    });
    group
}
