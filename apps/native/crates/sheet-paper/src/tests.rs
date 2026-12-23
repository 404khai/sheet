use serde_json::json;

use super::*;

const PHONE: &str = include_str!("../fixtures/phone.html");
const SAMPLE: &str = include_str!("../fixtures/sample.html");
const COMPONENTS: &str = include_str!("../fixtures/components.html");

fn import(html: &str) -> PaperImport {
    from_clipboard(html, &BTreeMap::new(), None).expect("Paper layers")
}

#[track_caller]
fn has(html: &str, part: &str) {
    assert!(html.contains(part), "missing {part}\n{}", html.chars().take(4000).collect::<String>());
}

#[test]
fn copied_artboard_keeps_names_text_tokens_and_graphics() {
    let PaperImport { html, warnings, .. } = import(PHONE);
    assert!(warnings.is_empty(), "{warnings:?}");
    has(&html, "--ink:#161917;");
    has(&html, "--accent:#1f6b4a;");
    has(&html, "data-name=\"Next batch\"");
    has(&html, "background-color:var(--panel)");
    has(&html, ">Kochere, Ethiopia</span>");
    has(&html, "border-top:1px solid var(--line)");
    has(&html, "preserveAspectRatio=\"none\"");
    has(&html, "fill=\"none\" stroke=\"var(--muted)\" stroke-width=\"1\" stroke-dasharray=\"3 4\"");
    // The canvas position stays behind, and a fixed row keeps its height.
    assert!(!html.contains("680px"));
    has(&html, "gap:16px;height:56px;border-top:1px solid var(--line);flex-shrink:0");
}

#[test]
fn fills_effects_rich_text_and_components_match_papers_own_export() {
    let PaperImport { html, warnings, pictures } = import(SAMPLE);
    has(&html, "linear-gradient(135deg in oklab,#1f6b4a 0%,#c9d0cb 100%)");
    has(&html, "radial-gradient(circle farthest-corner at 30% 30% in oklab,#ffffff 0%,#1f6b4a 100%)");
    has(&html, "conic-gradient(from 45deg at 50% 50% in oklab,");
    has(&html, "background-color:var(--panel);background-image:linear-gradient(90deg in oklab,#b3261e80 0%,#b3261e00 100%)");
    has(&html, "background-color:color-mix(in oklab, var(--accent) 40%, transparent)");
    has(&html, "box-shadow:inset 0px 1px 0px 0px #ffffff,0px 8px 24px 0px #00000033");
    has(&html, "border:2px dashed var(--bad)");
    has(&html, "filter:blur(2px)");
    has(&html, "src=\"https://app.paper.design/file-assets/01SAMPLEFILE00000000000000/01SAMPLEIMAGE0000000000000.png\"");
    has(&html, "Two <span style=\"font-weight:700;color:#b3261e\">bold &amp; red</span> words<br>and a &lt;second&gt; line</p>");
    has(&html, "data-name=\"SampleButton\"");
    has(&html, ">Start roast</span>");
    has(&html, ">Stop</span><span");
    has(&html, ">now</span></div>");
    let hidden = html.split("data-name=\"Hidden\"").nth(1).expect("hidden layer");
    assert!(hidden[..hidden.find('>').expect("tag")].contains("display:none"));
    assert!(warnings.iter().any(|w| w.contains("components came over as plain layers")), "{warnings:?}");
    assert_eq!(pictures, ["https://app.paper.design/file-assets/01SAMPLEFILE00000000000000/01SAMPLEIMAGE0000000000000.png"]);
}

#[test]
fn tokens_reuse_equal_variables_and_rename_different_ones() {
    let design = BTreeMap::from([("ink".to_owned(), "#161917".to_owned()), ("accent".to_owned(), "red".to_owned())]);
    for (fixture, accent) in [(PHONE, "stroke=\"var(--accent-2)\""), (SAMPLE, "background-color:var(--accent-2)")] {
        let html = from_clipboard(fixture, &design, None).expect("layers").html;
        assert!(!html.contains("--ink:") && !html.contains("--accent:"), "{html}");
        has(&html, "--accent-2:#1f6b4a;");
        has(&html, "var(--ink)");
        has(&html, accent);
        assert!(!html.contains("var(--accent)"), "{html}");
    }
}

#[test]
fn several_layers_keep_their_arrangement() {
    let clip = format!("{OPEN}{}{CLOSE}", r#"{"topLevelNodeIds":["a","b"],"positions":{"a":[100,50],"b":[340,20]},"parentToChildrenIndex":{},"nodes":{
        "a":{"component":"Rectangle","label":"A","styles":{"width":200,"left":"100px"}},"b":{"component":"Rectangle","label":"B","styles":{"width":80}}}}"#);
    let html = from_clipboard(&clip, &BTreeMap::new(), Some((10.0, 0.0))).expect("layers").html;
    has(&html, "width:200px;position:absolute;left:10px;top:30px");
    has(&html, "width:80px;position:absolute;left:250px;top:0px");
    assert!(!from_clipboard(&clip, &BTreeMap::new(), None).expect("layers").html.contains("absolute"));
}

