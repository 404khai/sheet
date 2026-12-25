use super::*;

fn locals_of(source: &str) -> BTreeMap<String, String> {
    locals(source, "Badge").unwrap()
}

const APP: &str = include_str!("../fixtures/app.tsx");
const CONTROLS: &str = include_str!("../fixtures/window-controls.tsx");

fn element(child: &Child) -> &Element {
    let Child::Element(element) = child else {
        panic!("expected element, found {child:?}")
    };
    element
}

fn string(s: &str) -> Value {
    Value::Text(s.to_owned())
}

fn text(s: &str) -> Expr {
    Expr::Literal(string(s))
}

fn prop(s: &str) -> Expr {
    Expr::Prop(s.into())
}

#[test]
fn app_window_lowers_only_the_requested_function() {
    let app = parse(APP, "AppWindow").unwrap();
    assert_eq!(
        app.props
            .iter()
            .map(|p| (p.name.as_str(), p.kind.clone()))
            .collect::<Vec<_>>(),
        [
            ("platform", Kind::Auto),
            ("title", Kind::Text),
            (
                "columns",
                Kind::Options(vec![Value::Number(2.into()), Value::Number(3.into())])
            ),
            ("children", Kind::Slot),
        ]
    );
    let window = element(&app.body[0]);
    assert_eq!(window.tag, "div");
    assert_eq!(window.attrs["className"], text("window"));
    assert_eq!(window.attrs["data-os"], prop("platform"));
    let bar = element(&window.children[0]);
    let controls = element(&bar.children[0]);
    assert_eq!(controls.tag, "WindowControls");
    assert_eq!(controls.attrs["platform"], prop("platform"));
    assert_eq!(
        &APP[controls.location.range.clone()],
        "<WindowControls platform={platform} />"
    );
    assert_eq!(
        element(&bar.children[1]).children,
        [Child::Text(prop("title"))]
    );
    let body = element(&window.children[1]);
    assert_eq!(body.attrs["data-columns"], prop("columns"));
    assert_eq!(
        body.children,
        [Child::Slot {
            name: "children".into(),
            fallback: vec![]
        }]
    );
    assert!(parse(APP, "Reveal").unwrap_err().contains("hooks"));
    assert!(parse(APP, "App").is_err());
}

#[test]
fn syntax_errors_are_scoped_to_the_selected_declaration() {
    let source = r#"
        const Broken = () => { const x = ; return <i/> }
        export function Tiny() { return <span>hello</span> }
    "#;
    let tiny = parse(source, "Tiny").unwrap();
    assert_eq!(
        element(&tiny.body[0]).children,
        [Child::Text(text("hello"))]
    );
    assert!(parse(source, "Broken").unwrap_err().contains("Invalid TSX"));
    assert!(function_range(source, "Broken").is_err());
    assert!(usage(source, "Broken", "i", None).is_err());
}

#[test]
fn window_controls_preserves_early_returns_and_svg_casing() {
    let controls = parse(CONTROLS, "WindowControls").unwrap();
    let [Child::If { condition, yes, no }] = controls.body.as_slice() else {
        panic!()
    };
    let platform = |os| BTreeMap::from([("platform".into(), string(os))]);
    assert!(condition.eval(&platform("macOS")).truthy());
    assert!(!condition.eval(&platform("Windows")).truthy());
    assert_eq!(element(&yes[0]).attrs["className"], text("lights"));
    assert_eq!(element(&yes[0]).children.len(), 3);
    let [Child::If { condition, yes, no }] = no.as_slice() else {
        panic!()
    };
    assert!(condition.eval(&platform("Windows")).truthy());
    assert!(!condition.eval(&platform("Linux")).truthy());
    assert_eq!(element(&yes[0]).attrs["className"], text("win-controls"));
    assert_eq!(
        element(&element(&yes[0]).children[1]).attrs["viewBox"],
        text("0 0 12 12")
    );
    assert_eq!(element(&no[0]).attrs["className"], text("linux-controls"));
}

