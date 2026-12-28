//! Project / design / branch: where you are, and a picker for each part. Home shows
//! the project and branch.
use std::path::PathBuf;

use rune::{El, row};
use sheet_db::repository::projects::Project;

use crate::{App, Screen};
use crate::editor::Editor;
use crate::icons::{icon, solid};
use crate::menu::{Item, Menu};
use crate::theme::{Theme, mo, ty};
use crate::widgets::{Felt, label};

pub const PROJECT: &str = "titlebar/project";
pub const BRANCH: &str = "titlebar/branch";
#[cfg(target_os = "macos")]
pub const DESIGN: &str = "tabs/picker";
const LIBRARY: &str = "Library";
/// Closed designs listed before the menu points to Home for the rest.
#[cfg(target_os = "macos")]
const RECENT: usize = 10;

fn root(ed: &Editor) -> Option<PathBuf> {
    ed.files.as_ref().map(|f| f.root.clone())
}

fn name(root: Option<&PathBuf>) -> String {
    root.map_or_else(|| crate::i18n::text(LIBRARY).to_owned(), |root| Project { root: root.clone(), current: false }.name())
}

/// One part of the path; pressing it opens its picker.
fn part(t: &Theme, key: &'static str, max_width: f32, content: impl IntoIterator<Item = El>) -> El {
    row().key(key).h(24.).max_w(max_width).min_w(0.).px(8.).gap(5.).radius(12.).continuous_corners().items_center()
        .hover(t.hover).motion(mo::HOVER).hover_group_pointer().focusable(true).felt().press_scale(mo::PRESS)
        .children(content)
        .child(icon("chevron-down", 10., t.muted_fg).group_color(t.ink))
}

/// The project on screen, in the editor or on Home.
fn current(app: &App) -> Option<PathBuf> {
    match &app.screen {
        Screen::Editor(ed) => root(ed),
        Screen::Home(h) => h.projects.iter().find(|p| p.current).map(|p| p.root.clone()),
    }
}

/// The project and branch on screen.
pub fn checkout(app: &App) -> (Option<PathBuf>, Option<String>) {
    let branch = match &app.screen {
        Screen::Editor(ed) => ed.git.branch.clone(),
        Screen::Home(h) => h.branch.clone(),
    };
    (current(app), branch)
}

pub fn project(t: &Theme, root: Option<&PathBuf>, max_width: f32) -> El {
    let title = name(root);
    let help = root.map_or_else(|| tr!("Designs outside a project. Switch project").to_owned(), |r| r.display().to_string());
    part(t, PROJECT, max_width, [label(title.clone(), ty::MEDIUM, t.muted_fg).shrink().min_w(0.).truncate()])
        .label(tr!("Project {{0}}", title)).help(help)
        .on_press(|app: &mut App| pick_project(app, PROJECT))
}

pub fn branch(t: &Theme, name: &str, max_width: f32) -> El {
    let chip = part(t, BRANCH, max_width, [
        icon("branch", 13., t.muted_fg),
        label(name.to_owned(), ty::MEDIUM, t.muted_fg).shrink().min_w(0.).truncate(),
    ])
        .label(tr!("Branch {{0}}", name));
    if crate::LINKED { return chip.help(format!("The project on your computer is on {name}")); }
    chip.help(tr!("On {{0}}. Switch branch", name))
        .on_press(|app: &mut App| crate::repository::pick_branch(app, BRANCH))
}

pub fn slash(t: &Theme) -> El {
    label("/", ty::MEDIUM, t.muted_fg.alpha(0.5)).a11y_hidden()
}