#[test]
fn layers_brought_into_paper_from_a_website_keep_their_layout() {
    let clip = format!("{OPEN}{}{CLOSE}", r#"{"topLevelNodeIds":["page"],"fileId":"F1","images":{"P1":{"extension":"jpg"},"P2":{"extension":"svg"}},
        "parentToChildrenIndex":{"page":["card","note","logo","list"],"card":["photo","badge","mask"],"logo":["mark"],"list":["l1","l2","l3","l4","l5"]},"nodes":{
        "page":{"component":"Frame","styles":{"width":"100%"}},
        "card":{"component":"Frame","label":"Card","styles":{"display":"*","height":"0px","paddingBottom":"100%"}},
        "photo":{"component":"Rectangle","label":"Photo","styles":{"top":"0px","height":"100%"},"styleMeta":{"fill":[{"type":"image","imageId":"P1","sizeX":"100%"}]}},
        "badge":{"component":"Rectangle","label":"Badge","styles":{"position":"relative","borderRadius":"calc(infinity * 1px)"},"styleMeta":{"fill":[{"type":"image","imageId":"P2","sizeX":"contain"}]}},
        "mask":{"component":"Rectangle","label":"Mask","styles":{},"styleMeta":{"filter":[{"type":"blur","value":"1px"}],"outerShadowType":"filter","outerShadow":[
            {"offsetX":"0px","offsetY":"1px","blur":"6px","spread":"0px","color":{"mode":"hex","value":{"mode":"oklch","l":0,"c":0,"h":0,"alpha":1}}},
            {"offsetX":"0px","offsetY":"0px","blur":"2px","spread":"0px","color":{"mode":"hex","value":{"mode":"oklch","l":0,"c":0,"h":0,"alpha":1}}}]}},
        "note":{"component":"Text","label":"Note","styles":{},"b":{"0":["a",["One line"]]},"styleMeta":{"lineClamp":1,"outerShadowType":"filter","outerShadow":[
            {"offsetX":"0px","offsetY":"1px","blur":"6px","spread":"0px","color":{"mode":"hex","value":{"mode":"oklch","l":0,"c":0,"h":0,"alpha":1}}},
            {"offsetX":"0px","offsetY":"0px","blur":"2px","spread":"0px","color":{"mode":"hex","value":{"mode":"oklch","l":0,"c":0,"h":0,"alpha":1}}}]}},
        "logo":{"component":"SVG","label":"Logo","props":{"viewBox":"0 0 8 8"},"styles":{"width":"8px","zIndex":1}},
        "mark":{"component":"SVGVisualElement","tag":"path","props":{"d":"M0 0h8v8z"},"styles":{}},
        "list":{"component":"Frame","label":"List","styles":{"columnCount":2}},
        "l1":{"component":"Frame","styles":{}},"l2":{"component":"Frame","styles":{}},"l3":{"component":"Frame","styles":{}},"l4":{"component":"Frame","styles":{}},"l5":{"component":"Frame","styles":{}}}}"#);
    let PaperImport { html, warnings, .. } = import(&clip);
    let layer = |name: &str| {
        let rest = html.split(&format!("data-name=\"{name}\"")).nth(1).expect("layer");
        &rest[..rest.find('>').expect("tag")]
    };
    // `display: *` places the children absolutely, unless one says otherwise.
    assert!(!html.contains("display:*"), "{html}");
    has(layer("Card"), "position:relative");
    has(layer("Photo"), "position:absolute");
    has(layer("Photo"), "background-size:100% 100%");
    has(layer("Badge"), "position:relative");
    has(layer("Badge"), "background-size:contain");
    has(layer("Badge"), "border-radius:9999px");
    has(layer("Logo"), "z-index:1;position:relative");
    has(layer("Note"), "-webkit-line-clamp:1;overflow:hidden");
    has(layer("Note"), "text-shadow:0px 0px 2px #000000,0px 1px 6px #000000");
    has(layer("Mask"), "filter:drop-shadow(0px 0px 2px #000000) drop-shadow(0px 1px 6px #000000) blur(1px)");
    assert!(!layer("Note").contains("box-shadow"));
    // A graphic without a tag is still a graphic.
    has(&html, "<svg data-name=\"Logo\" viewBox=\"0 0 8 8\"");
    has(&html, "</path></svg>");
    has(layer("List"), "display:grid;grid-auto-flow:column;grid-template-columns:repeat(2, minmax(0, 1fr));grid-template-rows:repeat(3, auto);column-gap:1em");
    assert!(warnings.iter().any(|w| w.contains("as a grid")), "{warnings:?}");
}

