use super::{Imports, Kind, Layer, Writer, color, number, quote, styles};
use super::super::model::{Field, Font};

fn text(imports: &mut Imports, value: &str, font: &Font) -> String {
    let mut out = String::new();
    let mut at = 0;
    for part in &font.spans {
        let span = &part.style;
        let style = styles::span(span);
        if (style.is_empty() && part.link.is_none()) || span.start < at { continue; }
        let Some(range) = value.get(span.start..span.end) else { continue };
        if span.start > at { out.push_str(&format!("{{{}}}", quote(&value[at..span.start]))); }
        out.push_str("<Text");
        if !style.is_empty() { out.push_str(&format!(" style={{{{ {style} }}}}")); }
        if let Some(url) = &part.link {
            imports.native.insert("Linking");
            out.push_str(&format!(" accessibilityRole=\"link\" onPress={{() => void Linking.openURL({})}}", quote(url)));
        }
        out.push_str(&format!(">{{{}}}</Text>", quote(range)));
        at = span.end;
    }
    if at < value.len() { out.push_str(&format!("{{{}}}", quote(&value[at..]))); }
    out
}

fn label(layer: &Layer) -> String {
    if layer.label.is_empty() { String::new() }
    else { format!(" accessibilityLabel={{{}}}", quote(&layer.label)) }
}

fn control_key(l: &Layer, field: &Field) -> String {
    // The numeric suffix comes from the source layer, so similarly
    // named controls stay independent across repeated visual states.
    let hint = [&l.label, &field.placeholder, &field.group, &l.name].into_iter()
        .find(|s| !s.is_empty()).map_or("Field", String::as_str);
    let suffix = l.key.strip_prefix('n').unwrap_or(&l.key);
    format!("{}_{suffix}", sheet_model::code::pascal(&hint.chars().take(32).collect::<String>()))
}

