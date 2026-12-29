//! Generate ordinary TSX, with a named function and a StyleSheet per frame.
//! Only known component/prop names and typed numbers become syntax. All
//! authored text is quoted, even in JSX, URLs, layer names and route titles.

mod styles;
mod views;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use sheet_model::code::pascal;

use super::{MAX_CODE, model::{Design, Handler, Kind, Layer, Screen}};
use styles::color;

pub(super) struct Module {
    pub code: String,
    packages: BTreeSet<&'static str>,
}

impl Module {
    pub fn package(&self) -> Result<Vec<u8>, String> {
        let mut package: serde_json::Value = serde_json::from_str(include_str!("expo/package.json")).map_err(|e| e.to_string())?;
        if let Some(deps) = package["dependencies"].as_object_mut() {
            deps.retain(|name, _| matches!(name.as_str(), "expo" | "react" | "react-native") || self.packages.contains(name.as_str()));
        }
        serde_json::to_vec_pretty(&package).map_err(|e| e.to_string())
    }
}

fn quote(s: &str) -> String {
    serde_json::Value::String(s.into()).to_string()
        .replace('\u{2028}', "\\u2028").replace('\u{2029}', "\\u2029")
}

fn number(n: f32) -> String {
    if !n.is_finite() { return "0".into(); }
    let n = (f64::from(n) * 10000.).round() / 10000.;
    if n == 0. { "0".into() } else { n.to_string() }
}

#[derive(Default)]
struct Imports {
    react: BTreeSet<&'static str>,
    native: BTreeSet<&'static str>,
    packages: BTreeSet<&'static str>,
}

impl Imports {
    fn source(&self) -> String {
        let join = |names: &BTreeSet<&str>| names.iter().copied().collect::<Vec<_>>().join(", ");
        let packages = self.packages.iter().copied().collect::<Vec<_>>().join(" ");
        let mut out = format!("// Expo · React Native · exported from Sheet\n// npx expo install {packages}\n");
        out.push_str(&format!("import {{ {} }} from \"react\";\n", join(&self.react)));
        out.push_str(&format!("import {{ {} }} from \"react-native\";\n", join(&self.native)));
        out.push_str("import { SafeAreaProvider, useSafeAreaInsets } from \"react-native-safe-area-context\";\n");
        if self.packages.contains("@react-navigation/native") {
            let focus = if self.react.contains("useCallback") { ", useFocusEffect" } else { "" };
            out.push_str(&format!("import {{ NavigationContainer{focus} }} from \"@react-navigation/native\";\n"));
            out.push_str("import { createNativeStackNavigator, type NativeStackScreenProps } from \"@react-navigation/native-stack\";\n");
        }
        for (name, what) in [
            ("@react-native-community/slider", "Slider"),
            ("expo-linear-gradient", "{ LinearGradient }"),
            ("expo-blur", "{ BlurView }"),
            ("expo-glass-effect", "{ GlassView, isLiquidGlassAvailable }"),
        ] {
            if self.packages.contains(name) { out.push_str(&format!("import {what} from \"{name}\";\n")); }
        }
        out.push('\n');
        out
    }
}

fn names(design: &Design) -> Vec<String> {
    let mut taken = HashSet::new();
    design.screens.iter().map(|screen| {
        let mut base = pascal(&screen.name.chars().take(64).collect::<String>());
        if !base.ends_with("Screen") { base.push_str("Screen"); }
        let mut name = base.clone();
        let mut suffix = 2;
        while !taken.insert(name.clone()) {
            name = format!("{base}{suffix}");
            suffix += 1;
        }
        name
    }).collect()
}

