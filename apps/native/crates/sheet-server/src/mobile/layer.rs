//! Convert measured content, keeping text, controls, navigation and material
//! surfaces native. Only pictures and the artwork inside an SVG become PNGs.

use std::sync::Arc;

use sheet_css::{Rgba, StyledTree, cascade::Styled, paint::{Image, TileSize}, style::{ComputedStyle, ObjectFit, Overflow, TextAlign}};
use sheet_layout::{Content, LaidBox, Layout, TextRun};
use sheet_model::{Document, controls::{Input, RangeInput}, material::Kind as Material};
use sheet_render::{css_geom, paint};

use super::model::{Field, Font, Inline, Kind, Layer};
use super::{Builder, MAX_ART, MAX_ART_PIXELS, MAX_LAYERS, Scene, states::Changes};

pub(super) struct Canvas<'a> {
    pub doc: &'a Arc<Document>,
    pub styled: &'a StyledTree,
    pub layout: &'a Layout,
    pub frame: &'a str,
    pub state: &'a Changes,
    pub states: &'a mut Vec<Changes>,
}

fn argb(c: Rgba) -> u32 {
    u32::from_be_bytes([c.a, c.r, c.g, c.b].map(|v| (v.clamp(0., 1.) * 255.).round() as u8))
}

fn font(s: &ComputedStyle) -> Font {
    let align = match s.text_align {
        TextAlign::Center => "center",
        TextAlign::Justify => "justify",
        TextAlign::Right => "right",
        TextAlign::Start if s.direction.is_rtl() => "right",
        TextAlign::End if !s.direction.is_rtl() => "right",
        _ => "left",
    };
    let family = s.font_family.to_ascii_lowercase();
    Font {
        ink: argb(s.color), size: s.font_size, leading: s.line_height_px(), spacing: s.letter_spacing,
        weight: s.font_weight, italic: s.italic, align,
        spans: Vec::new(), lines: None, underline: false, strike: false, rtl: s.direction.is_rtl(),
        family: if family.contains("mono") { "mono" } else if family == "serif" { "serif" } else { "" },
    }
}

fn overflow(layout: &Layout, b: &LaidBox) -> [f32; 2] {
    let [x, y, w, h] = b.rect;
    b.children.iter().fold([w, h], |[width, height], &i| {
        let [left, top, cw, ch] = layout.boxes[i].rect;
        [width.max(left + cw - x), height.max(top + ch - y)]
    })
}

// Sheet's built-in status bar is painted separately and is never a layer.
// Imported mockups can also have an explicitly named status-bar group. Only
// recognize those at the top of a screen, never infer from clock text alone.
fn status_bar(node: &Styled) -> bool {
    let named = |name: &str| {
        let compact: String = name.chars().filter(char::is_ascii_alphanumeric).take(32)
            .map(|c| c.to_ascii_lowercase()).collect();
        matches!(compact.as_str(), "statusbar" | "iosstatusbar" | "androidstatusbar" | "iphonestatusbar"
            | "devicestatusbar" | "systemstatusbar" | "mockstatusbar" | "statusbarlight" | "statusbardark")
    };
    let attrs = &node.attributes;
    attrs.contains_key("data-sheet-status-bar") || attrs.contains_key("data-status-bar")
        || [sheet_model::NAME_ATTRIBUTE, "id"].iter().any(|key| attrs.get(*key).is_some_and(|s| s.split('/').any(named)))
        || attrs.get("class").is_some_and(|classes| classes.split_ascii_whitespace().any(named))
}