#[test]
fn local_types_derived_values_templates_styles_and_slots() {
    let source = r#"
        type Variant = 'tile' | 'row'
        export interface Props {
            variant?: Variant
            size?: number
            active?: boolean
            label: string
            icon?: React.ReactNode
            children?: ReactNode
        }
        export const Badge = ({
            variant = 'tile', size = 2, active = false, label, icon, children = <em>Empty</em>
        }: Props) => {
            const isTile = variant === 'tile'
            return <section id="sample" data-sheet-key="root"
                className={`badge ${active ? 'on' : 'off'} ${label ?? ''}`}
                style={{ backgroundColor: 'var(--surface)', '--myToken': 'var(--ink)', fontSize: size,
                    WebkitUserSelect: 'none', msTransition: `all ${size}ms`, opacity: isTile ? 1 : 0.5 } as React.CSSProperties}>
                {icon ?? <Icon size={size} />}
                {active && <b>Hello, {label}!</b>}
                {isTile ? <Tile key="stable" active label={label} /> : <Row />}
                {children}
            </section>
        }
    "#;
    let def = parse(source, "Badge").unwrap();
    assert_eq!(
        def.props[0].kind,
        Kind::Options(vec![string("tile"), string("row")])
    );
    assert_eq!(def.props[0].default, Some(string("tile")));
    assert_eq!(def.props[1].default, Some(Value::Number(2.into())));
    assert_eq!(def.props[2].default, Some(Value::Bool(false)));
    assert_eq!(def.props[4].kind, Kind::Slot);
    let root = element(&def.body[0]);
    assert_eq!(root.attrs["id"], text("sample"));
    assert_eq!(root.attrs["data-sheet-key"], text("root"));
    let props = BTreeMap::from([
        ("active".into(), Value::Bool(true)),
        ("variant".into(), string("tile")),
    ]);
    assert_eq!(root.attrs["className"].eval(&props), string("badge on "));
    assert_eq!(root.styles["background-color"], text("var(--surface)"));
    assert_eq!(root.styles["--myToken"], text("var(--ink)"));
    assert_eq!(root.styles["font-size"], prop("size"));
    assert_eq!(root.styles["-webkit-user-select"], text("none"));
    assert!(root.styles.contains_key("-ms-transition"));
    assert_eq!(root.styles["opacity"].eval(&props), Value::Number(1.into()));
    let [
        Child::Slot { name, fallback },
        Child::If { condition, yes, no },
        tile,
        children,
    ] = root.children.as_slice()
    else {
        panic!()
    };
    assert_eq!(name, "icon");
    assert_eq!(element(&fallback[0]).tag, "Icon");
    assert_eq!(condition, &prop("active"));
    assert_eq!(
        element(&yes[0]).children,
        [
            Child::Text(text("Hello, ")),
            Child::Text(prop("label")),
            Child::Text(text("!")),
        ]
    );
    assert!(no.is_empty());
    let Child::If { condition, yes, no } = tile else {
        panic!()
    };
    assert!(condition.eval(&props).truthy());
    assert_eq!(element(&yes[0]).attrs["key"], text("stable"));
    assert_eq!(
        element(&yes[0]).attrs["active"],
        Expr::Literal(Value::Bool(true))
    );
    assert_eq!(element(&no[0]).tag, "Row");
    let Child::Slot { name, fallback } = children else {
        panic!()
    };
    assert_eq!(name, "children");
    assert_eq!(element(&fallback[0]).children, [Child::Text(text("Empty"))]);
}