pub(crate) fn pick_project(app: &mut App, anchor: &'static str) {
    let here = current(app);
    let projects = match app.db.as_ref().map_err(Clone::clone).and_then(|db| db.projects().map_err(|e| e.to_string())) {
        Ok(projects) => projects,
        Err(e) => return app.show_error(e),
    };
    let closing = projects.iter().find(|p| app.editor().is_none() && here.as_ref() == Some(&p.root)).cloned();
    let close = closing.as_ref().map(|p| p.root.clone());
    let roots: Vec<_> = projects.iter().map(|p| p.root.clone()).collect();
    let mut menu = Menu::new(anchor, move |app, id, tx| match id {
        "open" => crate::projects::open(app, tx),
        "library" => switch_project(app, None),
        "close" => {
            let Some(root) = &close else { return };
            app.with_home(|h, db| {
                let result = db.close_project(root);
                h.refresh(db);
                h.error = result.err().map(|e| e.to_string());
            });
        }
        _ => {
            let root = id.strip_prefix("project/").and_then(|i| i.parse::<usize>().ok()).and_then(|i| roots.get(i)).cloned();
            if root.is_some() { switch_project(app, root); }
        }
    });
    for (i, project) in projects.iter().enumerate() {
        menu = menu.item(Item::new(format!("project/{i}"), project.name()).icon(&solid::FOLDER).checked(here.as_ref() == Some(&project.root)));
    }
    menu = menu.item(Item::new("library", crate::i18n::text(LIBRARY)).icon(&solid::FILE).checked(here.is_none()))
        .separator().item(Item::new("open", tr!("Open Folder…")).icon(&solid::FOLDER_OPEN));
    if let Some(project) = closing {
        menu = menu.item(Item::new("close", tr!("Close {{0}}", project.name())).icon(&solid::X));
    }
    app.open_menu(menu);
}

/// In the editor this opens the project's latest design, a tab first. Home stays on Home.
pub(crate) fn switch_project(app: &mut App, to: Option<PathBuf>) {
    if current(app) == to {
        return;
    }
    if let Some(root) = to.as_ref().filter(|r| !r.is_dir()) {
        return app.show_error(format!("{} is missing. Reconnect its disk or open it from its new location.", root.display()));
    }
    app.with_editor(|ed, db| ed.commit_canvas_text(db));
    let heads = match app.db.as_ref().map_err(Clone::clone)
        .and_then(|db| db.set_current_project(to.as_deref()).and_then(|()| db.heads_in(to.as_deref())).map_err(|e| e.to_string())) {
        Ok(heads) => heads,
        Err(e) => return app.show_error(e),
    };
    if app.editor().is_none() {
        return app.with_home(|h, db| h.refresh(db));
    }
    let open: std::collections::HashSet<_> = app.tab_order.iter().collect();
    match heads.iter().find(|h| open.contains(&h.id)).or(heads.first()) {
        Some(head) => app.open(&head.id),
        None => {
            app.go_home();
            app.with_home(|h, db| h.refresh(db));
        }
    }
}

#[cfg(target_os = "macos")]
pub fn picking(app: &App) -> bool {
    matches!(app.menu.as_ref().map(|m| &m.anchor), Some(crate::menu::Anchor::Key(key)) if [PROJECT, DESIGN, BRANCH].contains(&key.as_str()))
}

/// The parts that fit in `available`, which the design's name always does.
#[cfg(target_os = "macos")]
pub struct Fit {
    project: f32,
    design: f32,
    branch: f32,
    pub width: f32,
}

#[cfg(target_os = "macos")]
impl Fit {
    pub fn new(ed: &Editor, available: f32) -> Fit {
        let width = available.min(520.);
        let branch = if ed.git.branch.is_some() && width >= 270. { 140. } else { 0. };
        let project = if width - branch >= 270. { 140. } else { 0. };
        // Each slash with its gaps takes 9 points; the pill pads 6.
        let slashes = 9. * [project, branch].iter().filter(|w| **w > 0.).count() as f32;
        Fit { project, branch, design: width - project - branch - slashes - 6., width }
    }
}

