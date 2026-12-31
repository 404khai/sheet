use super::*;
use crate::tools::Ctx;
use sheet_db::Db;
use sheet_model::interactions::Action;

fn call(db: &Db, name: &str, args: &Value) -> Out {
    let agent = crate::Agent { chat: None, session: "s".into(), kind: crate::AgentKind::Other, name: "Agent".into() };
    Ctx { db, addr: None, agent: &agent, presence: &Default::default(), screenshots: &Default::default(), pages: &Default::default() }.call(name, args)
}

fn tool(db: &Db, name: &str, args: Value) -> Value {
    call(db, name, &args).unwrap_or_else(|e| panic!("{name}: {}", e.0))
}

#[test]
fn cloning_an_anchored_frame_keeps_its_size_and_clears_the_original() {
    let db = Db::in_memory().expect("db");
    for css in [
        "right:40px;bottom:10px;width:380px;height:220px",
        "left:25%;top:50%;width:240px;height:160px",
        "left:10px;right:30px;top:40px;bottom:80px",
        "inset:20px",
    ] {
        let design = db.create("Card").expect("design").id;
        let html = format!("<style>.card{{{css}}}</style><article class='card'>Card</article>");
        let original = tool(&db, "writeHtml", json!({"designId":design,"html":html}));
        let id = &original["rootIds"][0];
        let copy = tool(&db, "editLayer", json!({"designId":design,"action":"clone","nodeId":id,"expectedRevision":1}));
        let doc = db.get(&design).expect("design").document;
        let (_, layout) = sheet_render::lay_out(&doc, &None, &Default::default());
        let rect = |node: &Value| layout.boxes[layout.by_node[node.as_str().expect("frame")]].rect;
        let [x, y, w, h] = rect(id);
        let [a, b, width, height] = rect(&copy["rootIds"][0]);
        assert_eq!([width, height], [w, h], "{css}");
        assert!(a >= x + w || b >= y + h || x >= a + width || y >= b + height, "{css}: {a},{b} overlaps {x},{y}");
    }
}

/// The page grows to its content, and the frame's percentages with it. The copy is pinned in
/// points, so they must come from the same page.
#[test]
fn cloning_a_frame_on_a_page_its_content_grew_puts_the_copy_beside_it() {
    let db = Db::in_memory().expect("db");
    for css in ["left:0;top:50%", "left:0;top:calc(50% + 7px)", "left:0;bottom:max(20%, 30px)", "right:min(10%, 40px);bottom:10%"] {
        let design = db.create("Long").expect("design").id;
        let html = format!("<style>.card{{position:absolute;width:240px;height:160px;{css}}}</style><div style='position:static;width:10px;height:9000px'></div><article class='card'>Card</article>");
        let original = tool(&db, "writeHtml", json!({"designId":design,"html":html}));
        let id = &original["rootIds"][1];
        let before = db.get(&design).expect("design").document;
        let (styled, layout) = sheet_render::lay_out(&before, &None, &Default::default());
        assert_eq!(layout.size.1, 9000., "{css}");
        let free = crate::presence::FramePlacement { left: None, top: None, width: 240., height: 160., outset: 0. };
        let (left, top) = free.position(&before, &None, &styled, &layout).expect("room");
        let copy = tool(&db, "editLayer", json!({"designId":design,"action":"clone","nodeId":id,"expectedRevision":1}));
        let doc = db.get(&design).expect("design").document;
        let (_, layout) = sheet_render::lay_out(&doc, &None, &Default::default());
        let [x, y, w, h] = layout.boxes[layout.by_node[copy["rootIds"][0].as_str().expect("copy")]].rect;
        assert!((f64::from(x) - left).abs() < 0.6 && (f64::from(y) - top).abs() < 0.6, "{css}: at {x},{y}, not {left},{top}");
        assert_eq!([w, h], [240., 160.], "{css}");
    }
}