#[test]
fn midpoints_spaces_and_colored_picture_layers_survive() {
    let clip = format!("{OPEN}{}{CLOSE}", r#"{"topLevelNodeIds":["a","b"],"parentToChildrenIndex":{},"nodes":{
        "a":{"component":"Rectangle","tag":"img","styles":{"width":80},"styleMeta":{"fill":[{"type":"gradient","shape":"linear","angle":90,"interpolation":"oklch","stops":[
            {"position":0.2,"midpoint":0.25,"color":{"mode":"hex","value":{"mode":"oklch","l":0,"c":0,"h":0}}},
            {"position":1,"midpoint":0.5,"color":{"mode":"hex","value":{"mode":"oklch","l":1,"c":0,"h":0}}}]}]}},
        "b":{"component":"Text","tag":"pre","styles":{"whiteSpace":"pre"},"b":{"0":["a",["  if a  b"]],"1":["b",["x ",[" y",{}]]]}}}}"#);
    let PaperImport { html, warnings, .. } = import(&clip);
    has(&html, "<div style=");
    has(&html, "linear-gradient(90deg in oklch,#000000 20%,40%,#ffffff 100%)");
    has(&html, ">\u{a0}\u{a0}if a \u{a0}b<br>x <span>\u{a0}y</span></pre>");
    assert!(warnings.is_empty(), "{warnings:?}");
}

#[test]
fn moved_gradients_placed_pictures_and_layer_blends_survive() {
    let black = r#"{"mode":"hex","value":{"mode":"oklch","l":0,"c":0,"h":0}}"#;
    let stops = format!(r#"[{{"position":0,"midpoint":0.5,"color":{black}}},{{"position":1,"midpoint":0.5,"color":{black}}}]"#);
    let clip = format!("{OPEN}{}{CLOSE}", format!(r#"{{"topLevelNodeIds":["a","b","c"],"fileId":"F1","images":{{"P1":{{"extension":"jpg"}}}},"parentToChildrenIndex":{{}},"nodes":{{
        "a":{{"component":"Rectangle","label":"A","styles":{{}},"styleMeta":{{"fill":[
            {{"type":"image","imageId":"P1","sizeX":"40px","sizeY":"auto","positionX":"0%","positionY":"100%","repeat":"repeat"}},
            {{"type":"gradient","shape":"linear","angle":90,"length":0.5,"center":{{"x":0.5,"y":0.5}},"interpolation":"oklab","stops":{stops}}},
            {{"type":"gradient","shape":"radial","angle":0,"length":1.2,"crossAxisLength":0.6,"center":{{"x":0.5,"y":0.25}},"interpolation":"oklab","blendMode":"multiply","stops":{stops}}}]}}}},
        "b":{{"component":"Rectangle","tag":"img","label":"B","styles":{{}},"styleMeta":{{"fill":[{{"type":"image","imageId":"P1","positionX":"10px"}}]}}}},
        "c":{{"component":"Text","label":"C","styles":{{"fontSize":"30px"}},"b":{{"0":["a",["Hi"]]}},"styleMeta":{{
            "textStroke":{{"width":2,"color":{black}}},"outerShadow":[{{"offsetX":"0px","offsetY":"2px","blur":"4px","spread":"0px","color":{black}}}],
            "textDecoration":{{"isVisible":true,"line":"underline","thickness":"3px","underlineOffset":"4px","skipInk":"none","style":"wavy","color":null}},
            "fill":[{{"type":"gradient","shape":"linear","angle":45,"length":0.5,"center":{{"x":0.1,"y":0.1}},"interpolation":"oklab","stops":{stops}}}]}}}}}}}}"#));
    let html = import(&clip).html;
    has(&html, "radial-gradient(ellipse 30% 60% at 50% 75% in oklab,#000000 0%,#000000 100%),linear-gradient(90deg in oklab,#000000 25%,#000000 75%),url('");
    has(&html, "background-size:auto,auto,40px auto;background-position:50% 50%,50% 50%,0% 100%;background-repeat:no-repeat,no-repeat,repeat;background-blend-mode:multiply,normal,normal");
    has(&html, "<div data-name=\"B\"");
    has(&html, "background-size:cover;background-position:10px 50%");
    has(&html, "line-height:36px;background-image:linear-gradient(45deg in oklab,#000000 0%,#000000 100%);background-clip:text;color:transparent");
    has(&html, "-webkit-text-stroke:2px #000000;paint-order:normal;filter:drop-shadow(0px 2px 2px #000000)");
    has(&html, "text-decoration:underline 3px wavy;text-underline-offset:4px;text-decoration-skip-ink:none");
}