#[test]
fn fragments_whitespace_entities_and_else_if() {
    let def = parse(
        r#"
        type Props = { title?: string | null; visible?: boolean }
        function Example({title = 'It\'s ready', visible = true}: Props) {
            if (!visible) return null
            else if (title !== 'off') return <>
                <b aria-label="a &amp; b">
                    First line
                    second &amp; last
                </b>
                {/* preserve an intentional space */}{' '}<br />
            </>
            else return <i />
        }
    "#,
        "Example",
    )
    .unwrap();
    assert_eq!(def.props[0].default, Some(string("It's ready")));
    let Child::If { yes, no, .. } = &def.body[0] else {
        panic!()
    };
    assert!(yes.is_empty());
    let Child::If { yes, no, .. } = &no[0] else {
        panic!()
    };
    let first = element(&yes[0]);
    assert_eq!(first.attrs["aria-label"], text("a & b"));
    assert_eq!(
        first.children,
        [Child::Text(text("First line second & last"))]
    );
    assert_eq!(yes[1], Child::Text(text(" ")));
    assert_eq!(element(&no[0]).tag, "i");
}

#[test]
fn function_and_usage_ranges_are_utf8_offsets_in_original_source() {
    let range = function_range(CONTROLS, "WindowControls").unwrap();
    assert!(CONTROLS[range.clone()].starts_with("function WindowControls("));
    assert!(CONTROLS[..range.start].ends_with("export "));
    assert!(CONTROLS[range].ends_with('}'));
    let window = usage(APP, "PlatformWindow", "AppWindow", None).unwrap();
    assert_eq!(
        &APP[window.attrs["title"].clone()],
        "title=\"Sheet — Pricing\""
    );
    assert_eq!(&APP[window.attrs["columns"].clone()], "columns={2}");
    assert!(APP[window.children.unwrap()].contains("<Layers step={BUILT} />"));
    assert_eq!(
        &APP[window.range.end - 12..window.range.end],
        "</AppWindow>"
    );
    let nested = usage(APP, "AppWindow", "WindowControls", None).unwrap();
    assert_eq!(&APP[nested.insert_at..nested.range.end], "/>");
    assert!(nested.children.is_none());
    assert_eq!(
        nested,
        parse(APP, "AppWindow")
            .unwrap()
            .body
            .first()
            .map(element)
            .map(|root| element(&element(&root.children[0]).children[0])
                .location
                .clone())
            .unwrap()
    );
}

#[test]
fn clipboard_selects_one_named_component_and_repeated_calls_cannot_be_linked() {
    assert_eq!(
        single_component_name("export default function Badge(){return <b/>}").unwrap(),
        "Badge"
    );
    assert_eq!(
        single_component_name("const util=()=>0; const Row=()=> <div/>").unwrap(),
        "Row"
    );
    assert!(single_component_name("const A=()=> <i/>; function B(){return <b/>}").is_err());
    assert!(single_component_name("const header='function Fake(){}';").is_err());
    let repeated = "function List(){return items.map(item => <Badge title={item.name}/>)}";
    assert!(
        usage(repeated, "List", "Badge", None)
            .unwrap_err()
            .contains("more than once")
    );
}

#[test]
fn usage_matches_only_one_literal_key_and_never_other_functions_or_strings() {
    let source = r#"
        const text = '<Card key="real" />'
        function Other() { return <Card key="real" /> }
        export default function Owner() {
            const [x] = useState('🍋')
            function Nested() {return <Card key="real" />}
            return <><Card key={3} /><Card key={'real'} title="a > b" enabled>{x}<i /></Card></>
        }"#;
    assert!(
        usage(source, "Owner", "Card", None)
            .unwrap_err()
            .contains("Ambiguous")
    );
    assert!(usage(source, "Owner", "Card", Some("other")).is_err());
    let card = usage(source, "Owner", "Card", Some("real")).unwrap();
    assert_eq!(
        &source[card.open_tag()],
        "<Card key={'real'} title=\"a > b\" enabled>"
    );
    assert_eq!(&source[card.attrs["enabled"].clone()], "enabled");
    assert_eq!(&source[card.attrs["key"].clone()], "key={'real'}");
    assert_eq!(&source[card.insert_at..card.insert_at + 1], ">");
    assert_eq!(&source[card.children.unwrap()], "{x}<i />");
    let single = usage(source, "Owner", "Card", Some("3")).unwrap();
    assert_eq!(&source[single.range.clone()], "<Card key={3} />");
    assert_eq!(single.open_tag(), single.range);
    for attrs in [
        "{...attrs}",
        "key={id}",
        "title='1' title='2'",
        "key='a' key='b'",
    ] {
        let source = format!("function Owner() {{ return <Card {attrs} /> }}");
        assert!(usage(&source, "Owner", "Card", None).is_err(), "{source}");
    }
}

