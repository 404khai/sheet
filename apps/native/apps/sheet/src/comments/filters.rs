use std::collections::BTreeSet;

use rune::{El, TextEdit, col, el, row, text_input};
use sheet_db::Comment;
use sheet_model::PageId;

use super::{author, page_at};
use crate::App;
use crate::editor::Editor;
use crate::icons::icon;
use crate::menu::{Item, Menu};
use crate::theme::{Theme, ty};
use crate::widgets::{field_input, icon_button, label};

#[derive(Default)]
pub(super) struct Filters {
    page: Option<PageId>,
    author: Option<String>,
    search: TextEdit,
}

impl Filters {
    pub(super) fn active(&self) -> bool {
        self.page.is_some() || self.author.is_some() || !self.search.text.trim().is_empty()
    }

    pub(super) fn matches(&self, ed: &Editor, c: &Comment) -> bool {
        if self.page.as_ref().is_some_and(|id| *id != page_at(ed, &c.anchor)) {
            return false;
        }
        if let Some(name) = &self.author
            && c.author != *name && !c.messages.iter().any(|m| m.author == *name)
        {
            return false;
        }
        let query = self.search.text.trim();
        if query.is_empty() {
            return true;
        }
        let query = query.to_lowercase();
        let contains = |s: &str| s.to_lowercase().contains(&query);
        contains(&c.node_label)
            || c.messages.iter().any(|m| contains(&m.body) || contains(author(&m.author)))
            || (ed.doc.nodes.contains_key(&c.node_id) && contains(&super::layer_label(&ed.doc, &c.node_id)))
    }
}

pub(super) fn page_name(ed: &Editor, id: &PageId) -> String {
    ed.lists().pages.iter().find(|p| p.id == *id)
        .map_or_else(|| tr!("Removed page").to_owned(), |p| p.name.clone())
}

fn pages(ed: &Editor) -> Menu {
    let current = &ed.comment_ui.filters.page;
    let options = ed.lists();
    let choices = options.clone();
    let mut menu = Menu::new("comments/page", move |s, key, _| {
        if let Some(ed) = s.editor_mut() {
            ed.comment_ui.filters.page = key.parse::<usize>().ok()
                .and_then(|i| choices.pages.get(i)).map(|p| p.id.clone());
        }
    }).item(Item::new("all", tr!("All pages")).checked(current.is_none()));
    for (index, page) in options.pages.iter().enumerate() {
        menu = menu.item(Item::new(index.to_string(), &page.name).checked(current.as_ref() == Some(&page.id)));
    }
    menu
}

fn authors(ed: &Editor) -> Menu {
    let current = &ed.comment_ui.filters.author;
    let mut menu = Menu::new("comments/author", |s, key, _| {
        if let Some(ed) = s.editor_mut() {
            ed.comment_ui.filters.author = key.strip_prefix("by:").map(str::to_owned);
        }
    }).item(Item::new("all", tr!("All authors")).checked(current.is_none()));
    let names: BTreeSet<_> = ed.comments.iter()
        .flat_map(|c| c.messages.iter().map(|m| &m.author)).collect();
    for name in names {
        menu = menu.item(Item::new(format!("by:{name}"), author(name)).checked(current.as_ref() == Some(name)));
    }
    menu
}

fn picker(t: &Theme, key: &'static str, title: &str, choice: &str, menu: fn(&Editor) -> Menu) -> El {
    row().key(key).grow(1.0).w(0.0).min_w(0.0).h(28.0).px(8.0).gap(4.0)
        .radius(6.0).items_center().fill(t.field).hover(t.hover).border(1.0, t.field_edge)
        .focusable(true).label(format!("{title}: {choice}")).help(title.to_owned())
        .child(label(choice.to_owned(), ty::SM, t.ink).truncate().min_w(0.0).grow(1.0))
        .child(icon("chevron-down", 12.0, t.muted_fg))
        .on_press(move |s: &mut App| {
            if let Some(ed) = s.editor() {
                s.open_menu(menu(ed));
            }
        })
}