#[test]
fn every_kind_of_token_becomes_a_variable() {
    let clip = format!("{OPEN}{}{CLOSE}", r#"{"topLevelNodeIds":["a"],"parentToChildrenIndex":{},"tokens":{
        "t:1-0":{"name":"brand","type":"color","value":"t:2-0"},
        "t:2-0":{"name":"blue.500","type":"color","value":{"mode":"hex","value":{"mode":"oklch","l":0,"c":0,"h":0}}},
        "t:3-0":{"name":"faint","type":"opacity","value":0.4},
        "t:4-0":{"name":"wash","type":"color","value":{"type":"alpha","base":"t:1-0","alpha":"t:3-0"}},
        "t:5-0":{"name":"space","type":"spacing","value":12},"t:6-0":{"name":"bold","type":"fontWeight","value":700},
        "t:7-0":{"name":"tall","type":"lineHeight","value":1.5},"t:8-0":{"name":"face","type":"fontFamily","value":"Playfair Display"}},
        "nodes":{"a":{"component":"Text","styles":{"padding":"t:5-0 8px","opacity":"t:3-0","fontWeight":"t:6-0","lineHeight":"t:7-0","fontFamily":"t:8-0","width":"t:9-9"},
            "b":{"0":["a",["Hi"]]},"styleMeta":{"fill":[{"type":"solid","color":"t:4-0"}]}}}}"#);
    let PaperImport { html, warnings, .. } = import(&clip);
    has(&html, ":root{--brand:var(--blue-500);--blue-500:#000000;--faint:40%;--wash:color-mix(in oklab, var(--brand) var(--faint), transparent);--space:12px;--bold:700;--tall:150%;--face:'Playfair Display', system-ui;}");
    has(&html, "font-family:var(--face);font-weight:var(--bold);line-height:var(--tall);opacity:var(--faint);padding:var(--space) 8px;font-size:16px;color:var(--wash)");
    assert_eq!(warnings, ["A Paper value for `width` was left out."]);
}

#[test]
fn hostile_or_broken_clipboards_are_refused_or_escaped() {
    assert!(!is_clipboard("<p>Paper</p>"));
    for broken in ["{", "[]", r#"{"nodes":{},"topLevelNodeIds":[]}"#, r#"{"nodes":{},"topLevelNodeIds":["gone"]}"#] {
        let clip = format!("{OPEN}{broken}{CLOSE}");
        assert!(is_clipboard(&clip));
        assert_eq!(from_clipboard(&clip, &BTreeMap::new(), None).err().as_deref(), Some(UNREADABLE), "{broken}");
    }
    // A cycle ends, an active tag becomes a box, and values can't leave their attribute.
    let clip = format!("{OPEN}{}{CLOSE}", r#"{"topLevelNodeIds":["a"],"parentToChildrenIndex":{"a":["a","b"]},"nodes":{
        "a":{"component":"Frame","tag":"script","label":"\"><img onerror=x>","styles":{"color":"red;}</style>","width":"10px\" onload=\"x"}},
        "b":{"component":"Text","tag":"span","styles":{},"b":{"0":["O",["<script>x</script>"]]}}}}"#);
    let html = from_clipboard(&clip, &BTreeMap::new(), None).expect("layers").html;
    assert!(html.starts_with("<div") && !html.contains("<script") && !html.contains("<img") && !html.contains("\" onload") && !html.contains("red"), "{html}");
}

/// The opening tags and text of every layer called `name`.
fn layers<'h>(html: &'h str, name: &str) -> Vec<&'h str> {
    html.split(&format!("data-name=\"{name}\"")).skip(1).map(|rest| rest.split("</").next().unwrap_or(rest)).collect()
}

/// One instance of a component with this code.
fn instance(code: &str, declarations: &str, reference: &str) -> String {
    let code = Value::String(code.into());
    format!(r##"{OPEN}{{"topLevelNodeIds":["a"],"fileId":"F1","parentToChildrenIndex":{{}},"nodes":{{"a":{{"component":"Frame","label":"Instance","styles":{{}},"ref":{{"id":"C1","kind":1,{reference}}}}}}},
        "tokens":{{"t:1-0":{{"name":"accent","type":"color","value":{{"mode":"hex","value":{{"mode":"oklch","l":0,"c":0,"h":0}}}}}}}},
        "components":{{"C1":{{"name":"Probe","bindings":{{"tokens":{{"--accent":"t:1-0"}}}},"compiled":{{"imports":[{{"componentId":"ShaderMeshGradient"}}],"tokens":["--accent"],"propDeclarations":[{declarations}],"code":{code}}}}}}}}}{CLOSE}"##)
}

#[test]
fn component_code_draws_lists_slots_nested_and_recursive_components() {
    let PaperImport { html, warnings, .. } = import(COMPONENTS);
    assert_eq!(warnings, ["Paper components came over as plain layers."]);
    // Props, their defaults and what the code works out from them.
    let counts = layers(&html, "Count");
    has(counts[0], ">6 items");
    has(counts[1], ">14 items");
    has(layers(&html, "CoverageBadge")[2], "background:var(--live)");
    // A slot's own content, then layers placed into the same slots.
    has(&html, ">Default note</span>");
    has(&html, ">First note</p>");
    assert_eq!(html.matches(">Default note<").count(), 1);
    has(&html, ">Ethiopia</span>");
    has(&html, ">20 kg</span>");
    has(&html, ">Sum 30</span>");
    // A component drawing itself.
    for level in ["Root, level 4", "Branch, level 3", "Branch, level 2", "Branch, level 1"] {
        has(&html, level);
    }
    // Text gets its styles from the layers around it, a heading looks like any other text, and a
    // font without an italic stays upright.
    has(&html, "<h3 style=\"box-sizing:border-box;margin:0;font-size:14px;font-weight:400;color:#161917;font-family:'Geist', system-ui;line-height:20px\">Head</h3>");
    assert!(!html.contains("italic"), "{html}");
    has(&html, "<path d=\"M4 4h16v16H4z\" fill=\"#1F6B4A\" stroke-width=\"2\"></path>");
}