#[test]
fn refuses_unsupported_or_unsafe_behavior_even_in_hidden_branches() {
    for body in [
        "const [open, setOpen] = useState(false); return <b />",
        "useEffect(() => f()); return <b />",
        "const value = external(); return <b />",
        "const value = 1 + 2; return <b>{value}</b>",
        "return <b>{items.map(item => <i/>)}</b>",
        "while (true) {} return null",
        "return <b>{true ? 1 : fetch('/hidden')}</b>",
        "return <b>{external}</b>",
        "return <b {...other}/>",
        "return <div style={{...external}}/>",
        "return <div style={{[key]: 1}}/>",
        "return <button onClick={() => f()}/>",
        "return <div dangerouslySetInnerHTML={{__html:'x'}}/>",
        "return <script src='evil'/>",
        "return <a href='java&#x73;cript:doBadThings()'/>",
        "return <Foo.Bar/>",
        "return <b>bad</em>",
        "return <div title={}/>",
    ] {
        let source = format!("function Bad() {{ {body} }}");
        let why = parse(&source, "Bad").expect_err(body);
        assert!(why.contains("1:"), "{body}: {why}");
    }
    assert!(parse("async function Bad(){return <i/>}", "Bad").is_err());
    assert!(parse("function A(){return <i/>} function A(){return <b/>}", "A").is_err());
}

#[test]
fn rejects_excessive_input_depth_alias_cycles_and_expansion() {
    let oversized = " ".repeat(1024 * 1024 + 1);
    assert!(parse(&oversized, "C").unwrap_err().contains("1 MiB"));
    let nested = format!(
        "function C() {{return {}<b/>{}}}",
        "<a>".repeat(100),
        "</a>".repeat(100)
    );
    assert!(parse(&nested, "C").unwrap_err().contains("nesting"));
    let recursive = "type P = P; function C({a}: P) {return <b/>}";
    assert!(parse(recursive, "C").is_err());
    let mut source = String::from("function C({x0}) {");
    for index in 1..32 {
        source.push_str(&format!(
            "const x{index} = `${{x{0}}}${{x{0}}}`;",
            index - 1
        ));
    }
    source.push_str("return <b>{x31}</b>}");
    assert!(parse(&source, "C").unwrap_err().contains("Expanded"));
}

#[test]
fn stored_expressions_are_data_and_print_as_safe_jsx() {
    let malicious = "`; ${run()} ' \" \\ \n } </b>";
    let expr = Expr::Concat(vec![
        text(malicious),
        Expr::Coalesce(Box::new(prop("label")), Box::new(text("default"))),
        Expr::If(
            Box::new(prop("yes")),
            Box::new(text("+")),
            Box::new(text("-")),
        ),
    ]);
    let json = serde_json::to_string(&expr).unwrap();
    assert_eq!(serde_json::from_str::<Expr>(&json).unwrap(), expr);
    let source = format!(
        "function C({{label, yes}}){{return <b>{{{}}}</b>}}",
        expr.jsx()
    );
    let def = parse(&source, "C").unwrap();
    let [Child::Text(actual)] = element(&def.body[0]).children.as_slice() else {
        panic!()
    };
    assert_eq!(
        actual.eval(&BTreeMap::new()),
        string(&format!("{malicious}default-"))
    );
    assert_eq!(prop("x} onClick={execute()").jsx(), "null");
    assert_eq!(prop("class").jsx(), "null");
    assert_eq!(serde_json::to_string(&Value::Null).unwrap(), "null");
    assert_eq!(
        serde_json::from_str::<Value>("false").unwrap(),
        Value::Bool(false)
    );
    assert!(!Value::Number(0.into()).truthy());
    assert!(!Value::Null.truthy());
    assert!(string("false").truthy());
}