/// Files in an Expo project are static Metro requires. A portable module
/// references each inlined image once at the end, after the editable JSX.
pub(super) fn generate(
    design: &Design, art: Option<&BTreeMap<String, Vec<u8>>>, warnings: &BTreeSet<&'static str>,
) -> Result<Module, String> {
    let names = names(design);
    let mut imports = Imports::default();
    imports.react.insert("useMemo");
    imports.native.extend(["ScrollView", "StyleSheet", "View", "useWindowDimensions"]);
    imports.packages.insert("react-native-safe-area-context");
    let mut body = String::new();
    let stack = names.len() > 1;
    if stack {
        imports.packages.extend(["@react-navigation/native", "@react-navigation/native-stack", "react-native-screens"]);
        body.push_str("type Routes = {\n");
        if design.chooser { body.push_str("  Screens: undefined;\n"); }
        for name in &names { body.push_str(&format!("  {name}: undefined;\n")); }
        body.push_str("};\nconst Stack = createNativeStackNavigator<Routes>();\n\n");
    }
    let mut navigator = String::new();
    if design.chooser {
        navigator.push_str("          <Stack.Screen name=\"Screens\" component={Screens} />\n");
        imports.native.extend(["Pressable", "Text"]);
    }
    for (i, screen) in design.screens.iter().enumerate() {
        let name = &names[i];
        let has_back = screen.scenes.iter().any(|scene| {
            scene.layers.iter().any(|l| l.press.back) || scene.timers.values().any(|timer| timer.back)
        });
        let header = (i != 0 || design.chooser) && !has_back;
        if stack {
            let presentation = match screen.presentation.as_str() {
                "sheet" => ", presentation: \"formSheet\"",
                "modal" => ", presentation: \"modal\"",
                _ => "",
            };
            navigator.push_str(&format!(
                "          <Stack.Screen name=\"{name}\" component={{{name}}}\n            options={{{{ title: {}, headerShown: {header}{presentation} }}}} />\n", quote(&screen.name)));
        }
        let mut writer = Writer::new(&mut imports, &names, art.is_some());
        body.push_str(&writer.screen(screen, name, header));
        if body.len() > MAX_CODE {
            return Err("The mobile code is too large. Export fewer screens at once.".into());
        }
    }
    if design.chooser {
        body.push_str("function Screens({ navigation }: NativeStackScreenProps<Routes, \"Screens\">) {\n  return (\n    <ScrollView contentContainerStyle={{ padding: 20, gap: 12 }}>\n");
        for (screen, name) in design.screens.iter().zip(&names) {
            body.push_str(&format!(
                "      <Pressable accessibilityRole=\"button\" onPress={{() => navigation.navigate(\"{name}\")}}\n        style={{{{ padding: 18, backgroundColor: \"#f0f0f4\", borderRadius: 16 }}}}>\n        <Text style={{{{ fontSize: 17, color: \"#202124\" }}}}>{{{}}}</Text>\n      </Pressable>\n", quote(&screen.name)));
        }
        body.push_str("    </ScrollView>\n  );\n}\n\n");
    }
    body.push_str("export default function App() {\n  return (\n    <SafeAreaProvider>\n");
    if stack {
        body.push_str("      <NavigationContainer>\n        <Stack.Navigator>\n");
        body.push_str(&navigator);
        body.push_str("        </Stack.Navigator>\n      </NavigationContainer>\n");
    } else {
        body.push_str(&format!("      <{} />\n", names[0]));
    }
    body.push_str("    </SafeAreaProvider>\n  );\n}\n");
    if let Some(art) = art.filter(|a| !a.is_empty()) {
        body.push_str("\nconst artwork = {\n");
        for (file, bytes) in art {
            let name = file.trim_start_matches("assets/");
            body.push_str(&format!("  {}: {{ uri: \"data:image/png;base64,{}\" }},\n", quote(name), sheet_db::b64::encode(bytes)));
        }
        body.push_str("};\n");
    }
    let mut code = imports.source();
    for warning in warnings { code.push_str(&format!("// {warning}\n")); }
    if !warnings.is_empty() { code.push('\n'); }
    code.push_str(&body);
    Ok(Module { code, packages: imports.packages })
}

struct Writer<'a> {
    imports: &'a mut Imports,
    routes: &'a [String],
    inline: bool,
    styles: String,
    // Preserve independent style keys for different layers. Share the same
    // key when a layer appears unchanged in several interaction states.
    keys: HashMap<(String, String), String>,
    states: BTreeMap<String, String>,
    radios: HashMap<String, String>,
}

impl<'a> Writer<'a> {
    fn new(imports: &'a mut Imports, routes: &'a [String], inline: bool) -> Self {
        Self { imports, routes, inline, styles: String::new(), keys: HashMap::new(), states: BTreeMap::new(), radios: HashMap::new() }
    }

    fn style(&mut self, layer: &Layer, root: bool, inset: [f32; 2]) -> String {
        let body = styles::layer(self.imports, layer, root, inset);
        let id = (layer.key.clone(), body);
        if let Some(name) = self.keys.get(&id) { return format!("styles.{name}"); }
        let base = if root { "frame" } else if layer.kind == Kind::Text { "text" } else {
            match layer.name.as_str() {
                "" | "div" => "view",
                "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => "heading",
                "img" | "svg" => "image",
                "p" => "paragraph",
                "a" => "link",
                name => name,
            }
        };
        let mut name = pascal(base);
        name[..1].make_ascii_lowercase();
        name.push_str(&format!("_{}", self.keys.len() + 1));
        self.styles.push_str(&format!("    {name}: {},\n", id.1));
        self.keys.insert(id, name.clone());
        format!("styles.{name}")
    }