#[test]
fn edits_on_an_instance_land_on_the_layer_they_were_made_on() {
    let html = import(COMPONENTS).html;
    let dots = layers(&html, "Dot");
    has(dots[2], "height:8px;width:8px");
    has(dots[3], "border-radius:2px;height:16px;width:16px");
    has(layers(&html, "Label")[3], "font-weight:700;color:#0090ff\">Edited");
    // Inside a list, inside a component in that list, and on that component itself.
    has(&html, ">one</span>");
    has(&html, ">zwei</span>");
    assert!(!html.contains(">two<"));
    has(&html, ">Badge edited</span>");
    let badges = layers(&html, "CoverageBadge");
    has(badges[badges.len() - 1], "background-color:#ffe0e0");
    // The second of two that look the same in the code.
    has(&html, "display:inline-block;color:#0090ff\">y</b>");
    has(&html, "font-weight:bold;color:#161917;font-family:'Geist', system-ui;font-size:14px;line-height:20px;display:inline-block\">x</b>");
    has(&html, ">Changed <span style=\"font-weight:700;color:#e5484d\">rich</span> text</p>");
    has(&html, ">Loose, edited</span>");
    has(&html, ">Pressed</span></button>");
    has(layers(&html, "CoverageLists")[0], "background-color:#fafafa");
    has(layers(&html, "Mesh Gradient")[0], "width:120px");
}

