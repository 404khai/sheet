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
    let shown = |code: &str| Value::from(draw(&[], code)).to_string().contains("Hidden");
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

fn main() {
    if std::env::args().any(|a| a == engine::WORKER) {
        std::process::exit(engine::worker());
    }
    let checks: [(&str, fn()); 6] = [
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