#[test]
fn parameters_target_the_destructuring_and_inline_object_without_a_colon() {
    let ranges = parameters(APP, "AppWindow").unwrap();
    assert_eq!(
        &APP[ranges.pattern],
        "{\n  platform,\n  title,\n  columns,\n  children,\n}"
    );
    let annotation = &APP[ranges.annotation.unwrap()];
    assert!(annotation.starts_with("{\n  platform: Platform"));
    assert!(annotation.ends_with("children: ReactNode\n}"));
    let untyped = "export const Chip = ({ size = 3 }) => <i />;";
    let ranges = parameters(untyped, "Chip").unwrap();
    assert_eq!(&untyped[ranges.pattern], "{ size = 3 }");
    assert_eq!(ranges.annotation, None);
    assert_eq!(
        &untyped[function_range(untyped, "Chip").unwrap()],
        &untyped["export ".len()..]
    );
    assert!(parameters("function Chip(){return <i/>}", "Chip").is_err());
    assert!(parameters("function Chip({size}: Props){return <i/>}", "Chip").is_err());
}

#[test]
fn usage_distinguishes_literals_and_dynamic_values() {
    let source = r#"
        function Owner({label}) {
            const [enabled] = useState(false)
            return <Card name="one &amp; two" checked no={false} count={-2} color={'blue'}
                         code={`ABC`} empty={null} plain={undefined}
                         label={label} active={enabled} hint={fn()} />
        }
    "#;
    let found = usage(source, "Owner", "Card", None).unwrap();
    assert_eq!(
        found.literals,
        BTreeMap::from([
            ("name".into(), string("one & two")),
            ("checked".into(), Value::Bool(true)),
            ("no".into(), Value::Bool(false)),
            ("count".into(), Value::Number((-2).into())),
            ("color".into(), string("blue")),
            ("code".into(), string("ABC")),
            ("empty".into(), Value::Null),
            ("plain".into(), Value::Null),
        ])
    );
    assert_eq!(found.attrs.len(), found.literals.len() + 3);
    for name in ["label", "active", "hint"] {
        assert!(found.attrs.contains_key(name));
        assert!(!found.literals.contains_key(name));
    }
    let escaped = r#"function Owner() { return <Card title="a" t\u0069tle="b" /> }"#;
    assert!(
        usage(escaped, "Owner", "Card", None)
            .unwrap_err()
            .contains("unescaped")
    );
    let duplicate = r#"function Owner() { return <Card children={x}>other</Card> }"#;
    assert!(
        usage(duplicate, "Owner", "Card", None)
            .unwrap_err()
            .contains("children")
    );
    let dynamic = r#"function Owner() { return <><Card key="a"/><Card key={dynamic}/></> }"#;
    assert!(
        usage(dynamic, "Owner", "Card", Some("a"))
            .unwrap_err()
            .contains("Dynamic")
    );
}

#[test]
fn undefined_clears_conditional_styles_and_decimal_literals_are_numeric() {
    let source = r#"function C({tile = false}) {
        return <div style={{padding: tile ? '5px' : undefined, opacity: .5, margin: - 4}} />
    }"#;
    let def = parse(source, "C").unwrap();
    let root = element(&def.body[0]);
    let empty = BTreeMap::new();
    assert_eq!(root.styles["padding"].eval(&empty), Value::Null);
    assert_eq!(
        root.styles["padding"].eval(&BTreeMap::from([("tile".into(), Value::Bool(true))])),
        string("5px")
    );
    assert_eq!(root.styles["opacity"].jsx(), "0.5");
    assert_eq!(root.styles["margin"].jsx(), "-4");
    assert!(root.styles["padding"].jsx().contains("null"));
    assert!(
        parse(
            "function A({url = 'javascript:bad()'}){return <a href={url}/>}",
            "A"
        )
        .is_err()
    );
}