#[test]
fn component_code_formats_numbers_and_dates_and_repeats_its_random_ones() {
    let code = r#"const n=(v,l,o)=>v.toLocaleString(l,o);exports.default=()=>$j('p',{$id:'a'},[
        n(1234567.891),n(0.256,'en-US',{style:'percent'}),n(1234.5,'en-US',{style:'currency',currency:'USD'}),n(1234.5,'de-DE',{style:'currency',currency:'EUR'}),n(1250,'en',{notation:'compact'}),
        new Date(2026,2,4).toLocaleDateString('en-US',{month:'short',day:'numeric',year:'numeric'}),new Date('2026-03-04T15:05:00').toLocaleTimeString('en-US',{hour:'numeric',minute:'2-digit'}),
        new Intl.DateTimeFormat('en-US',{dateStyle:'full'}).format(new Date(0)),Math.random()<1&&Math.random()!==Math.random()].join(' | '));"#;
    let clip = instance(code, "", r#""props":{}"#);
    let html = import(&clip).html;
    has(&html, "1,234,567.891 | 26% | $1,234.50 | 1.234,50\u{a0}€ | 1.3K | Mar 4, 2026 | 3:05\u{202f}PM | Thursday, January 1, 1970 | true");
    let random = instance("exports.default=()=>$j('p',{$id:'a'},Math.random(),' ',Date.now());", "", r#""props":{}"#);
    assert_eq!(import(&random).html, import(&random).html);
}

#[test]
fn values_a_component_cannot_use_leave_its_defaults() {
    let code = "exports.default=({label=$p('label','Start'),size=$p('size',4),icon})=>$j('div',{style:{padding:size},$id:'a'},label,icon===null?'none':'open');";
    let declarations = r#"{"type":"value","name":"label","control":{"type":"string"}},{"type":"value","name":"size","control":{"type":"number"}},{"type":"slot","name":"icon","multiple":false}"#;
    has(&import(&instance(code, declarations, r#""props":{"label":null,"size":"big","icon":null,"other":1}"#)).html, "padding:4px");
    has(&import(&instance(code, declarations, r#""props":{"label":null,"icon":null}"#)).html, ">Startnone</div>");
}

#[test]
fn component_code_that_fails_or_never_ends_keeps_the_layers_placed_in_it() {
    for code in [
        "exports.default=()=>{while(true){}}",
        "exports.default=()=>{for(;;)[1,2,3].map(()=>{for(;;){}})}",
        "exports.default=()=>$j('p',{$id:'a'},'x'.repeat(1e9))",
        "exports.default=()=>Array.from({length:1e9})",
        "const f=()=>f();exports.default=()=>f()",
        "exports.default=()=>{throw new Error('no')}",
        "exports.default=()=>$j('script',{$id:'a'},'x')",
        "exports.default=()=>$j($i[0],{$id:'a'},$j(exports.default,{$id:'b'}))",
        "syntax error",
    ] {
        let start = std::time::Instant::now();
        let PaperImport { html, warnings, .. } = import(&instance(code, "", r#""props":{}"#));
        assert!(html.contains("<div") && !html.contains("<script"), "{code}: {html}");
        if !code.contains("$i[0]") {
            assert!(warnings.iter().any(|w| w.contains("“Probe” component couldn't be drawn")), "{code}: {warnings:?}");
        }
        assert!(start.elapsed().as_secs() < 20, "{code}");
    }
}

#[test]
fn shaders_come_over_with_their_settings() {
    let black = r##"{"mode":"hex","value":{"mode":"oklch","l":0,"c":0,"h":0}}"##;
    let clip = format!("{OPEN}{}{CLOSE}", format!(r##"{{"topLevelNodeIds":["a","b","c"],"fileId":"F1","images":{{"P1":{{"extension":"png"}}}},"parentToChildrenIndex":{{}},
        "tokens":{{"t:1-0":{{"name":"accent","type":"color","value":{black}}}}},"nodes":{{
        "a":{{"component":"ShaderMetaBalls","label":"Blobs","styles":{{"width":"80px"}},"props":{{"speed":0.5,"margin":0.1}},
            "propMeta":{{"colors":[{{"color":"t:1-0","isVisible":true}},{{"color":{{"type":"alpha","base":"t:1-0","alpha":0.5}},"isVisible":true}},{{"color":{black},"isVisible":false}}],"colorBack":{{"color":{black},"isVisible":false}}}},
            "styleMeta":{{"fill":[{{"type":"solid","color":{black}}}]}}}},
        "b":{{"component":"ShaderFlutedGlass","styles":{{}},"props":{{"image":"P1"}}}},
        "c":{{"component":"ShaderStaticMeshGradient","styles":{{}}}}}}}}"##));
    let html = import(&clip).html.replace("&quot;", "'");
    has(&html, "data-name=\"Blobs\" data-shader=\"metaballs\"");
    has(&html, "'colorBack':'#00000000'");
    has(&html, "'colors':['#000000','#00000080']");
    has(&html, "'marginLeft':0.1");
    has(&html, "width:80px;background-color:#000000");
    has(&html, "data-name=\"Fluted Glass\" data-shader=\"fluted-glass\" data-shader-params=\"{'colorBack':'#00000000','image':'https://app.paper.design/file-assets/F1/P1.png'}\"");
    has(&html, "data-shader=\"static-mesh-gradient\" data-shader-params=\"{'rotation':270}\"");
}

#[test]
fn a_shader_in_a_component_reads_its_tokens() {
    let code = "exports.default=()=>$j('div',{$id:'a'},$j($i[0],{colors:['#ffffff',$t[0]],speed:0,style:{width:80,height:40},$id:'b'}),$j($i[0],{$id:'c'}));";
    let html = import(&instance(code, "", r#""props":{},"overrides":{"b":{"styles":{"height":"60px"},"props":{"speed":2}}}"#)).html.replace("&quot;", "'");
    has(&html, "data-name=\"Mesh Gradient\" data-shader=\"mesh-gradient\" data-shader-params=\"{'colors':['#ffffff','#000000'],'speed':2}\"");
    has(&html, "width:80px;height:60px");
}

#[test]
fn vectors_keep_their_gradients_clips_masks_and_text() {
    let part = |name: &str, attributes: &str, children: &str| format!(r#"{{"name":"{name}","type":"element","value":"","attributes":{{{attributes}}},"children":[{children}]}}"#);
    let defs = part("defs", "", &[
        part("linearGradient", r#""id":"g","gradientUnits":"userSpaceOnUse""#, &part("stop", r##""offset":"0","stop-color":"#E5484D","onclick":"x""##, "")),
        part("clipPath", r#""id":"c""#, &part("use", r##""href":"#g""##, "")),
        part("script", "", ""),
    ].join(","));
    let drawing = |id: &str| format!(r##""{id}":{{"component":"SVG","tag":"svg","styles":{{}},"props":{{"viewBox":"0 0 9 9"}},"svgNonRenderedElements":[{defs}]}},
        "{id}r":{{"component":"SVGVisualElement","tag":"rect","styles":{{}},"props":{{"clipPath":"url(#c)"}},"styleMeta":{{"svgFill":{{"type":"generic","value":"url(#g)"}}}}}},
        "{id}t":{{"component":"SVGVisualElement","tag":"text","styles":{{}},"props":{{"x":"2"}},"textValue":"a < b"}}"##);
    let clip = format!(r#"{OPEN}{{"topLevelNodeIds":["p","q"],"fileId":"F1","images":{{}},"tokens":{{}},"parentToChildrenIndex":{{"p":["pr","pt"],"q":["qr","qt"]}},"nodes":{{{},{}}}}}{CLOSE}"#, drawing("p"), drawing("q"));
    let PaperImport { html, warnings, .. } = import(&clip);
    assert!(warnings.is_empty(), "{warnings:?}");
    // Two drawings that call their parts the same don't share them.
    for own in ["v1-", "v2-"] {
        has(&html, &format!("<linearGradient gradientUnits=\"userSpaceOnUse\" id=\"{own}g\"><stop offset=\"0\" stop-color=\"#E5484D\"></stop></linearGradient>"));
        has(&html, &format!("<clipPath id=\"{own}c\"><use href=\"#{own}g\"></use></clipPath>"));
        has(&html, &format!("<rect clip-path=\"url(#{own}c)\" fill=\"url(#{own}g)\"></rect>"));
    }
    has(&html, ">a &lt; b</text>");
    assert!(!html.contains("script") && !html.contains("onclick"));
}

#[test]
fn shader_settings_counted_on_another_scale_are_converted() {
    let node = |id: &str, name: &str, props: &str| format!(r#""{id}":{{"component":"Shader{name}","styles":{{}},"props":{{{props}}}}}"#);
    let nodes = [node("a", "StaticMeshGradient", r#""mixing":0.69"#), node("b", "SimplexNoise", r#""softness":0.25"#), node("c", "Heatmap", "")].join(",");
    let clip = format!(r#"{OPEN}{{"topLevelNodeIds":["a","b","c"],"fileId":"F1","images":{{}},"tokens":{{}},"parentToChildrenIndex":{{}},"nodes":{{{nodes}}}}}{CLOSE}"#);
    let PaperImport { html, pictures, .. } = import(&clip);
    let html = html.replace("&quot;", "'");
    has(&html, "'mixing':0.933,");
    has(&html, "'softness':0.5}");
    assert_eq!(pictures, ["https://shaders.paper.design/images/logos/diamond.svg"]);
}

#[test]
fn damaged_clipboards_never_crash_or_escape_their_place() {
    const EVIL: &str = "\"><evil a='\" evil=\"1\" ;evil:1;}</style><evil>";
    fn size(v: &Value) -> usize {
        1 + match v { Value::Array(a) => a.iter().map(size).sum(), Value::Object(o) => o.values().map(size).sum(), _ => 0 }
    }
    fn nth(v: &mut Value, mut n: usize) -> &mut Value {
        if n == 0 {
            return v;
        }
        n -= 1;
        let inside: Vec<&mut Value> = match v { Value::Array(a) => a.iter_mut().collect(), Value::Object(o) => o.values_mut().collect(), _ => unreachable!() };
        for part in inside {
            let size = size(part);
            if n < size {
                return nth(part, n);
            }
            n -= size;
        }
        unreachable!()
    }
    let mut whole: Value = serde_json::from_str(payload(include_str!("../fixtures/sample.html")).expect("payload")).expect("json");
    let token = whole["tokens"].as_object().and_then(|t| t.keys().next()).cloned().expect("a token");
    let node = whole["topLevelNodeIds"][0].as_str().expect("a layer").to_owned();
    let hostile = [
        Value::Null, json!(""), json!(-1), json!(1e308), json!(EVIL), json!("Éé日本"), json!([]), json!({}), json!(true), json!("ShaderÉtoile"), json!(token), json!(node),
        json!({"type": "alpha", "base": token, "alpha": token}),
    ];
    whole["components"] = json!({});
    let mut random = 1u64;
    let mut pick = |below: usize| {
        random = random.wrapping_mul(0x5851_f42d_4c95_7f2d).wrapping_add(0x1405_7b7e_f767_814f);
        (random >> 33) as usize % below
    };
    let mut read = 0;
    for case in 0..600 {
        let mut damaged = whole.clone();
        for _ in 0..=case % 4 {
            let part = &mut damaged[["nodes", "tokens", "parentToChildrenIndex", "fonts", "images", "positions"][pick(6)]];
            let spot = pick(size(part));
            *nth(part, spot) = hostile[pick(hostile.len())].clone();
        }
        // A result or an error, but never a crash.
        if let Ok(import) = from_clipboard(&format!("{OPEN}{damaged}{CLOSE}"), &BTreeMap::new(), Some((0.0, 0.0))) {
            assert!(!import.html.contains("<evil") && !import.html.contains(" evil=\""), "case {case}: {}", import.html);
            read += 1;
        }
    }
    assert!(read > 300, "{read}");
}

#[test]
fn tokens_that_point_at_themselves_are_left_out() {
    let loops = r#""a":{"name":"a","type":"color","value":{"type":"alpha","base":"b","alpha":"a"}},"b":{"name":"b","type":"color","value":{"type":"alpha","base":"b","alpha":"b"}},
        "c":{"name":"c","type":"color","value":"d"},"d":{"name":"d","type":"color","value":"c"},"e":{"name":"e","type":"color","value":{"type":"alpha","base":"b","alpha":"b"}}"#;
    let clip = format!(r#"{OPEN}{{"topLevelNodeIds":["n"],"fileId":"F1","images":{{}},"tokens":{{{loops}}},"parentToChildrenIndex":{{}},"nodes":{{"n":{{"component":"Frame","styles":{{}}}}}}}}{CLOSE}"#);
    let start = std::time::Instant::now();
    assert_eq!(import(&clip).warnings.len(), 5);
    assert!(start.elapsed().as_secs() < 2);
}

#[test]
fn a_shader_name_stays_inside_its_attribute() {
    let clip = format!("{OPEN}{}{CLOSE}", r#"{"topLevelNodeIds":["a"],"parentToChildrenIndex":{},"nodes":{"a":{"component":"Shaderx\"><style>*{opacity:0}</style><div x=\"","styles":{}}}}"#);
    let html = import(&clip).html;
    assert!(!html.contains("<style>") && html.matches('<').count() == 2, "{html}");
}

#[test]
fn a_token_never_points_at_itself() {
    let black = r#"{"mode":"hex","value":{"mode":"oklch","l":0,"c":0,"h":0}}"#;
    let named = |tokens: &str| import(&format!(r#"{OPEN}{{"topLevelNodeIds":["n"],"parentToChildrenIndex":{{}},"tokens":{{{tokens}}},"nodes":{{"n":{{"component":"Frame","styles":{{}}}}}}}}{CLOSE}"#)).html;
    has(&named(&format!(r#""t:1-0":{{"name":"brand.red","type":"color","value":"t:2-0"}},"t:2-0":{{"name":"brand-red","type":"color","value":{black}}}"#)), ":root{--brand-red:#000000;}");
    // The same through another alias.
    has(&named(&format!(r#""t:1-0":{{"name":"a.b","type":"color","value":"t:2-0"}},"t:2-0":{{"name":"mid","type":"color","value":"t:3-0"}},"t:3-0":{{"name":"a-b","type":"color","value":{black}}}"#)), ":root{--a-b:#000000;--mid:var(--a-b);}");
}

#[test]
fn joined_text_is_bounded_and_reads_each_item_once() {
    for code in [
        "exports.default=()=>$j('p',{$id:'a'},Array(10000).fill('x'.repeat(1000000)).join('').length)",
        "exports.default=()=>$j('p',{$id:'a'},String(Array(10000).fill('x'.repeat(1000000))).length)",
        "exports.default=()=>$j('p',{$id:'a'},new Uint8Array(100000).join('x'.repeat(1000000)).length)",
    ] {
        let warnings = import(&instance(code, "", r#""props":{}"#)).warnings;
        assert!(warnings.iter().any(|w| w.contains("couldn't be drawn")), "{code}: {warnings:?}");
    }
    let code = "exports.default=()=>{let n=0;const o={toString(){n++;return 'o'}};const c=[1];c.push(c);\
        const s=[1,null,,o,[2,3]].join('-')+'|'+c+'|'+new Uint8Array([4,5]).join();return $j('p',{$id:'a'},s+'|'+n)}";
    has(&import(&instance(code, "", r#""props":{}"#)).html, ">1---o-2,3|1,|4,5|1</p>");
}

#[test]
fn drawings_in_components_and_separate_pastes_keep_their_own_definitions() {
    let code = "const d=(i,c)=>$j('svg',{$id:'s'+i,key:i,viewBox:'0 0 8 8'},$j('defs',{$id:'d'},$j('linearGradient',{$id:'l',id:'g'},$j('stop',{$id:'p',stopColor:c})),\
        $j('filter',{$id:'f',id:'b'},$j('feGaussianBlur',{$id:'e',stdDeviation:4}))),$j('rect',{$id:'r',fill:'url(#g)',style:{filter:'url(#b)'}}),$j('use',{$id:'u',xlinkHref:'#g'}));\
        exports.default=()=>$j('div',{$id:'a'},d(0,'#ff0000'),d(1,'#0000ff'))";
    let clip = instance(code, "", r#""props":{}"#);
    let html = import(&clip).html;
    for own in ["v1-", "v2-"] {
        has(&html, &format!("<linearGradient id=\"{own}g\">"));
        has(&html, &format!("fill=\"url(#{own}g)\" style=\"filter:url(#{own}b)\""));
        has(&html, &format!("<use xlink:href=\"#{own}g\">"));
    }
    has(&html, "stdDeviation=\"4\"");
    has(&from_clipboard_as(&clip, &BTreeMap::new(), None, "p7-").expect("layers").html, "url(#p7-v1-g)");
}

#[test]
fn text_inside_an_edited_layer_inherits_the_edit() {
    let code = "exports.default=()=>$j('div',{$id:'a',style:{fontSize:12,color:'#ff0000'}},$j('p',{$id:'b'},'One'),$j('p',{$id:'c',style:{fontSize:10}},'Two'))";
    let html = import(&instance(code, "", r#""props":{},"overrides":{"a":{"styles":{"fontSize":"24px"}}}"#)).html;
    let tag = |text: &str| { let end = html.find(&format!(">{text}<")).expect("text"); &html[html[..end].rfind('<').expect("tag")..end] };
    has(tag("One"), "font-size:24px");
    has(tag("One"), "color:#ff0000");
    has(tag("Two"), "font-size:10px");
}