impl Writer<'_> {
    /// A button may target a radio that comes later in the tree. Resolve
    /// groups before writing handlers, taking defaults only from scene zero.
    pub(super) fn radio_groups(&mut self, screen: &super::Screen) {
        let mut groups = std::collections::HashMap::new();
        for (index, scene) in screen.scenes.iter().enumerate() {
            for layer in &scene.layers {
                if layer.kind != Kind::Radio || self.radios.contains_key(&layer.key) { continue; }
                let Some(field) = &layer.field else { continue };
                let group = if field.group.is_empty() { control_key(layer, field) } else {
                    groups.entry(&field.group).or_insert_with(|| control_key(layer, field)).clone()
                };
                let initial = self.states.entry(group.clone()).or_insert_with(|| quote(""));
                if index == 0 && field.checked && *initial == "\"\"" { *initial = quote(&layer.key); }
                self.radios.insert(layer.key.clone(), group);
            }
        }
    }

    pub(super) fn view(&mut self, layers: &[Layer], i: usize, inset: [f32; 2], depth: usize, out: &mut String) {
        let l = &layers[i];
        let pad = "  ".repeat(depth);
        let style = self.style(l, i == 0, inset);
        let mut props = format!(" style={{{style}}}{}", label(l));
        if let Some(field) = &l.field {
            // Platform switches and sliders don't support all View styles
            // (including corner radii on Android). Keep their box separate.
            if matches!(l.kind, Kind::Switch | Kind::Range) {
                out.push_str(&format!("{pad}<View style={{{style}}}>\n"));
                self.control(l, field, &label(l), &format!("{pad}  "), out);
                out.push_str(&format!("{pad}</View>\n"));
            } else {
                self.control(l, field, &props, &pad, out);
            }
            return;
        }
        if l.kind == Kind::Text && let Some(font) = &l.font {
            self.imports.native.insert("Text");
            if let Some(lines) = font.lines { props.push_str(&format!(" numberOfLines={{{lines}}}")); }
            out.push_str(&format!("{pad}<Text{props}>{}</Text>\n", text(self.imports, &l.text, font)));
            return;
        }
        let scroll = matches!(l.kind, Kind::Scroll | Kind::Strip);
        let action = self.action(&l.press, None);
        let button = !action.is_empty() || matches!(l.role, "button" | "link");
        let tag = if scroll {
            if l.kind == Kind::Strip { props.push_str(" horizontal"); }
            props.push_str(&format!(" nestedScrollEnabled contentContainerStyle={{{{ width: {} * scale, height: {} * scale }}}}",
                number(l.content_width), number(l.content_height)));
            "ScrollView"
        } else if button {
            self.imports.native.insert("Pressable");
            let role = if l.role == "link" || !l.press.link.is_empty() { "link" } else { "button" };
            props.push_str(&format!(" accessibilityRole=\"{role}\""));
            if l.disabled { props.push_str(" disabled"); }
            if !action.is_empty() { props.push_str(&format!("\n{pad}  onPress={{() => {{ {action} }}}}")); }
            "Pressable"
        } else {
            if !l.role.is_empty() { props.push_str(&format!(" accessible accessibilityRole=\"{}\"", l.role)); }
            "View"
        };
        let mut decoration = String::new();
        self.decorate(l, &format!("{pad}  "), &mut decoration);
        if l.children.is_empty() && decoration.is_empty() {
            out.push_str(&format!("{pad}<{tag}{props} />\n"));
            return;
        }
        out.push_str(&format!("{pad}<{tag}{props}>\n"));
        out.push_str(&decoration);
        // Sheet measures from the outer edges. Yoga positions a child inside
        // its parent's borders, so the border offset is already accounted for.
        let inset = [l.paint.borders[3], l.paint.borders[0]];
        for &idx in &l.children { self.view(layers, idx, inset, depth + 1, out); }
        out.push_str(&format!("{pad}</{tag}>\n"));
    }

    fn control(&mut self, l: &Layer, field: &Field, props: &str, pad: &str, out: &mut String) {
        let disabled = if l.disabled { " disabled" } else { "" };
        let tint = color(field.tint);
        let key = control_key(l, field);
        let action = self.action(&l.press, None);
        let update = if action.is_empty() { format!("setValue{key}") }
            else { format!("value => {{ setValue{key}(value); {action} }}") };
        match l.kind {
            Kind::Field => {
                self.imports.native.insert("TextInput");
                let mut options = String::new();
                if !field.placeholder.is_empty() { options.push_str(&format!(" placeholder={{{}}}", quote(&field.placeholder))); }
                if l.disabled { options.push_str(" editable={false}"); }
                if !action.is_empty() { options.push_str(&format!(" onPressIn={{() => {{ {action} }}}}")); }
                options.push_str(match field.input.as_str() {
                    "textarea" => " multiline",
                    "password" => " secureTextEntry autoCapitalize=\"none\" autoCorrect={false}",
                    "tel" => " keyboardType=\"phone-pad\"",
                    "email" => " keyboardType=\"email-address\" autoCapitalize=\"none\" autoCorrect={false}",
                    "url" => " keyboardType=\"url\" autoCapitalize=\"none\" autoCorrect={false}",
                    "number" => " keyboardType=\"decimal-pad\"",
                    "search" => " returnKeyType=\"search\"",
                    _ => "",
                });
                self.states.entry(key.clone()).or_insert_with(|| quote(&l.text));
                out.push_str(&format!("{pad}<TextInput{props}{options}\n{pad}  value={{value{key}}} onChangeText={{setValue{key}}} />\n"));
            }
            Kind::Range => {
                self.imports.packages.insert("@react-native-community/slider");
                self.states.entry(key.clone()).or_insert_with(|| field.number.to_string());
                out.push_str(&format!("{pad}<Slider style={{{{ width: \"100%\", height: \"100%\" }}}}{props}{disabled} minimumTrackTintColor={tint}\n{pad}  minimumValue={{{}}} maximumValue={{{}}} step={{{}}}\n{pad}  value={{value{key}}} onSlidingComplete={{{update}}} />\n", field.min, field.max, field.step));
            }
            Kind::Switch => {
                self.imports.native.extend(["Platform", "Switch"]);
                self.states.entry(key.clone()).or_insert_with(|| field.checked.to_string());
                out.push_str(&format!("{pad}<Switch{props}{disabled} trackColor={{{{ true: {tint} }}}}\n{pad}  thumbColor={{Platform.OS === \"android\" ? \"#ffffff\" : undefined}}\n{pad}  value={{value{key}}} onValueChange={{{update}}} />\n"));
            }
            Kind::Radio | Kind::Checkbox => {
                self.imports.native.insert("Pressable");
                let (role, checked, press) = if l.kind == Kind::Radio {
                    let group = &self.radios[&l.key];
                    let option = quote(&l.key);
                    ("radio", format!("value{group} === {option}"), format!("setValue{group}({option})"))
                } else {
                    self.states.entry(key.clone()).or_insert_with(|| field.checked.to_string());
                    ("checkbox", format!("value{key}"), format!("setValue{key}(value => !value)"))
                };
                let press = if action.is_empty() { press } else { format!("{{ {press}; {action} }}") };
                let d = l.h.min(l.w);
                let radius = if l.kind == Kind::Radio { d * 0.5 } else { d * 0.25 };
                out.push_str(&format!("{pad}<Pressable{props}{disabled} accessibilityRole=\"{role}\"\n{pad}  accessibilityState={{{{ checked: {checked} }}}} onPress={{() => {press}}}>\n"));
                out.push_str(&format!("{pad}  <View style={{{{ alignItems: \"center\", justifyContent: \"center\", width: {} * scale, height: {} * scale,\n{pad}    borderRadius: {} * scale, borderWidth: 1.5 * scale, borderColor: {checked} ? {tint} : \"#939399\",\n{pad}    backgroundColor: {checked} ? {tint} : \"#ffffff\" }}}}>\n", number(d), number(d), number(radius)));
                if l.kind == Kind::Checkbox {
                    self.imports.native.insert("Text");
                    out.push_str(&format!("{pad}    {{{checked} && <Text style={{{{ color: \"white\", fontWeight: \"700\", fontSize: {} * scale }}}}>✓</Text>}}\n", number(d * 0.7)));
                } else {
                    out.push_str(&format!("{pad}    {{{checked} && <View style={{{{ width: \"55%\", height: \"55%\", borderRadius: 999, backgroundColor: \"white\" }}}} />}}\n"));
                }
                out.push_str(&format!("{pad}  </View>\n{pad}</Pressable>\n"));
            }
            _ => {}
        }
    }

    fn decorate(&mut self, l: &Layer, pad: &str, out: &mut String) {
        let p = &l.paint;
        if p.material.is_empty() && p.angle.is_none() && l.image.is_empty() { return; }
        let mut fill_props = styles::corners(p.corners);
        if !fill_props.is_empty() { fill_props.push("overflow: \"hidden\"".into()); }
        if !l.image.is_empty() {
            // Metro supplies the PNG's intrinsic dimensions to Image. Four
            // zero insets alone leave the 2× raster cropped by its parent.
            fill_props.push("width: \"100%\", height: \"100%\"".into());
        }
        let fill = if fill_props.is_empty() { "style={StyleSheet.absoluteFill}".to_owned() } else {
            format!("style={{[StyleSheet.absoluteFill, {{ {} }}]}}", fill_props.join(", "))
        };
        if !p.material.is_empty() {
            self.imports.packages.insert("expo-blur");
            let tone = if p.dark { "dark" } else { "light" };
            let blur = format!("<BlurView pointerEvents=\"none\" intensity={{55}} tint=\"{tone}\" {fill} />");
            if p.material == "blur" {
                out.push_str(&format!("{pad}{blur}\n"));
            } else {
                self.imports.packages.insert("expo-glass-effect");
                out.push_str(&format!("{pad}{{isLiquidGlassAvailable() ? (\n{pad}  <GlassView pointerEvents=\"none\" glassEffectStyle=\"{}\" colorScheme=\"{tone}\" {fill} />\n{pad}) : (\n{pad}  {blur}\n{pad})}}\n", p.material));
            }
        }
        if let Some(angle) = p.angle && p.stops.len() > 1 {
            self.imports.packages.insert("expo-linear-gradient");
            let (sin, cos) = angle.to_radians().sin_cos();
            let length = l.w * sin.abs() + l.h * cos.abs();
            let (x, y) = (0.5 * length * sin / l.w.max(1.), -0.5 * length * cos / l.h.max(1.));
            let (x1, y1, x2, y2) = (number(0.5 - x), number(0.5 - y), number(0.5 + x), number(0.5 + y));
            let colors = p.stops.iter().map(|(_, c)| color(*c)).collect::<Vec<_>>().join(", ");
            let stops = p.stops.iter().map(|(v, _)| number(*v)).collect::<Vec<_>>().join(", ");
            out.push_str(&format!("{pad}<LinearGradient pointerEvents=\"none\" {fill}\n{pad}  colors={{[{colors}]}} locations={{[{stops}]}}\n{pad}  start={{{{ x: {x1}, y: {y1} }}}} end={{{{ x: {x2}, y: {y2} }}}} />\n"));
        }
        if let Some(file) = l.image.strip_prefix("asset:") {
            self.imports.native.insert("Image");
            let source = if self.inline { format!("artwork[{}]", quote(file)) }
                else { format!("require(\"./assets/{file}\")") };
            out.push_str(&format!("{pad}<Image source={{{source}}} resizeMode=\"{}\" {fill} />\n", l.resize_mode));
        }
    }
}