#[cfg(target_os = "macos")]
pub fn view(t: &Theme, app: &App, ed: &Editor, pill: El, fit: &Fit) -> El {
    let (hidden_project, hidden_branch) = (fit.project == 0., fit.branch == 0.);
    let design = if let Some(edit) = &ed.name_edit {
        crate::tabs::name_field(t, edit)
    } else {
        let name = &ed.design.name;
        let content = crate::tabs::working_mark(app, &ed.design.id, "tab", ed.agent_motion.reduced.get()).into_iter()
            .chain(ed.files.as_ref().and_then(|files| crate::projects::badge(t, files)))
            .chain([label(name.clone(), ty::MEDIUM, t.ink).shrink().min_w(0.).truncate()]);
        part(t, DESIGN, fit.design, content)
            .label(tr!("{{0}}, switch design", name)).help(tr!("Switch or manage designs"))
            .on_press(move |app: &mut App| pick_design(app, hidden_project, hidden_branch))
    };
    let mut path = pill.px(3.).gap(2.);
    if !hidden_project {
        path = path.child(project(t, root(ed).as_ref(), fit.project)).child(slash(t));
    }
    path = path.child(design);
    if let Some(name) = ed.git.branch.as_deref().filter(|_| !hidden_branch) {
        path = path.child(slash(t)).child(branch(t, name, fit.branch));
    }
    path
}

/// The designs beside the open one: tabs in tab order, then the latest others.
#[cfg(target_os = "macos")]
pub(crate) fn pick_design(app: &mut App, hidden_project: bool, hidden_branch: bool) {
    use crate::shortcuts::Command;
    crate::repository::uncommitted_now(app);
    let keys = &app.prefs.shortcuts;
    let Some(active) = app.editor() else { return };
    let here = root(active);
    let heads = match app.db.as_ref().map_err(Clone::clone).and_then(|db| db.heads_in(here.as_deref()).map_err(|e| e.to_string())) {
        Ok(heads) => heads,
        Err(e) => return app.show_error(e),
    };
    let tab = |n: usize, id: &str, name: &str| {
        let item = Item::new(format!("switch/{id}"), name).tab(id, id == active.design.id).uncommitted(app.uncommitted.ids.contains(id));
        if n < 8 { item.keys(keys, Command::TABS[n]) }
        else if n + 1 == app.tab_order.len() { item.keys(keys, Command::LastTab) }
        else { item }
    };
    let tabs: Vec<_> = app.tab_order.iter().enumerate().filter_map(|(n, id)| {
        if let Some(tab) = app.inactive.get(id) {
            return Some((n, &tab.design, tab.files.as_ref().map(|f| &f.root)));
        }
        let ed = app.editor().into_iter().chain(app.background.iter().map(Box::as_ref)).find(|ed| ed.design.id == *id)?;
        Some((n, &ed.design, ed.files.as_ref().map(|f| &f.root)))
    }).collect();

    let files = active.files.clone();
    let project = here.clone();
    let mut menu = Menu::new(DESIGN, move |s, id, tx: &mut rune::Tx| match id {
        "files/show" | "files/copy" => {
            let Some(path) = files.as_ref().and_then(|f| f.path()) else { return };
            if id == "files/show" { crate::projects::show(s, path) } else { crate::projects::copy_path(s, tx, &path) }
        }
        "project" => pick_project(s, DESIGN),
        "branch" => crate::repository::pick_branch(s, DESIGN),
        "new" => s.create(),
        "all" => {
            let chosen = s.db.as_ref().map_err(Clone::clone).and_then(|db| db.set_current_project(project.as_deref()).map_err(|e| e.to_string()));
            s.go_home();
            s.with_home(|h, db| {
                h.refresh(db);
                h.error = chosen.err();
            });
        }
        "rename" => {
            if let Some(ed) = s.editor_mut() {
                ed.name_edit = Some(rune::TextEdit::new(ed.design.name.clone()));
                tx.focus("design-name", true);
            }
        }
        "close" => {
            if let Some(id) = s.editor().map(|ed| ed.design.id.clone()) { s.close_tab(&id); }
        }
        _ => {
            if let Some(design) = id.strip_prefix("switch/") { s.open(design); }
        }
    }).item(Item::new("new", tr!("New Design")).icon(&solid::PLUS).keys(keys, Command::New)).separator();
    for (n, design, _) in tabs.iter().filter(|(_, _, folder)| *folder == here.as_ref()) {
        menu = menu.item(tab(*n, &design.id, &design.name));
    }
    let open: std::collections::HashSet<_> = app.tab_order.iter().collect();
    let mut closed = heads.iter().filter(|h| !open.contains(&h.id));
    for head in closed.by_ref().take(RECENT) {
        menu = menu.item(Item::new(format!("switch/{}", head.id), head.name.clone()).tab(&head.id, false).uncommitted(app.uncommitted.ids.contains(&head.id)));
    }
    if closed.next().is_some() {
        menu = menu.item(Item::new("all", tr!("Show All {{0}}…", heads.len())).icon(&solid::FILE));
    }
    if tabs.iter().any(|(_, _, folder)| *folder != here.as_ref()) {
        menu = menu.separator().heading(tr!("Open from other projects"));
        for (n, design, _) in tabs.iter().filter(|(_, _, folder)| *folder != here.as_ref()) {
            menu = menu.item(tab(*n, &design.id, &design.name));
        }
    }
    menu = menu.separator()
        .item(Item::new("rename", tr!("Rename Design…")).icon(&solid::PENCIL).keys(keys, Command::Rename))
        .item(Item::new("close", tr!("Close Tab")).icon(&solid::X).keys(keys, Command::Close));
    if active.files.as_ref().is_some_and(|f| f.path().is_some()) {
        menu = menu.separator()
            .item(Item::new("files/show", tr!("Show in Finder")).icon(&solid::FOLDER_OPEN))
            .item(Item::new("files/copy", tr!("Copy Folder Path")).icon(&solid::COPY));
    }
    let hidden_branch = hidden_branch && active.git.branch.is_some();
    if hidden_project || hidden_branch {
        menu = menu.separator();
    }
    if hidden_project {
        menu = menu.item(Item::new("project", tr!("Switch Project…")).icon(&solid::FOLDER));
    }
    if hidden_branch {
        menu = menu.item(Item::new("branch", tr!("Switch Branch…")).icon(&solid::GIT_BRANCH));
    }
    app.open_menu(menu);
}