pub(super) fn controls(t: &Theme, ed: &Editor) -> El {
    let filters = &ed.comment_ui.filters;
    let page = filters.page.as_ref().map(|p| page_name(ed, p));
    let name = filters.author.as_deref().map(author);
    let search = text_input(&filters.search, ty::SM).single_line().key("comment-search").w_full()
        .label(tr!("Search comments, replies and layers")).color(t.ink)
        .placeholder(tr!("Search comments and replies"), t.muted_fg)
        .on_input_key(|s: &mut App, key, tx| {
            if key.key != rune::Key::Escape { return false; }
            if let Some(ed) = s.editor_mut() {
                ed.comment_ui.filters.search = TextEdit::new("");
            }
            tx.blur();
            true
        })
        .on_edit(|s: &mut App| s.editor_edit(|ed| Some(&mut ed.comment_ui.filters.search)));
    let fields = row().w_full().items_center().gap(6.0)
        .child(picker(t, "comments/page", tr!("Filter by page"), page.as_deref().unwrap_or(tr!("All pages")), pages))
        .child(picker(t, "comments/author", tr!("Filter by author, including replies"), name.unwrap_or(tr!("All authors")), authors));
    let clear = filters.active().then(|| {
        icon_button(t, "comments/clear", "close", tr!("Clear comment filters"))
            .label(tr!("Clear comment filters")).on_press(|s: &mut App| {
                if let Some(ed) = s.editor_mut() {
                    ed.comment_ui.filters = Filters::default();
                }
            })
    });
    col().w_full().gap(6.0)
        .child(row().w_full().items_center().gap(4.0)
            .child(el().grow(1.0).min_w(0.0).child(field_input(t, search, "comment-search")))
            .children(clear))
        .child(fields)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::RightTab;
    use sheet_db::comments::{Anchor, NewComment};

    #[test]
    fn filters_include_replies_and_keep_pin_numbers_and_batch_scope() {
        let mut app = App::init_at(":memory:".into(), true);
        app.create();
        app.with_editor(|ed, db| {
            ed.add_frame(db, 320., 220., "Board");
            let first = db.create_comment(&ed.design.id, ed.selected.as_deref().expect("board"), "Board", "Check this").expect("comment");
            db.reply_to_comment(&ed.design.id, &first.id, "Codex", "Tighter CAFÉ spacing").expect("reply");
            ed.add_page(db);
            let second = db.create_comment_thread(&ed.design.id, NewComment {
                anchor: Anchor::Canvas { page_id: ed.page.clone(), at: [200., 100.] },
                label: "Canvas", body: "Other page", author: "Codex", markup: vec![], assign: None,
            }).expect("comment");
            ed.set_right(db, RightTab::Comments);
            ed.comment_ui.marked = vec![first.id.clone(), second.id];
        });
        let mut rt = rune::Runtime::new(app, crate::view, (1280., 820.), rune::Env::default());
        rt.frame(0.);
        rt.settle_all();
        rt.click("comments/page");
        rt.click("menu/item/1/0");
        rt.click("comments/author");
        rt.click("menu/item/1/by:Codex");
        rt.click("comment-search");
        rt.paste(" café ");
        rt.frame(0.016);
        let ed = rt.state.editor().expect("editor");
        assert_eq!(ed.comment_ui.filters.page, Some(None));
        assert_eq!(ed.comment_ui.filters.author.as_deref(), Some("Codex"));
        assert_eq!(ed.comment_ui.filters.search.text.trim(), "café");
        let (first, second) = (ed.comment_ui.marked[0].clone(), ed.comment_ui.marked[1].clone());
        assert!(rt.find(&format!("comment/{first}")).is_some());
        assert!(rt.find(&format!("comment/{second}")).is_none());
        rt.click(&format!("comment/jump/{first}"));
        rt.frame(0.016);
        assert_eq!(rt.state.editor().expect("editor").page, None);
        assert!(rt.find(&format!("pin/{first}")).is_some());
        rt.click("comments/assign");
        rt.frame(0.016);
        rt.click("menu/item/1/codex");
        rt.frame(0.016);
        let ed = rt.state.editor().expect("editor");
        for c in &ed.comments {
            assert_eq!(c.status.agent(), (c.id == first).then_some("codex"));
        }
        rt.click("comments/clear");
        rt.frame(0.016);
        assert!(rt.find(&format!("comment/{second}")).is_some());
    }

    #[test]
    fn resolving_and_jumping_to_a_removed_layer_uses_its_last_position_and_pauses_follow() {
        let mut app = App::init_at(":memory:".into(), true);
        app.create();
        let presence = app.presence.clone();
        app.with_editor(|ed, db| {
            ed.viewport = [0., 0., 620., 440.];
            ed.add_page(db);
            ed.add_frame(db, 300., 200., "Board");
            let page = ed.page.clone();
            let thread = db.create_comment(&ed.design.id, ed.selected.as_deref().expect("frame"), "Board", "Review").expect("thread");
            ed.refresh_comments(db);
            let pin = ed.comments[0].anchor.position().expect("remembered pin");
            ed.delete_selected(db);
            ed.resolve_comment(db, &thread.id, true);
            ed.set_page(None);
            let agent = sheet_server::Agent {
                session: "work".into(), name: "Codex".into(), kind: sheet_server::AgentKind::Codex,
            };
            presence.begin(&ed.design.id, &agent, "writeHtml", &[], None);
            ed.observe_agents(&presence, sheet_db::now_ms());
            ed.comment_ui.filters.page = Some(None);
            ed.open_comment(db, &thread.id);
            assert_eq!(ed.page, page);
            assert_eq!(ed.to_page([310., 220.]), pin.at);
            assert!(ed.show_resolved);
            assert_eq!(ed.comment_ui.active, Some(thread.id));
            assert!(!ed.comment_ui.filters.active());
            assert!(!ed.agent_motion.following());
        });
    }
}
