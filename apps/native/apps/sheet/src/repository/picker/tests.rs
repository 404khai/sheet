use super::*;
use serde_json::json;

fn picker() -> rune::Runtime<App> {
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    let catalog = &mut app.git_picker.catalog;
    catalog.login = "studio".into();
    catalog.loaded = Some(Instant::now());
    for i in 0..1000 {
        let name = format!("studio/project-{i:04}");
        let repo = serde_json::from_value(json!({
            "nameWithOwner":name, "viewerPermission": if i==1 {"READ"} else {"WRITE"},
            "isPrivate":i%2==0, "isArchived":false, "isDisabled":false
        }))
        .expect("repository");
        catalog.rows.push((name, repo));
    }
    let mut rt = rune::Runtime::new(app, crate::view, (960., 620.), rune::Env::default());
    rt.frame(0.);
    rt.update(open);
    rt.frame(0.016);
    rt
}

#[test]
fn searchable_list_mounts_only_visible_rows_and_skips_read_only_choices() {
    let mut rt = picker();
    assert!(rt.find("git/row/0").is_some());
    assert!(rt.find("git/row/999").is_none());
    assert!(rt.state.git_picker.pending.is_none());
    rt.key(KeyEvent { key: Key::Down, mods: Default::default() });
    rt.frame(0.016);
    assert_eq!(rt.state.git_picker.dialog.as_ref().expect("dialog").at, 2);
    rt.key(KeyEvent { key: Key::Text("STUDIO 0999".into()), mods: Default::default() });
    rt.frame(0.016);
    let d = rt.state.git_picker.dialog.as_ref().expect("dialog");
    assert_eq!(d.matches, vec![999]);
    assert_eq!(d.at, 0);
    rt.click("git/toggle");
    rt.frame(0.016);
    assert!(rt.find("git/row/0").is_none());
}

#[test]
fn invalid_link_stays_editable_and_dismissal_does_not_link() {
    let mut rt = picker();
    rt.click("git/source/url");
    rt.frame(0.016);
    rt.key(KeyEvent { key: Key::Text("file:///tmp/repo".into()), mods: Default::default() });
    rt.frame(0.016);
    rt.click("git/submit");
    rt.frame(0.016);
    let d = rt.state.git_picker.dialog.as_ref().expect("dialog");
    assert!(d.invalid.is_some());
    assert_eq!(d.url.text, "file:///tmp/repo");
    rt.click("git/close");
    rt.frame(0.016);
    assert!(!rt.state.git_picker.visible());
    assert!(rt.state.git_job.is_none());
    assert!(rt.state.editor().expect("editor").repository.is_none());
}