#[test]
fn quoted_aria_and_data_props_are_renamed_to_local_names() {
    let source = r#"
        type BadgeProps = { children?: ReactNode; className?: string; 'aria-label'?: string; "data-state"?: "on" | "off" }
        export function Badge({ children, className, 'aria-label': ariaLabel, "data-state": state = "off", title: heading }: BadgeProps) {
            return <span className={className} aria-label={ariaLabel} data-state={state} title={heading}>{children}</span>
        }
    "#;
    let badge = parse(source, "Badge").unwrap();
    assert_eq!(
        badge.props.iter().map(|p| (p.name.as_str(), p.kind.clone(), p.default.clone())).collect::<Vec<_>>(),
        [
            ("children", Kind::Slot, None),
            ("className", Kind::Text, None),
            ("aria-label", Kind::Text, None),
            ("data-state", Kind::Options(vec![string("on"), string("off")]), Some(string("off"))),
            ("title", Kind::Auto, None),
        ]
    );
    let span = element(&badge.body[0]);
    assert_eq!(span.attrs["aria-label"], prop("aria-label"));
    assert_eq!(span.attrs["data-state"], prop("data-state"));
    assert_eq!(span.attrs["title"], prop("title"));
    assert_eq!(prop("aria-label").jsx(), "ariaLabel");
    assert_eq!(prop("data-x} onClick={run()").jsx(), "null");
    let locals = [("aria-label".to_owned(), "label".to_owned())].into();
    assert_eq!(prop("aria-label").jsx_with(&locals), "label");
    assert_eq!(locals_of(source)["aria-label"], "ariaLabel");
    assert_eq!(locals_of(source)["title"], "heading");
    assert_eq!(locals_of(source)["className"], "className");
    let quoted = r#"export function Row({ tone: t = 'list' }: { 'tone'?: 'list' | 'row' }) { return <i data-tone={t} /> }"#;
    let Ok(VariantParameter::Extend(at)) = variant_parameter(quoted, "Row", "tone", true) else { panic!("extend a quoted key") };
    assert_eq!(&quoted[at - 5..at], "'row'");
    let odd_keys = r#"export function Odd({ label }: { label?: string; 0?: string; ['x']?: string }) { return <i>{label}</i> }"#;
    assert_eq!(parse(odd_keys, "Odd").unwrap().props[0].kind, Kind::Text);
    for (code, message) in [
        ("({ 'aria-label': ariaLabel }) => <i aria-label={aria}/>", "Unknown value aria"),
        ("({ 'on-click': onClick }) => <i/>", "aria-* or data-*"),
        ("({ 'aria-label': { a } }) => <i/>", "one local name"),
        ("({ title, 'aria-label': title }) => <i/>", "local name"),
        ("({ ...rest }) => <i/>", "rest props"),
    ] {
        let err = parse(&format!("export const Bad = {code}"), "Bad").unwrap_err();
        assert!(err.contains(message), "{code}: {err}");
    }
}