#[test]
fn day_shift_receipt_survives_a_restart_and_leaves_night_shift_alone() {
    let dir = tempfile::tempdir().expect("directory");
    let path = dir.path().join("design.db");
    let db = Db::open(&path).expect("db");
    let design = db.create("Radio").expect("design").id;
    let frame = tool(&db, "createFrame", json!({"designId":design,"name":"Night Shift","width":640,"height":360}));
    let night = frame["frameId"].as_str().expect("board");
    let html = tool(
        &db,
        "writeHtml",
        json!({
            "designId": design, "parentId": night,
            "html": "<div data-name='Poster' style='display:flex;flex-direction:column;width:640px;height:360px;background:var(--paper)'>
            <div data-name='Masthead'><div><div></div><div>RADIO HALL</div></div><div>AFTER HOURS / 08</div></div>
            <div data-name='Bill' style='display:flex'><div data-name='Title'>Night Shift</div>
                <div data-name='Grooves' style='background:var(--signal)'><div><div><div></div></div></div></div>
            </div>
            <div data-name='Schedule'><div>FRI 18 DEC</div><div>19:30 — 21:00</div><div>STUDIO 03</div></div>
        </div>",
        }),
    );
    let poster = html["rootIds"][0].as_str().expect("poster");
    let index = db.get(&design).expect("poster").document.index();
    let [masthead, bill, schedule] = index.children(poster) else { panic!("poster") };
    let [title, disc] = index.children(bill) else { panic!("bill") };
    let text = &index.children(title)[0];
    let episode = &index.children(&index.children(masthead)[1])[0];
    let date = &index.children(&index.children(schedule)[0])[0];
    let time = &index.children(&index.children(schedule)[1])[0];
    tool(
        &db,
        "setInteractions",
        json!({
            "designId": design, "nodeId": title,
            "interactions": [{"id":"go","trigger":{"kind":"click"},"action":{"kind":"scrollTo","target":disc}}],
        }),
    );
    let main = db.get(&design).expect("main").document;
    let request = json!({
        "designId":design, "nodeId":night, "action":"clone", "expectedRevision":3,
        "mapIds":[poster, bill, title, disc, text, episode, date, time], "idempotencyKey":"day-shift",
    });
    let copy = tool(&db, "editLayer", request.clone());
    let day = copy["rootIds"][0].as_str().expect("day");
    let map = &copy["idMap"];
    assert_eq!(map.as_object().expect("requested IDs").len(), 8);
    assert_eq!(copy["revision"], 4);
    assert_eq!(copy["position"], json!({"left":"768px","top":"80px"}));
    assert_eq!(copy["parents"][0]["childIds"], json!([night, day]));
    assert!(copy.get("changedNodeIds").is_none());
    let move_disc = json!({
        "designId":design,"action":"move","nodeId":map[disc],"targetId":map[title],
        "position":"before","expectedRevision":4,"idempotencyKey":"place-disc",
    });
    let moved = tool(&db, "editLayer", move_disc.clone());
    assert_eq!(moved["revision"], 5);
    assert_eq!(moved["parents"], json!([{"parentId":map[bill],"childIds":[map[disc],map[title]]}]));
    let edit = tool(
        &db,
        "applyWebTransaction",
        json!({
            "designId":design, "expectedRevision":5,
            "transaction":{"id":"rename","label":"Day Shift","operations":[
                {"type":"node.patch","id":day,"patch":{"kind":"element","attributes":{"data-name":"Day Shift"}}},
                {"type":"node.patch","id":map[poster],"patch":{"kind":"element","styles":{"background":"var(--signal)"}}},
                {"type":"node.patch","id":map[disc],"patch":{"kind":"element","styles":{"background":"var(--paper)"}}},
                {"type":"node.patch","id":map[text],"patch":{"kind":"text","text":"Day Shift"}},
                {"type":"node.patch","id":map[episode],"patch":{"kind":"text","text":"MORNING SET / 09"}},
                {"type":"node.patch","id":map[date],"patch":{"kind":"text","text":"SAT 19 DEC"}},
                {"type":"node.patch","id":map[time],"patch":{"kind":"text","text":"10:00 — 11:30"}}
            ]}
        }),
    );
    assert_eq!(edit["revision"], 6);
    drop(db);
    let db = Db::open(&path).expect("reopen");
    for (args, result) in [(&request, &copy), (&move_disc, &moved)] {
        let replay = tool(&db, "editLayer", args.clone());
        assert_eq!(replay["duplicate"], true);
        assert_eq!(replay["currentRevision"], 6);
        for field in ["rootIds", "idMap", "revision", "parents"] {
            assert_eq!(replay[field], result[field]);
        }
    }
    let mut changed = request.clone();
    changed["mapIds"] = json!([title]);
    assert!(call(&db, "editLayer", &changed).is_err());
    changed["idempotencyKey"] = json!("another");
    assert_eq!(tool(&db, "editLayer", changed)["reason"], "stale");
    let (head, after) = db.current_design(&design).expect("design");
    assert_eq!(head.revision, 6);
    assert_eq!(after.node_html(night), main.node_html(night));
    let html = after.node_html(day);
    for label in ["Day Shift", "MORNING SET / 09", "SAT 19 DEC", "10:00 — 11:30"] {
        assert!(html.contains(label));
    }
    assert!(after.descendants(&after.index(), day).iter().all(|id| !main.nodes.contains_key(id)));
    assert!(
        matches!(&after.interactions(map[title].as_str().expect("new title"))[0].action, Action::ScrollTo { target } if target == &map[disc])
    );
}