#[cfg(test)]
mod tests {
    use rune::Tx;
    use super::*;

    fn pick(app: &mut App, label: &str) {
        let menu = app.menu.take().expect("menu");
        let id = menu.entries.iter().find_map(|e| match e {
            crate::menu::Entry::Item(i) if i.label == label => Some(i.id.clone()),
            _ => None,
        }).unwrap_or_else(|| panic!("{label} is listed"));
        (menu.pick)(app, &id, &mut Tx::default());
    }

    #[test]
    fn each_project_opens_its_own_designs_and_new_ones_stay_beside_the_open_one() {
        let folders = tempfile::tempdir().expect("folders");
        let mut app = App::init_at(":memory:".into(), true);
        for (folder, design) in [("shop", Some("Cart")), ("blog", Some("Post")), ("bare", None)] {
            let root = folders.path().join(folder);
            std::fs::create_dir(&root).expect("folder");
            let db = app.db.as_ref().expect("db");
            let project = db.open_project(&root).expect("open");
            if let Some(design) = design { db.create_in_project(design, Some(&project.root)).expect("design"); }
        }
        let local = app.db.as_ref().expect("db").create("Local").expect("local").id;
        app.open(&local);
        let at = |app: &App| app.editor().map(|ed| (name(root(ed).as_ref()), ed.design.name.clone()));
        let is = |p: &str, d: &str| Some((p.to_owned(), d.to_owned()));
        assert_eq!(at(&app), is("Library", "Local"));

        pick_project(&mut app, PROJECT);
        pick(&mut app, "shop");
        assert_eq!(at(&app), is("shop", "Cart"));
        app.create();
        assert_eq!(at(&app), is("shop", "Untitled"));

        pick_project(&mut app, PROJECT);
        pick(&mut app, "Library");
        assert_eq!(at(&app), is("Library", "Local"), "shop's designs are not in the library list");

        app.db.as_ref().expect("db").set_current_project(Some(&folders.path().join("blog").canonicalize().expect("path"))).expect("current");
        app.create();
        assert_eq!(at(&app), is("Library", "Untitled"), "the open design decides, not Home's project");

        pick_project(&mut app, PROJECT);
        pick(&mut app, "bare");
        assert!(at(&app).is_none(), "an empty project shows on Home");
    }