impl Canvas<'_> {
    /// Inline spans share their paragraph's box. Keep their visible ranges
    /// and safe links, without exporting a hidden span or its original ID.
    fn paragraph(&self, layer: &mut Layer, owner: usize, run: &TextRun, at_top: bool) {
        let mut f = font(&self.styled.nodes[owner].style);
        f.lines = run.line_clamp.or_else(|| (!run.wrap).then_some(1));
        f.underline = run.underline;
        f.strike = run.line_through;
        let mut at = 0;
        for span in &run.spans {
            let Some(text) = run.text.get(span.start..span.end) else { continue };
            if span.start < at { continue; }
            if run.base.visible { layer.text.push_str(&run.text[at..span.start]); }
            at = span.end;
            let mut link = None;
            let mut blocked = layer.disabled;
            // Layout resolved inherited visibility, including a descendant
            // explicitly restoring it. Opacity still applies to every child.
            let mut hidden = !span.visible.unwrap_or(run.base.visible);
            let start = span.node.as_ref().and_then(|id| self.styled.by_id.get(id)).copied();
            for i in std::iter::successors(start, |i| self.styled.nodes[*i].parent).take_while(|i| *i != owner) {
                let n = &self.styled.nodes[i];
                hidden |= n.style.opacity <= 0.001 || n.attributes.contains_key("hidden") || at_top && status_bar(n);
                blocked |= n.attributes.contains_key("inert") || n.attributes.contains_key("disabled")
                    || n.attributes.get("aria-disabled").is_some_and(|s| s == "true");
                if n.tag() == Some("a") {
                    link = n.attributes.get("href").filter(|url| sheet_model::interactions::web_url(url)).cloned();
                }
            }
            if hidden { continue; }
            let from = layer.text.len();
            layer.text.push_str(text);
            if start == Some(owner) { continue; }
            let mut style = span.clone();
            style.node = None;
            style.start = from;
            style.end = layer.text.len();
            f.spans.push(Inline { style, link: link.filter(|_| !blocked) });
        }
        if run.base.visible { layer.text.push_str(&run.text[at..]); }
        layer.font = Some(f);
    }

    pub(super) fn draw(&mut self, builder: &mut Builder<'_>, scene: &mut Scene, i: usize,
        origin: [f32; 2], inert: bool) -> Result<Option<usize>, String>
    {
        let b = &self.layout.boxes[i];
        let node = &self.styled.nodes[b.styled];
        let style = &node.style;
        let [x, y, w, h] = b.rect;
        if !b.anonymous && (style.opacity <= 0.001 || node.attributes.contains_key("hidden")
            || (node.tag() == Some("input") && node.attributes.get("type").is_some_and(|s| s.trim().eq_ignore_ascii_case("hidden"))))
        {
            return Ok(None);
        }
        // Hidden boxes still position and clip descendants that restore
        // visibility. A text box can contain visible inline ranges.
        if !style.visible && !matches!(b.content, Content::Box | Content::Text(_)) { return Ok(None); }
        if !b.rect.iter().all(|n| n.is_finite() && n.abs() <= 1e7) {
            return Err("A mobile layer is outside the supported coordinate range. Resize it and export again.".into());
        }
        let id = node.node_id().filter(|_| !b.anonymous);
        let [_, frame_y, frame_w, ..] = self.layout.boxes[self.layout.by_node[self.frame]].rect;
        let top = y - frame_y;
        let at_top = top >= -1. && top <= 0.08 * frame_w && h <= 0.25 * frame_w;
        if at_top && id != Some(self.frame) && !b.anonymous && status_bar(node) {
            // The laid-out content below the bar already leaves this room.
            scene.top_inset = scene.top_inset.max(top + h);
            return Ok(None);
        }
        let index = scene.layers.len();
        if builder.layers >= MAX_LAYERS { return Err("The mobile project exceeds 4,096 laid-out layers across its states. Export a smaller flow.".into()); }
        builder.layers += 1;
        let key = id.map_or_else(|| format!("t{index}"), |id| builder.layer_key(id));
        let attrs = &node.attributes;
        let disabled = inert || ["disabled", "inert"].iter().any(|key| attrs.contains_key(*key))
            || attrs.get("aria-disabled").is_some_and(|s| s == "true");
        let mut layer = Layer { key, x: x - origin[0], y: y - origin[1], w, h,
            disabled, ..Default::default() };
        if !b.anonymous {
            self.surface(builder, &mut layer, node, b)?;
        }
        match &b.content {
            Content::Text(run) => {
                if run.text.is_empty() { return Ok(None); }
                layer.kind = Kind::Text;
                self.paragraph(&mut layer, b.styled, run, at_top);
                if layer.text.is_empty() { return Ok(None); }
                if !run.boxes.is_empty() || run.is_vertical() {
                    builder.warnings.insert("Check inline boxes and vertical lettering on the device.");
                }
                if run.overline || run.spans.iter().any(|s| s.overline) {
                    builder.warnings.insert("React Native does not support text-decoration: overline.");
                }
            }
            Content::Field(_) => {
                let input = Input::of(node.tag().unwrap_or_default(), attrs);
                let mut field = Field { checked: attrs.contains_key("checked"), group: attrs.get("name").cloned().unwrap_or_default(),
                    pad_x: b.padding[3], pad_y: b.padding[0], ..Default::default() };
                if let Some(kind) = input {
                    field.tint = argb(sheet_render::form::tint(node, kind));
                    layer.kind = match kind {
                        Input::Range => {
                            let range = RangeInput::from_attributes(attrs);
                            (field.min, field.max, field.number, field.step) = (range.min, range.max, range.value, range.step.unwrap_or(0.));
                            Kind::Range
                        }
                        Input::Switch => Kind::Switch,
                        Input::Radio => Kind::Radio,
                        Input::Checkbox => Kind::Checkbox,
                    };
                } else {
                    layer.kind = Kind::Field;
                    field.input = if node.tag() == Some("textarea") { "textarea".into() } else {
                        attrs.get("type").map(|v| v.trim().to_ascii_lowercase()).unwrap_or_else(|| "text".into())
                    };
                    if field.input != "password" {
                        layer.text = attrs.get("value").cloned().unwrap_or_default();
                    }
                    if node.tag() == Some("select") {
                        builder.warnings.insert("Select menus need a native picker. Their current values are shown as text fields.");
                    }
                    field.placeholder = attrs.get("placeholder").cloned().unwrap_or_default();
                    layer.font = Some(font(style));
                    layer.disabled |= attrs.contains_key("readonly");
                }
                layer.field = Some(Box::new(field));
                builder.controls.insert(layer.key.clone());
            }
            Content::Svg | Content::Image { .. } => {
                let src = if let Content::Image { src } = &b.content { Some(src.as_str()) } else { None };
                layer.image = builder.artwork(self, b, src)?;
                layer.resize_mode = match style.object_fit {
                    ObjectFit::Contain | ObjectFit::ScaleDown => "contain",
                    ObjectFit::Cover => "cover",
                    ObjectFit::None => "center",
                    ObjectFit::Fill => "stretch",
                };
                layer.paint.clip = true;
            }
            Content::Box => {
                let [width, height] = overflow(self.layout, b);
                let root = id == Some(self.frame);
                if root {
                    layer.content_height = height;
                    layer.h = height;
                    layer.paint.clip = false;
                } else if style.overflow_y == Overflow::Scroll && height > h {
                    layer.kind = Kind::Scroll;
                } else if style.overflow_x == Overflow::Scroll && width > w {
                    layer.kind = Kind::Strip;
                }
                if matches!(layer.kind, Kind::Scroll | Kind::Strip) {
                    (layer.content_width, layer.content_height) = (width, height);
                }
            }
        }
        if style.visible && let Some(id) = id && !layer.disabled && !matches!(b.content, Content::Text(_))
            && (layer.field.is_none() || attrs.contains_key(sheet_model::interactions::ATTRIBUTE))
        {
            let handler = &mut layer.press;
            self.actions(builder, id, handler)?;
            if handler.next.is_some() || handler.route.is_some() || handler.back || !handler.link.is_empty() || !handler.radio_changes.is_empty() {
                builder.controls.insert(layer.key.clone());
            }
            if handler.delay > 0 { scene.timers.insert(id.into(), std::mem::take(handler)); }
        }
        scene.layers.push(layer);
        for &child in paint::in_paint_order(self.layout, self.styled, &b.children).iter() {
            if let Some(next) = self.draw(builder, scene, child, [x, y], disabled)? {
                scene.layers[index].children.push(next);
            }
        }
        if !style.visible && matches!(b.content, Content::Box) && scene.layers[index].children.is_empty() {
            scene.layers.pop();
            return Ok(None);
        }
        Ok(Some(index))
    }

    fn surface(&self, builder: &mut Builder<'_>, layer: &mut Layer, node: &Styled, b: &LaidBox) -> Result<(), String> {
        let s = &node.style;
        let (w, h) = (layer.w, layer.h);
        let p = &mut layer.paint;
        p.opacity = (s.opacity < 1.).then_some(s.opacity);
        p.clip = s.overflow_x != Overflow::Visible || s.overflow_y != Overflow::Visible;
        p.corners = css_geom::corners(s, w, h);
        if !s.transforms().is_empty() {
            let matrix = paint::BoxTransform::new([0., 0., w, h], s).matrix_about([w * 0.5, h * 0.5]);
            if let [1., 0., 0., 1., dx, dy] = matrix {
                layer.x += dx;
                layer.y += dy;
            } else {
                p.matrix = Some(matrix);
            }
        }
        if !s.visible { return Ok(()); }
        let tag = node.tag().unwrap_or_default();
        layer.label = node.attributes.get("aria-label").or_else(|| node.attributes.get("alt")).cloned().unwrap_or_default();
        layer.name = node.attributes.get(sheet_model::NAME_ATTRIBUTE).map(String::as_str).unwrap_or(tag).chars().take(48).collect();
        layer.role = match node.attributes.get("role").map(String::as_str).unwrap_or(tag) {
            "button" => "button",
            "a" | "link" => "link",
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "heading" => "header",
            "img" => "image",
            _ => "",
        };
        if node.attributes.contains_key(sheet_model::three::ATTRIBUTE) || matches!(tag, "canvas" | "video" | "iframe") {
            builder.warnings.insert("Dynamic media and 3D scenes need native content. Their layout boxes are included.");
        }
        p.background = argb(s.background_color);
        p.borders = css_geom::border_widths(s);
        p.strokes = [s.border.top, s.border.right, s.border.bottom, s.border.left].map(|b| argb(b.color));
        if let Some(material) = s.material() {
            p.material = match material.kind { Material::LiquidGlass => "regular", Material::ClearGlass => "clear", _ => "blur" };
            p.dark = material.dark;
            p.background = argb(s.background_color.with_alpha(s.background_color.a.min(0.18)));
        }
        p.fill = p.background;
        if let Some(fx) = &s.effects {
            if let Some(shadow) = fx.shadows.iter().find(|sh| !sh.inset) {
                p.shadow = argb(shadow.color.resolve(s.color));
                p.shadow_x = shadow.x;
                p.shadow_y = shadow.y;
                p.spread = shadow.spread;
                p.blur = shadow.blur;
            }
            if fx.background_images.len() > 1 || fx.shadows.len() > 1 || fx.shadows.iter().any(|s| s.inset) {
                builder.warnings.insert("Only the front background image and first outer shadow are included.");
            }
            if fx.clip.is_some() || !fx.mask_images.is_empty() || !fx.filter.is_empty() {
                builder.warnings.insert("Masks, clip paths and CSS filters may need native artwork.");
            }
            match fx.background_images.first() {
                Some(Image::Linear { direction, stops, .. }) => {
                    if let Some(a) = stops.list.first() {
                        p.background = argb(a.color.resolve(s.color));
                        p.angle = Some(css_geom::linear_gradient_angle(*direction, w, h).to_degrees());
                        let (_, _, length) = css_geom::linear_gradient_line(*direction, w, h);
                        p.stops = paint::gradient_stops(stops, s.color, length).into_iter().map(|(at, c)| (at, argb(c))).collect();
                    }
                }
                Some(Image::Url(url)) if matches!(b.content, Content::Box) => {
                    layer.image = builder.artwork(self, b, Some(url))?;
                    layer.resize_mode = match fx.background_size_for(0) {
                        Some(TileSize::Contain) => "contain",
                        Some(TileSize::Cover) => "cover",
                        _ => "stretch",
                    };
                }
                Some(_) => { builder.warnings.insert("A radial or conic background needs native artwork."); }
                None => {}
            }
        }
        Ok(())
    }
}

