//! Kits drawn end to end. The kit reader runs as a process of this program, so this has its own
//! `main` instead of the test harness.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use serde_json::{Value, json};
use sheet_kits::store::Sources;
use sheet_kits::{Kit, Layer, engine};

fn part(name: &str, code: &str) -> Value {
    json!({ "name": name, "type": "registry:ui", "files": [{ "path": format!("ui/{name}.tsx"), "type": "registry:ui", "content": code }] })
}

fn sources(items: Vec<Value>) -> Sources {
    serde_json::from_value(json!({
        "id": "t", "items": items, "css": null,
        "vars": { "light": { "primary": "oklch(0.205 0 0)" }, "dark": { "primary": "red", "border": "blue" } },
    })).expect("sources")
}

fn blank() -> Kit {
    Kit { id: "t".into(), name: "Test".into(), ..Default::default() }
}

fn named(count: usize) -> Vec<Value> {
    (0..count).map(|i| part(&format!("part-{i:02}"), &format!("export function Part{i:02}() {{ return <div className=\"p-{}\">{i}</div> }}", i % 9 + 1))).collect()
}

/// What `code` draws with shadcn's components and the test kit's, as JSON to look things up in.
fn draw(items: &[Value], code: &str) -> Vec<Value> {
    let layers = engine::draw(&sources(items.to_vec()), &mut blank(), code, 1280.0, true, true).unwrap_or_else(|e| panic!("{code}: {e}"));
    layers.iter().map(|l: &Layer| serde_json::to_value(l).expect("layer")).collect()
}

fn workers_agree() {
    let sources = sources(named(40));
    let mut most = 0;
    let mut once = || engine::compile(&sources, blank(), &mut |done, _| { most = most.max(done); true }).expect("kit");
    let (a, b) = (once(), once());
    assert_eq!((a.items.len(), most), (40, 40));
    assert!(a == b, "a kit does not depend on which worker finishes first");
}

fn a_stuck_component_costs_only_itself() {
    let mut items = named(12);
    items.insert(3, part("stuck", "export function Stuck() { for (;;) {} }"));
    items.insert(8, part("needy", "export function Needy({ rows }) { return <div>{rows.length.x.y}</div> }"));
    let start = Instant::now();
    let kit = engine::compile(&sources(items), blank(), &mut |_, _| true).expect("kit");
    assert_eq!(kit.items.len(), 12);
    assert_eq!(kit.skipped.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["stuck", "needy"]);
    assert!(start.elapsed().as_secs() < 20, "took {:?}", start.elapsed());
}

fn an_older_drawing_is_drawn_again() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = sheet_kits::store::Store::beside(&dir.path().join("sheet.db"));
    let (sources, old) = (sources(named(3)), blank());
    store.save(&old, &sources).expect("save");
    store.redraw("t").expect("redraw");
    let kit = store.get("t").expect("kit");
    assert_eq!((kit.items.len(), kit.drawing), (3, sheet_kits::DRAWING));
}