    fn screen(&mut self, screen: &Screen, name: &str, header: bool) -> String {
        let nav = self.routes.len() > 1;
        let variants = screen.scenes.len() > 1;
        let mut out = format!("export function {name}(");
        if nav { out.push_str(&format!("{{ navigation }}: NativeStackScreenProps<Routes, \"{name}\">")); }
        out.push_str(") {\n  const { width } = useWindowDimensions();\n  const insets = useSafeAreaInsets();\n");
        out.push_str(&format!("  const scale = (width - insets.left - insets.right) / {};\n  const styles = useMemo(() => make{name}Styles(scale), [scale]);\n", number(screen.width)));
        if variants {
            self.imports.react.insert("useState");
            out.push_str("  const [variant, setVariant] = useState(0);\n");
        }
        // Render first to collect unconditional hooks, even for controls that
        // appear in only one state. Hooks must never depend on the state.
        self.radio_groups(screen);
        let mut body = String::new();
        for (v, scene) in screen.scenes.iter().enumerate() {
            if variants { body.push_str(&format!("      {{variant === {v} && (\n")); }
            self.view(&scene.layers, 0, [0.; 2], if variants { 4 } else { 3 }, &mut body);
            if variants { body.push_str("      )}\n"); }
        }
        let effects = self.timers(screen);
        for (key, value) in &self.states {
            self.imports.react.insert("useState");
            out.push_str(&format!("  const [value{key}, setValue{key}] = useState({value});\n"));
        }
        out.push_str(&effects);
        let paper = screen.scenes[0].layers[0].paint.background;
        let paper = if paper == 0 { "\"#ffffff\"".to_owned() } else { color(paper) };
        let top = if header { "0".to_owned() } else {
            // A mock bar can appear or disappear with an interaction. Only
            // subtract the space already left by the currently rendered scene.
            let insets: Vec<_> = screen.scenes.iter().map(|s| number(screen.safe_top.max(s.top_inset))).collect();
            let reserved = if insets.iter().all(|n| n == &insets[0]) { insets[0].clone() }
                else { format!("([{}][variant] ?? 0)", insets.join(", ")) };
            format!("Math.max(0, insets.top - {reserved} * scale)")
        };
        out.push_str(&format!(r#"
  return (
    <ScrollView
      style={{{{ flex: 1, backgroundColor: {paper} }}}}
      contentContainerStyle={{{{
        paddingLeft: insets.left, paddingRight: insets.right,
        paddingTop: {top},
        paddingBottom: Math.max(0, insets.bottom - {} * scale),
      }}}}
      automaticallyAdjustKeyboardInsets keyboardShouldPersistTaps="handled"
    >
{body}    </ScrollView>
  );
}}

function make{name}Styles(scale: number) {{
"#, number(screen.safe_bottom)));
        if screen.scenes.iter().any(|scene| scene.layers.len() > 1) {
            out.push_str("  const box = (x: number, y: number, w: number, h: number) => ({\n    position: \"absolute\" as const, left: x * scale, top: y * scale, width: w * scale, height: h * scale,\n  });\n");
        }
        out.push_str("  return StyleSheet.create({\n");
        out.push_str(&self.styles);
        out.push_str("  });\n}\n\n");
        out
    }

    /// One clock per source layer, for the lifetime of a screen visit.
    /// A timeout reads the state at firing time through React's functional
    /// updater. Repainting or hiding the source cannot postpone navigation.
    fn timers(&mut self, screen: &Screen) -> String {
        let mut timers = BTreeMap::new();
        for (v, scene) in screen.scenes.iter().enumerate() {
            for (id, handler) in &scene.timers {
                let (_, targets) = timers.entry(id).or_insert_with(|| {
                    (handler, (0..screen.scenes.len()).collect::<Vec<_>>())
                });
                targets[v] = handler.next.unwrap_or(v);
            }
        }
        let mut effects = String::new();
        for (handler, targets) in timers.values() {
            let action = self.action(handler, Some(targets));
            if action.is_empty() { continue; }
            let callback = format!("() => {{\n    const timer = setTimeout(() => {{ {action} }}, {});\n    return () => clearTimeout(timer);\n  }}", handler.delay);
            if self.routes.len() > 1 {
                self.imports.react.insert("useCallback");
                effects.push_str(&format!("  useFocusEffect(useCallback({callback}, [navigation]));\n"));
            } else {
                self.imports.react.insert("useEffect");
                effects.push_str(&format!("  useEffect({callback}, []);\n"));
            }
        }
        effects
    }

    fn action(&mut self, handler: &Handler, delayed: Option<&[usize]>) -> String {
        let mut actions = Vec::new();
        if let Some(targets) = delayed {
            if targets.iter().enumerate().any(|(i, &to)| i != to) {
                actions.push(format!("setVariant(current => {targets:?}[current] ?? current);"));
            }
        } else if let Some(index) = handler.next {
            actions.push(format!("setVariant({index});"));
        }
        for (key, checked) in &handler.radio_changes {
            let Some(group) = self.radios.get(key) else { continue };
            let option = quote(key);
            if *checked {
                actions.push(format!("setValue{group}({option});"));
            } else {
                actions.push(format!("setValue{group}(value => value === {option} ? \"\" : value);"));
            }
        }
        if self.routes.len() > 1 {
            if let Some(index) = handler.route { actions.push(format!("navigation.navigate(\"{}\");", self.routes[index])); }
            if handler.back { actions.push("if (navigation.canGoBack()) navigation.goBack();".into()); }
        }
        if !handler.link.is_empty() && handler.delay == 0 {
            self.imports.native.insert("Linking");
            actions.push(format!("void Linking.openURL({});", quote(&handler.link)));
        }
        actions.join(" ")
    }
}