#[test]
fn effect_ui_preserves_string_conversion_class_values_and_builder_keys() {
    let source = r#"const Badge = (h: Html.H<M>, { flag = false, tone = "brand" }) =>
        h.span.key(7).class(tone ? tone : "fallback", flag && "active").children(String(flag))"#;
    let badge = parse(source, "Badge").unwrap();
    let root = element(&badge.body[0]);
    assert_eq!(root.attrs["key"], Expr::Literal(Value::Number(7.into())));
    let Child::Text(label) = &root.children[0] else { panic!("expected text") };
    for (flag, tone, classes) in [(false, "brand", "brand"), (true, "", "fallback active")] {
        let props = [("flag".into(), Value::Bool(flag)), ("tone".into(), string(tone))].into();
        assert_eq!(label.eval(&props), string(&flag.to_string()));
        assert_eq!(root.attrs["class"].eval(&props), string(classes));
    }
    for invalid in ["true", "null", "tone"] {
        assert!(parse(&source.replace("key(7)", &format!("key({invalid})")), "Badge").is_err());
    }
}

#[test]
fn effect_ui_usage_requires_unambiguous_props_and_ignores_unrelated_calls() {
    for props in [r#"label: "old", ...extra"#, r#"label: "old", "label": "new""#, "label, label", "[field]: 1"] {
        let code = format!("const Page = (ui: Html.H<M>) => Badge(ui, {{ {props} }})");
        assert!(usage(&code, "Page", "Badge", None).is_err(), "{props}");
    }
    let code = r#"function Page(h) {
        Badge(data, options);
        Badge(h, options);
        Badge(data, { key: "live" });
        return <Badge key="live" label="Old" />;
    }"#;
    let found = usage(code, "Page", "Badge", Some("live")).unwrap();
    assert_eq!(found.literals["label"], string("Old"));
    assert_eq!(found.effect_helper, None);
}