fn what_a_control_opens_is_kept() {
    let drawn = Value::from(draw(&[], r#"<Popover open={false}><PopoverTrigger>More</PopoverTrigger><PopoverContent>Inside</PopoverContent></Popover>"#));
    assert_eq!(drawn[0]["attrs"]["aria-controls"], drawn[1]["attrs"]["id"], "{drawn}");
    assert_eq!((&drawn[0]["attrs"]["data-state"], &drawn[1]["attrs"]["hidden"]), (&json!("closed"), &json!("")));
}

fn stop_adds_nothing() {
    let asked = AtomicUsize::new(0);
    let made = engine::compile(&sources(named(40)), blank(), &mut |_, _| asked.fetch_add(1, Ordering::Relaxed) < 3);
    assert_eq!(made.err().as_deref(), Some("Stopped. Nothing was added."));
    // The kit's last component stops the reader itself. Stop still wins.
    let start = Instant::now();
    let made = engine::compile(&sources(vec![part("stuck", "export function Stuck() { for (;;) {} }")]), blank(), &mut |_, _| start.elapsed().as_millis() < 700);
    assert_eq!(made.err().as_deref(), Some("Stopped. Nothing was added."));
    assert!(start.elapsed().as_secs() < 5, "took {:?}", start.elapsed());
}

fn nothing_that_runs_gets_through() {
    let drawn = draw(&[], r#"<div className="p-1"><img src="https://x.y/x" onerror="alert(1)" className="p-1"/>{React.createElement("SCRIPT", null, "alert(1)")}<a href={"java\nscript:alert(1)"}>go</a></div>"#);
    let text = Value::from(drawn).to_string().to_lowercase();
    assert!(text.contains("https://x.y/x"));
    for bad in ["onerror", "alert", "script"] { assert!(!text.contains(bad), "{bad}: {text}"); }
}

fn styles_settle_as_a_browser_would() {
    let at = |code: &str, path: &str| {
        let drawn = Value::from(draw(&[], code));
        drawn.pointer(path).cloned().unwrap_or_else(|| panic!("no {path} in {drawn}"))
    };
    assert_eq!(at(r#"<div className="[@media(max-width:1280px)]:p-2">x</div>"#, "/0/styles/padding"), "8px");
    assert_eq!(at(r#"<div className="[--size:20px] h-[var(--size)]" style={{ "--size": "40px" }}>x</div>"#, "/0/styles/height"), "40px");
    assert_eq!(at(r#"<div className="p-0!" style={{ padding: 20 }}>x</div>"#, "/0/styles/padding"), "0px !important");
    // A variable that names itself is no value at all, so the fallback counts.
    assert_eq!(at(r#"<div style={{ "--a": "var(--b)", "--b": "var(--a)", height: "var(--a, 20px)" }}>x</div>"#, "/0/styles/height"), "20px");
    let siblings = r#"<><i className="p-1 first:p-2 last:p-3">a</i><i className="p-1 first:p-2 last:p-3">b</i></>"#;
    assert_eq!((at(siblings, "/0/styles/padding"), at(siblings, "/1/styles/padding")), (json!("8px"), json!("12px")));
    assert_eq!(at(r#"<div className="hover:not-focus:bg-red-500 p-1">x</div>"#, "/0/states/0/selector"), "&:hover:not(:focus)");
    assert_eq!(at(r#"<select value="Banana"><option>Apple</option><option>Banana</option></select>"#, "/0/children/0/text"), "Banana");
    let shut = r#"<Collapsible open={false}><CollapsibleTrigger>More</CollapsibleTrigger><CollapsibleContent>Hidden</CollapsibleContent></Collapsible>"#;
    // What is closed is kept out of sight for Play to open.
    let shown = |code: &str| !Value::from(draw(&[], code)).to_string().contains("\"hidden\"");
    assert!(!shown(shut), "an explicit false stays closed");
    assert!(shown(&shut.replace(" open={false}", "")), "otherwise it is drawn open");
}

fn components_link_only_when_props_say_everything() {
    let kit = engine::compile(&sources(vec![
        part("tagged", "export function Tagged({ variant = \"button\", children }: { variant?: \"button\" | \"link\" }) { const C = variant === \"link\" ? \"a\" : \"button\"; return <C className=\"p-1\">{children}</C> }"),
        part("both", "export function Both({ size = \"sm\", tone = \"a\" }: { size?: \"sm\" | \"lg\", tone?: \"a\" | \"b\" }) { const C = size === \"lg\" && tone === \"b\" ? \"a\" : \"button\"; return <C className={size === \"lg\" ? \"p-4\" : tone === \"b\" ? \"p-2\" : \"p-1\"}>Hi</C> }"),
        part("plain", "export function Plain({ size }: { size?: \"sm\" | \"lg\" }) { return <h2 className={size === \"lg\" ? \"p-4\" : \"p-2\"}>Hi</h2> }"),
    ]), blank(), &mut |_, _| true).expect("kit");
    let atom = |name: &str| kit.item(name).and_then(|i| kit.atom_of(i));
    assert!(atom("tagged").is_none(), "one component cannot be two elements");
    assert!(atom("both").is_none(), "not even when two props together change it");
    assert!(atom("plain").is_some());
    let heading = part("heading", "export function Heading({ title = \"Default\", size }: { title?: string, size?: \"sm\" | \"lg\" }) { return <h2 className={size === \"lg\" ? \"p-4\" : \"p-2\"}>{title}</h2> }");
    let drawn = |code: &str| Value::from(draw(std::slice::from_ref(&heading), code)).to_string();
    assert!(drawn("<Heading />").contains(r#""t":"use""#), "the default look links");
    let custom = drawn(r#"<Heading title="Custom" />"#);
    assert!(custom.contains("Custom") && !custom.contains(r#""t":"use""#), "words no prop carries stay layers: {custom}");
    let border = kit.tokens.get("t-border");
    assert_eq!(border.and_then(|t| t.dark.as_deref()), Some("blue"), "a variable only dark mode sets is kept");
}

/// Every declaration of `name` in the component `item` becomes, with the selector it is under.
fn declared(item: Value, name: &str) -> Vec<(String, String)> {
    let kit = engine::compile(&sources(vec![item]), blank(), &mut |_, _| true).expect("kit");
    let mut css: String = kit.atoms.values().map(|a| a.css.as_str()).collect();
    let mut stack: Vec<Layer> = if css.is_empty() { kit.items.iter().flat_map(|i| i.examples.iter().take(1)).flat_map(|e| e.nodes.clone()).collect() } else { Vec::new() };
    stack.reverse();
    while let Some(layer) = stack.pop() {
        let Layer::El { styles, states, children, .. } = layer else { continue };
        for (selector, decls) in std::iter::once(("&".to_owned(), styles)).chain(states.into_iter().map(|s| (s.selector.rsplit_once("@keyframes ").map_or(s.selector.clone(), |(_, k)| k.split_once(' ').expect("step").1.to_owned()), s.decls))) {
            css += &format!("{selector} {{\n{}}}\n", decls.iter().map(|(k, v)| format!("{k}: {v};\n")).collect::<String>());
        }
        stack.extend(children.into_iter().rev());
    }
    let (mut out, mut at) = (Vec::new(), String::new());
    for line in css.lines() {
        if let Some(selector) = line.strip_suffix(" {") { at = selector.to_owned(); }
        if let Some(value) = line.trim().strip_prefix(name).and_then(|l| l.strip_prefix(": ")) { out.push((at.clone(), value.trim_end_matches(';').to_owned())); }
    }
    out
}

fn motion_comes_along() {
    // A kit's own keyframes, with the variables that set how far and how fast.
    let mut marquee = part("marquee", "export function Marquee() { return <div className=\"[--gap:1rem] [--duration:12s]\"><p className=\"animate-marquee\" style={{ animationDelay: '2s' }}>Hi</p></div> }");
    marquee["cssVars"] = json!({ "theme": { "animate-marquee": "marquee var(--duration) infinite linear" } });
    marquee["css"] = json!({ "@keyframes marquee": { "from": { "transform": "translateX(0)" }, "to": { "transform": "translateX(calc(-100% - var(--gap)))" } } });
    let animations = declared(marquee.clone(), "animation");
    let animation = &animations.first().expect("animation").1;
    assert!(animation.starts_with("marquee-") && animation.ends_with(" 12s infinite linear"), "{animation}");
    assert_eq!(declared(marquee.clone(), "animation-delay")[0].1, "2s");
    let steps: Vec<_> = declared(marquee, "transform").into_iter().map(|(_, v)| v).collect();
    assert_eq!(steps, ["translateX(calc(0% - 0px))", "translateX(calc(-100% - 16px))"], "both ends have one shape, so they mix");

    // Base UI opens and closes with a transition from looks it gives for a moment.
    let fade = part("fade", "import { Popover } from '@base-ui/react/popover'\nexport function Fade() { return <Popover.Root><Popover.Trigger>Go</Popover.Trigger><Popover.Portal><Popover.Positioner><Popover.Popup className=\"transition-all duration-300 data-starting-style:opacity-0 data-ending-style:scale-90\">Hi</Popover.Popup></Popover.Positioner></Popover.Portal></Popover.Root> }");
    let animations = declared(fade, "animation");
    assert!(animations.iter().any(|(s, v)| !s.contains("data-state") && v.starts_with("open-") && v.contains(" 300ms ")), "{animations:?}");
    assert!(animations.iter().any(|(s, v)| s.ends_with("[data-state=\"closed\"]") && v.starts_with("close-")), "{animations:?}");

    // The motion package's props, staggered through named looks.
    let list = part("list", "import { motion } from 'motion/react'\nconst item = { hidden: { opacity: 0, y: 20 }, show: { opacity: 1, y: 0, transition: { duration: 0.4, ease: 'easeOut' } } }\nexport function List() { return <motion.ul initial=\"hidden\" animate=\"show\" variants={{ hidden: {}, show: { transition: { staggerChildren: 0.1 } } }}><motion.li variants={item}>a</motion.li><motion.li variants={item} whileHover={{ scale: 1.1 }}>b</motion.li><motion.li animate={{ rotate: [0, 180, 360] }} transition={{ repeat: Infinity, duration: 2, ease: 'linear' }}>c</motion.li></motion.ul> }");
    let animations: Vec<_> = declared(list.clone(), "animation").into_iter().map(|(_, v)| v.split_once(' ').expect("timing").1.to_owned()).collect();
    assert_eq!(animations, ["0.4s ease-out 0s both", "0.4s ease-out 0.1s both", "2s linear 0s infinite both"]);
    let transforms = declared(list, "transform");
    assert!(transforms.iter().any(|(s, v)| s.ends_with(":hover") && v == "scale(1.1)"), "{transforms:?}");
    assert!(transforms.iter().any(|(s, v)| s == "50%" && v == "rotate(180deg)"), "{transforms:?}");
    assert!(transforms.iter().any(|(s, v)| s == "0%" && v == "translateY(20px)"), "{transforms:?}");
}

fn main() {
    if std::env::args().any(|a| a == engine::WORKER) {
        std::process::exit(engine::worker());
    }
    let checks: [(&str, fn()); 9] = [
        ("an_older_drawing_is_drawn_again", an_older_drawing_is_drawn_again),
        ("what_a_control_opens_is_kept", what_a_control_opens_is_kept),
        ("motion_comes_along", motion_comes_along),
        ("workers_agree", workers_agree),
        ("a_stuck_component_costs_only_itself", a_stuck_component_costs_only_itself),
        ("stop_adds_nothing", stop_adds_nothing),
        ("nothing_that_runs_gets_through", nothing_that_runs_gets_through),
        ("styles_settle_as_a_browser_would", styles_settle_as_a_browser_would),
        ("components_link_only_when_props_say_everything", components_link_only_when_props_say_everything),
    ];
    for (name, check) in checks {
        check();
        println!("test {name} ... ok");
    }
}