impl Builder<'_> {
    fn artwork(&mut self, canvas: &Canvas<'_>, b: &LaidBox, src: Option<&str>) -> Result<String, String> {
        let side = (b.rect[2].max(b.rect[3]) * 2.).ceil().clamp(16., 900.) as u32;
        let key = src.map(|url| (url.to_owned(), side));
        if let Some(name) = key.as_ref().and_then(|k| self.pictures.get(k)) { return Ok(name.clone()); }
        let pixels = match src {
            Some(url) if sheet_render::images::asset_id(url).is_some() || url.starts_with("data:") => self.images.thumb(url, side),
            Some(_) => None,
            None => paint::svg_thumbnail(canvas.doc, canvas.styled, b, side),
        };
        let Some(pixels) = pixels else {
            self.warnings.insert("An image could not be embedded. Add remote images to Assets before exporting.");
            return Ok(String::new());
        };
        let bytes = sheet_render::capture::encode_png(&pixels).map_err(|e| e.to_string())?;
        // A state can recolor an SVG descendant without changing the icon's
        // root. Compare the rendered result before reusing its file.
        if let Some((name, _)) = self.art.iter().find(|(_, other)| **other == bytes) {
            return Ok(name.replacen("assets/", "asset:", 1));
        }
        let (w, h) = pixels.size();
        self.pixels += u64::from(w) * u64::from(h);
        if self.pixels > MAX_ART_PIXELS {
            return Err("The mobile artwork is too large. Export fewer screens or use smaller pictures.".into());
        }
        self.bytes += bytes.len();
        if self.bytes > MAX_ART { return Err("The mobile artwork exceeds 6 MiB. Export fewer pictures.".into()); }
        let name = format!("art-{}.png", self.art.len());
        self.art.insert(format!("assets/{name}"), bytes);
        let url = format!("asset:{name}");
        if let Some(key) = key { self.pictures.insert(key, url.clone()); }
        Ok(url)
    }
}