#[test]
fn large_sibling_lists_return_a_window_around_the_edit_not_the_subtree() {
    let db = Db::in_memory().expect("db");
    let design = db.create("List").expect("design").id;
    let html = format!("<main>{}</main>", "<div><i></i></div>".repeat(100));
    let imported = tool(&db, "writeHtml", json!({"designId":design,"html":html}));
    let parent = imported["rootIds"][0].as_str().expect("parent");
    let index = db.get(&design).expect("list").document.index();
    let child = &index.children(parent)[0];
    let receipt = tool(&db, "editLayer", json!({"designId":design,"action":"clone","nodeId":child,"expectedRevision":1}));
    let order = &receipt["parents"][0];
    assert_eq!(order["total"], 101);
    assert_eq!(order["offset"], 101 - MAX_IDS);
    assert_eq!(order["childIds"].as_array().expect("order").len(), MAX_IDS);
    assert_eq!(order["childIds"][MAX_IDS - 1], receipt["rootIds"][0]);
    assert_eq!(receipt["idMap"], json!({}));
}

#[test]
fn studio_pass_move_preserves_fractional_world_position_then_discloses_flow() {
    let db = Db::in_memory().expect("db");
    let design = db.create("Interaction lab").expect("design").id;
    let html = tool(
        &db,
        "writeHtml",
        json!({"designId":design,"html":"
        <style>.row {display:flex}</style>
        <div style='position:absolute;left:-258px;top:-182px;width:515px;height:326px;overflow:hidden'></div>
        <div style='position:absolute;left:-224px;top:-138.5px;display:flex;gap:26px;width:414px;height:96px'>
          <div style='width:56px;height:56px'></div><div>Radio <span style='color:var(--signal)'>Hall</span></div>
        </div>
        <section class='row'><b>Footer</b></section>"}),
    );
    let ids = html["rootIds"].as_array().expect("roots");
    let [board, lockup, row] = ids.as_slice() else { panic!("board, lockup and row") };
    let id = lockup.as_str().expect("lockup");
    let source = db.get(&design).expect("source").document;
    let footer = source.index().children(row.as_str().expect("row"))[0].clone();
    let request = |rev, pos, target: &Value| {
        json!({
            "designId":design, "nodeId":lockup, "action":"move", "targetId":target, "position":pos,"expectedRevision":rev,
        })
    };
    let moved = tool(&db, "editLayer", request(1, "inside", board));
    assert_eq!(moved["position"], json!({"left":"34px","top":"43.5px"}));
    assert_eq!(moved["flowChanged"], false);
    assert_eq!(
        moved["parents"],
        json!([
            {"parentId":null,"childIds":[board,row]}, {"parentId":board,"childIds":[lockup]}
        ])
    );
    let placed = db.get(&design).expect("updated").document;
    assert_eq!(placed.element(id).expect("row").styles["top"], "43.5px");
    assert_eq!(placed.descendants(&placed.index(), id), source.descendants(&source.index(), id));
    let flow = tool(&db, "editLayer", request(2, "after", &json!(footer)));
    assert_eq!(flow["flowChanged"], true);
    assert_eq!(flow["inFlow"], true);
    assert_eq!(flow["parents"][1], json!({"parentId":row,"childIds":[footer, lockup]}));
    let after = db.get(&design).expect("updated").document;
    let styles = &after.element(id).expect("row").styles;
    assert_ne!(styles.get("position").map(String::as_str), Some("absolute"));
    assert!(!styles.contains_key("left") && !styles.contains_key("top"));
    assert_eq!(styles["gap"], "26px");
    let same = tool(&db, "editLayer", request(3, "inside", row));
    assert_eq!(same["applied"], false);
    assert_eq!(same["revision"], 3);
}

#[test]
fn a_destination_rule_cannot_silently_move_a_free_layer() {
    let db = Db::in_memory().expect("db");
    let design = db.create("Free layers").expect("design").id;
    let html = tool(
        &db,
        "writeHtml",
        json!({
            "designId":design,
            "html":"<style>.frame .child {left:1px !important}</style>
            <div class='frame' style='width:400px;height:400px'></div>
            <div class='child' style='position:absolute;left:240px;top:130px;width:50px;height:50px'></div>"
        }),
    );
    let before = db.get(&design).expect("before").document;
    let request = json!({
        "designId":design, "nodeId":html["rootIds"][1], "action":"move", "position":"inside",
        "targetId":html["rootIds"][0], "expectedRevision":1,
    });
    assert!(call(&db, "editLayer", &request).is_err());
    assert_eq!(db.get(&design).expect("after").document, before);
}

#[test]
fn guarded_layer_edits_refuse_ambiguous_targets_cycles_and_component_internals() {
    let db = Db::in_memory().expect("db");
    let design = db.create("Guarded").expect("design").id;
    let doc = db.get(&design).expect("read").document;
    let plan = doc
        .import_component(&sheet_model::jsx::Import {
            symbol: "Station".into(),
            code: "function Station(){return <div><b>Live</b></div>}".into(),
            ..Default::default()
        })
        .expect("component");
    db.apply(&design, 0, &Transaction::new("Define", plan.operations), "editor").expect("define");
    let html = tool(&db, "writeHtml", json!({"designId":design,"html":"<Station/><section><div>Text</div></section>"}));
    let instance = html["rootIds"][0].as_str().expect("instance");
    let frame = html["rootIds"][1].as_str().expect("section");
    let before = db.get(&design).expect("read").document;
    let index = before.index();
    let part = &index.children(instance)[0];
    let child = &index.children(frame)[0];
    let template = &before.instance_rooted_at(instance).expect("instance").bindings[instance];
    for mut args in [
        json!({"nodeId":part, "action":"clone"}),
        json!({"nodeId":template, "action":"clone"}),
        json!({"nodeId":frame, "action":"clone", "mapIds":[part]}),
        json!({"nodeId":frame, "action":"clone", "mapIds":[child,child]}),
        json!({"nodeId":frame, "action":"clone", "targetId":instance}),
        json!({"nodeId":frame, "action":"move", "targetId":child, "position":"inside"}),
        json!({"nodeId":frame, "action":"move", "targetId":instance, "position":"inside"}),
        json!({"nodeId":frame, "action":"move", "targetId":part, "position":"after"}),
        json!({"nodeId":frame, "action":"move", "targetId":instance, "position":"before", "parentId":child}),
        json!({"nodeId":child, "action":"move", "targetId":frame}),
    ] {
        args["designId"] = json!(design);
        args["expectedRevision"] = html["revision"].clone();
        assert!(call(&db, "editLayer", &args).is_err(), "{args}");
    }
    let unguarded = json!({"designId":design, "nodeId":frame, "action":"clone"});
    assert!(call(&db, "editLayer", &unguarded).is_err());
    assert_eq!(db.get(&design).expect("unchanged").document, before);
    assert_eq!(db.revision(&design).expect("revision"), Some(2));
}

#[test]
fn moves_refuse_unrendered_destinations_and_transformed_ancestors_and_keep_stretched_sizes() {
    let db = Db::in_memory().expect("db");
    let design = db.create("Moves").expect("design").id;
    let html = tool(&db, "writeHtml", json!({"designId":design,"html":"
        <div style='display:none'><div></div></div>
        <select><option>One</option></select>
        <div style='position:absolute;left:0;top:600px;width:300px;height:300px;transform:translateX(100px)'><div style='width:200px;height:200px'></div></div>
        <div style='position:absolute;left:0;top:0;width:300px;height:300px'><div style='position:absolute;left:10px;right:10px;top:20px;bottom:30px'></div></div>
        <div style='position:absolute;left:500px;top:0;width:400px;height:400px'></div>
        <div style='width:80px'>Plain</div>"}));
    let roots: Vec<&str> = html["rootIds"].as_array().expect("roots").iter().map(|v| v.as_str().expect("id")).collect();
    let [hidden, select, transformed, frame, board, plain] = roots.as_slice() else { panic!("six roots") };
    let index = db.get(&design).expect("doc").document.index();
    let inner = index.children(transformed)[0].clone();
    let stretched = index.children(frame)[0].clone();
    let before = db.get(&design).expect("before").document;
    let request = |node: &str, target: &str| json!({
        "designId":design, "nodeId":node, "action":"move", "position":"inside", "targetId":target, "expectedRevision":1,
    });
    assert!(call(&db, "editLayer", &request(plain, hidden)).is_err());
    assert!(call(&db, "editLayer", &request(plain, select)).is_err());
    assert!(call(&db, "editLayer", &request(&stretched, &inner)).is_err());
    assert_eq!(db.get(&design).expect("unchanged").document, before);
    let moved = tool(&db, "editLayer", request(&stretched, board));
    assert_eq!(moved["position"], json!({"left":"-490px","top":"20px"}), "{moved}");
    let after = db.get(&design).expect("after").document;
    let styles = &after.element(&stretched).expect("stretched").styles;
    assert_eq!((styles["width"].as_str(), styles["height"].as_str()), ("280px", "250px"));
    assert!(!styles.contains_key("right") && !styles.contains_key("bottom"));
}