    #[test]
    fn the_project_menu_is_wide_enough_for_its_names() {
        let folders = tempfile::tempdir().expect("folders");
        let root = folders.path().join("sheet-playground-two");
        std::fs::create_dir(&root).expect("folder");
        let mut app = App::init_at(":memory:".into(), true);
        app.db.as_ref().expect("db").open_project(&root).expect("open");
        app.with_home(|h, db| h.refresh(db));
        let mut rt = rune::Runtime::new(app, crate::view, (960., 620.), rune::Env::default());
        rt.frame(0.);
        rt.click(PROJECT);
        rt.frame(0.25);
        rt.settle_all();
        rt.frame(0.5);
        let elements = rt.elements();
        for text in ["sheet-playground-two", "Close sheet-playground-two", "Open Folder…"] {
            let shown = elements.iter().rfind(|e| e.text.as_deref() == Some(text)).expect("label").rect[2];
            let needed = rune::text::measure(text, &[], rune::TextStyle { weight: 475., ..ty::MEDIUM }, None).0;
            assert!(shown + 0.5 >= needed, "{text}: {shown} < {needed}");
        }
    }

    #[test]
    fn the_branch_menu_lists_branches_and_leaves_no_job_behind() {
        let folder = tempfile::tempdir().expect("folder");
        let git = |args: &[&str]| assert!(std::process::Command::new("git").current_dir(folder.path())
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false"]).args(args).status().expect("git").success());
        git(&["init", "-q", "-b", "main"]);
        git(&["commit", "-q", "--allow-empty", "-m", "Start"]);
        git(&["branch", "try"]);
        let mut app = App::init_at(":memory:".into(), true);
        app.db.as_ref().expect("db").open_project(folder.path()).expect("open");
        app.with_home(|h, db| h.refresh(db));
        let pressed = rune::time::Instant::now();
        crate::repository::pick_branch(&mut app, BRANCH);
        while app.menu.is_none() && pressed.elapsed().as_secs() < 10 {
            crate::repository::poll(&mut app, &mut Tx::default());
        }
        assert!(app.git_job.is_none());
        let labels: Vec<_> = app.menu.as_ref().expect("menu").entries.iter().filter_map(|e| match e {
            crate::menu::Entry::Item(i) => Some(i.label.as_str()),
            _ => None,
        }).collect();
        assert_eq!(labels, ["main", "try", "New Branch…"]);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_design_menu_lists_closed_designs_and_keeps_other_projects_apart() {
        let folder = tempfile::tempdir().expect("folder");
        let mut app = App::init_at(":memory:".into(), true);
        let db = app.db.as_ref().expect("db");
        let local = db.create("Local").expect("local").id;
        let project = db.open_project(folder.path()).expect("open");
        let [cart, home] = ["Cart", "Home"].map(|n| db.create_in_project(n, Some(&project.root)).expect("design").id);
        app.open(&local);
        app.open(&cart);
        pick_design(&mut app, false, false);
        let entries: Vec<_> = app.menu.as_ref().expect("menu").entries.iter().filter_map(|e| match e {
            crate::menu::Entry::Item(i) => Some(i.id.clone()),
            crate::menu::Entry::Heading(h) => Some(h.clone()),
            crate::menu::Entry::Separator => None,
        }).collect();
        let switch = |id: &str| format!("switch/{id}");
        assert_eq!(entries[..5], ["new".to_owned(), switch(&cart), switch(&home), "Open from other projects".to_owned(), switch(&local)]);
        assert!(!entries.contains(&"project".to_owned()));
        pick_design(&mut app, true, true);
        assert!(app.menu.as_ref().is_some_and(|m| m.ids().any(|id| id == "project")));
        pick(&mut app, "Home");
        assert_eq!(app.editor().map(|ed| ed.design.id.clone()), Some(home));
    }
}