#[test]
fn effect_ui_pure_views_and_html_components_lower_and_enforce_safety() {
    let source = r#"
import type { View } from "effect/ui";
import { Html } from "effect/ui/html";

export type CardProps<M> = {
  readonly tone?: "brand" | "ink";
  readonly title?: string;
  readonly showIcon?: boolean;
  readonly children?: View.Input<M>;
};

export const Badge = <M>(h: Html.H<M>, { label = "New" }: { readonly label?: string } = {}) =>
  h.span.class("badge").children(label);

export const Card = <M>(
  h: Html.H<M>,
  { tone = "ink", title = "Card", showIcon = true, children }: CardProps<M> = {},
) =>
  h.article
    .id("main-card")
    .class(Html.classNames("card", tone === "brand" && "card-brand"))
    .attr("data-tone", tone)
    .style({ backgroundColor: tone === "brand" ? "var(--brand)" : "var(--ink)", "--pad": "12px" })
    .children(
      h.header(
        showIcon ? h.svg.attrs({ viewBox: "0 0 16 16" }).children(h.svgText.children("i")) : null,
        h.h2.children(title),
        Badge(h, { label: "Live" }),
      ),
      children ?? h.p.children("Empty"),
    );
"#;
    let card = parse(source, "Card").expect("parse Effect UI pure view");
    assert_eq!(card.props.len(), 4);
    assert_eq!(card.props[0].kind, Kind::Options(vec![Value::Text("brand".into()), Value::Text("ink".into())]));
    assert_eq!(card.props[1].kind, Kind::Text);
    assert_eq!(card.props[2].kind, Kind::Bool);
    assert_eq!(card.props[3].kind, Kind::Slot);

    let root = element(&card.body[0]);
    assert_eq!(root.tag, "article");
    assert_eq!(root.attrs["id"], Expr::Literal(Value::Text("main-card".into())));
    assert_eq!(root.attrs["data-tone"], prop("tone"));
    assert_eq!(root.styles["--pad"], Expr::Literal(Value::Text("12px".into())));
    assert!(root.styles.contains_key("background-color"));

    let header = element(&root.children[0]);
    assert_eq!(header.tag, "header");
    let Child::If { yes, .. } = &header.children[0] else { panic!("conditional icon") };
    let svg = element(&yes[0]);
    assert_eq!(svg.tag, "svg");
    assert_eq!(svg.attrs["viewBox"], Expr::Literal(Value::Text("0 0 16 16".into())));
    assert_eq!(element(&svg.children[0]).tag, "text");

    let badge_call = element(&header.children[2]);
    assert_eq!(badge_call.tag, "Badge");
    assert_eq!(badge_call.attrs["label"], Expr::Literal(Value::Text("Live".into())));

    assert!(matches!(&root.children[1], Child::Slot { name, fallback } if name == "children" && fallback.len() == 1));

    // usage() locates nested Effect UI component calls.
    let found = usage(source, "Card", "Badge", None).expect("locate Badge(h, ...)");
    assert_eq!(found.literals["label"], Value::Text("Live".into()));

    // Html.component(...).make({ view: ... }) is supported too.
    let comp = r#"
import { Schema } from "effect";
import { Html } from "effect/ui/html";
export const Banner = Html.component({
  name: "Banner",
  model: Schema.Null,
  message: Schema.Never,
}).make({
  init: () => null,
  update: ($) => $.model,
  view: (h, _model, { heading = "Hello" }: { readonly heading?: string }) =>
    h.section.class("banner").children(h.h1(heading)),
});
"#;
    assert_eq!(single_component_name(comp).unwrap(), "Banner");
    let banner = parse(comp, "Banner").expect("parse Html.component");
    assert_eq!(banner.props.len(), 1);
    assert_eq!(banner.props[0].name, "heading");
    assert_eq!(element(&banner.body[0]).tag, "section");

    // Interactive/unsafe Effect UI methods and URLs are refused.
    for bad in [
        r#"export const Bad = <M>(h: Html.H<M>) => h.button.on("click", "x").children("Go");"#,
        r#"export const Bad = <M>(h: Html.H<M>) => h.div.onMount(x);"#,
        r#"export const Bad = <M>(h: Html.H<M>) => h.a.attr("href", "javascript:alert(1)").children("x");"#,
        r#"export const Bad = <M>(h: Html.H<M>) => h.el("script").children("alert(1)");"#,
        r#"export const Bad = <M>(h: Html.H<M>) => Badge(h, { href: "javascript:alert(1)" });"#,
        r#"export const Bad = (h: string) => <span>{h}</span>;"#,
    ] {
        assert!(parse(bad, "Bad").is_err(), "expected error for: {bad}");
    }

    // Html.classNames with a falsy conditional never evaluates to "false".
    let ink: BTreeMap<String, Value> = [("tone".into(), Value::Text("ink".into()))].into();
    let brand: BTreeMap<String, Value> = [("tone".into(), Value::Text("brand".into()))].into();
    assert_eq!(root.attrs["class"].eval(&ink), Value::Text("card".into()));
    assert_eq!(root.attrs["class"].eval(&brand), Value::Text("card card-brand".into()));

    // exactOptionalPropertyTypes `| undefined` unions parse cleanly.
    let exact = r#"
export type ExactProps<M> = {
  readonly tone?: "brand" | "ink" | undefined;
  readonly label?: string | undefined;
  readonly children?: View.Input<M> | undefined;
};
export const Exact = <M>(h: Html.H<M>, { tone = "ink", label = "Hi", children }: ExactProps<M> = {}) =>
  h.span.attr("data-tone", tone).children(label, children);
"#;
    let parsed_exact = parse(exact, "Exact").expect("parse exactOptionalPropertyTypes");
    assert_eq!(parsed_exact.props[0].kind, Kind::Options(vec![Value::Text("brand".into()), Value::Text("ink".into())]));
    assert_eq!(parsed_exact.props[1].kind, Kind::Text);
    assert_eq!(parsed_exact.props[2].kind, Kind::Slot);

    // 0-prop Effect UI component refuses inline variant_parameter insertion before `h`.
    let zero_prop = r#"export const Dot = <M>(h: Html.H<M>) => h.span.children("•");"#;
    assert!(variant_parameter(zero_prop, "Dot", "variant", false).is_err());
}
