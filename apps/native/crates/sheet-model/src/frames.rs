//! Frames and pages as the editor and the agent tools both make them.

use std::{collections::BTreeMap, sync::LazyLock};

use crate::{Document, ElementNode, NAME_ATTRIBUTE, Namespace, Node, NodeId, PAGE_ATTRIBUTE};

mod phone;
pub use phone::{phone_shaped, status};

/// Persisted editor presentation metadata. Markup exports omit this attribute.
pub const DEVICE_ATTRIBUTE: &str = "data-sheet-device";
/// A landscape screen can have the same size as a laptop. Preserve the
/// selected preset independently of the layer name when the casing is off.
pub const SCREEN_PRESET_ATTRIBUTE: &str = "data-sheet-screen-preset";
pub const PIXEL_11: FramePreset = p("Google Pixel 11", 412.0, 924.0);
pub const IPHONE_18_PRO: FramePreset = p("iPhone 18 Pro", 402.0, 874.0);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeviceKind {
    Island(u16), Notch, HomeButton, Duo, DuoOpen, Pixel, PixelFold,
    IPad, IPadMini, PixelTablet, Surface,
    MacBookAir, MacBookPro, IMac, StudioDisplay, Monitor,
    Watch, Ultra,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DeviceFrame {
    pub id: &'static str,
    pub kind: DeviceKind,
    pub preset: FramePreset,
    pub corner_radius: f32,
    /// Horizontal space outside the logical screen, including hardware buttons.
    pub outset: f64,
    pub safe_top: f32,
    pub safe_bottom: f32,
}

impl DeviceFrame {
    pub fn by_id(id: &str) -> Option<Self> {
        static DEVICES: LazyLock<BTreeMap<&str, DeviceFrame>> = LazyLock::new(|| {
            FRAME_PRESET_GROUPS.iter().flat_map(|g| g.presets)
                .filter_map(|p| p.mockup()).map(|device| (device.id, device)).collect()
        });
        DEVICES.get(id).copied()
    }

    pub fn of(node: &Node) -> Option<Self> {
        node.as_element()?.attributes.get(DEVICE_ATTRIBUTE).and_then(|id| Self::by_id(id))
    }

    pub fn scale(self, width: f64, height: f64) -> f64 {
        (width / self.preset.width).min(height / self.preset.height)
    }

    /// Left/right, top and bottom padding. The chin, stand or strap can
    /// extend well past the screen without changing its authored dimensions.
    pub fn outsets(self, width: f64, height: f64) -> [f64; 3] {
        use DeviceKind::*;
        let (top, bottom) = match self.kind {
            HomeButton => (82., 82.),
            Watch | Ultra => (92., 92.),
            MacBookAir => (26., 84.),
            MacBookPro => (27., 130.),
            IMac => (60., 674.),
            StudioDisplay => (60., 560.),
            Monitor => (26., 260.),
            _ => (self.outset, self.outset),
        };
        let scale = self.scale(width, height).max(0.);
        [self.outset * scale, top * scale, bottom * scale]
    }

    pub fn bounds(self, [x, y, w, h]: [f32; 4]) -> [f32; 4] {
        let [side, top, bottom] = self.outsets(w.into(), h.into()).map(|v| v as f32);
        [x - side, y - top, w + 2. * side, h + top + bottom]
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FramePreset {
    pub name: &'static str,
    pub width: f64,
    pub height: f64,
}

impl FramePreset {
    /// Agent-created phone screens always include the device and its editable bar.
    pub fn device(self) -> Option<DeviceFrame> {
        self.mockup().filter(|d| d.is_phone())
    }

    /// Only actual device presets have hardware. Never infer it from dimensions
    /// (a slide, social post and a display can have the same size).
    pub fn mockup(self) -> Option<DeviceFrame> {
        use DeviceKind::*;
        let (id, kind, corner_radius, outset, safe_top, safe_bottom) = match self.name {
            "iPhone 18 Pro" => ("iphone-18-pro", Island(94), 62., 21., 62., 34.),
            "iPhone 18 Pro Max" => ("iphone-18-pro-max", Island(94), 62., 21., 62., 34.),
            "iPhone Duo" => ("iphone-duo", Duo, 63., 20., 70., 34.),
            "iPhone Duo unfolded" => ("iphone-duo-unfolded", DuoOpen, 63., 21., 70., 21.),
            "iPhone 17" => ("iphone-17", Island(125), 62., 21., 62., 34.),
            "iPhone Air" => ("iphone-air", Island(125), 62., 20., 62., 34.),
            "iPhone 16" => ("iphone-16", Island(125), 55., 24., 59., 34.),
            "iPhone 16 Plus" => ("iphone-16-plus", Island(125), 55., 24., 59., 34.),
            "iPhone 16e" => ("iphone-16e", Notch, 47., 26., 47., 34.),
            "iPhone 13 mini" => ("iphone-13-mini", Notch, 44., 25., 50., 34.),
            "iPhone SE" => ("iphone-se", HomeButton, 0., 22., 20., 0.),
            "Google Pixel 11" => ("pixel-11", Pixel, 51., 23., 60., 24.),
            "Google Pixel 11 Pro" => ("pixel-11-pro", Pixel, 54., 21., 60., 24.),
            "Google Pixel 11 Pro XL" => ("pixel-11-pro-xl", Pixel, 54., 21., 60., 24.),
            "Google Pixel 11 Pro Fold" => ("pixel-11-pro-fold", PixelFold, 50., 29., 48., 24.),
            "iPad mini 8.3″" => ("ipad-mini", IPadMini, 22., 51., 24., 20.),
            "iPad Air 11″" => ("ipad-air-11", IPad, 19., 50., 24., 20.),
            "iPad Air 13″" => ("ipad-air-13", IPad, 20., 46., 24., 20.),
            "iPad Pro 11″" => ("ipad-pro-11", IPad, 21., 42., 24., 20.),
            "iPad Pro 13″" => ("ipad-pro-13", IPad, 22., 47., 24., 20.),
            "Google Pixel Tablet" => ("pixel-tablet", PixelTablet, 20., 57., 24., 24.),
            "Surface Pro 11" => ("surface-pro-11", Surface, 16., 45., 0., 0.),
            "Desktop" => ("desktop-monitor", Monitor, 0., 26., 0., 0.),
            "MacBook Air" => ("macbook-air", MacBookAir, 16., 138., 32., 0.),
            "MacBook Pro 14″" => ("macbook-pro-14", MacBookPro, 18., 168., 32., 0.),
            "MacBook Pro 16″" => ("macbook-pro-16", MacBookPro, 18., 180., 37., 0.),
            "iMac 24″" => ("imac-24", IMac, 0., 60., 0., 0.),
            "Studio Display 27″" => ("studio-display-27", StudioDisplay, 0., 60., 0., 0.),
            "Apple Watch Ultra 3" => ("watch-ultra-3", Ultra, 55., 49., 0., 0.),
            "Apple Watch 46mm" => ("watch-46", Watch, 56., 37., 0., 0.),
            "Apple Watch 45mm" => ("watch-45", Watch, 53., 38., 0., 0.),
            "Apple Watch 44mm" => ("watch-44", Watch, 45., 41., 0., 0.),
            "Apple Watch 42mm" => ("watch-42", Watch, 50., 36., 0., 0.),
            "Apple Watch 41mm" => ("watch-41", Watch, 47., 37., 0., 0.),
            "Apple Watch 40mm" => ("watch-40", Watch, 41., 40., 0., 0.),
            _ => return None,
        };
        Some(DeviceFrame { id, kind, preset: self, corner_radius, outset, safe_top, safe_bottom })
    }
}

pub struct FramePresetGroup {
    pub id: &'static str,
    pub label: &'static str,
    pub presets: &'static [FramePreset],
}

const fn p(name: &'static str, width: f64, height: f64) -> FramePreset {
    FramePreset { name, width, height }
}

pub const FRAME_PRESET_GROUPS: &[FramePresetGroup] = &[
    FramePresetGroup { id: "phone", label: "Phone", presets: &[
        IPHONE_18_PRO, p("iPhone 18 Pro Max", 440.0, 956.0), p("iPhone Duo", 466.0, 678.0),
        p("iPhone Duo unfolded", 890.0, 626.0), p("iPhone 17", 402.0, 874.0), p("iPhone Air", 420.0, 912.0),
        p("iPhone 16", 393.0, 852.0), p("iPhone 16 Plus", 430.0, 932.0), p("iPhone 16e", 390.0, 844.0),
        p("iPhone 13 mini", 375.0, 812.0), p("iPhone SE", 375.0, 667.0), PIXEL_11,
        p("Google Pixel 11 Pro", 410.0, 914.0), p("Google Pixel 11 Pro XL", 448.0, 997.0), p("Google Pixel 11 Pro Fold", 791.0, 820.0),
    ] },
    FramePresetGroup { id: "tablet", label: "Tablet", presets: &[
        p("iPad mini 8.3″", 744.0, 1133.0), p("iPad Air 11″", 820.0, 1180.0), p("iPad Air 13″", 1024.0, 1366.0),
        p("iPad Pro 11″", 834.0, 1210.0), p("iPad Pro 13″", 1032.0, 1376.0), p("Google Pixel Tablet", 1280.0, 800.0),
        p("Surface Pro 11", 1440.0, 960.0),
    ] },
    FramePresetGroup { id: "desktop", label: "Desktop", presets: &[
        p("Desktop", 1440.0, 900.0),
        p("MacBook Air", 1280.0, 832.0), p("MacBook Pro 14″", 1512.0, 982.0), p("MacBook Pro 16″", 1728.0, 1117.0),
        p("iMac 24″", 2240.0, 1260.0), p("Studio Display 27″", 2560.0, 1440.0), p("Full HD", 1920.0, 1080.0),
        p("Wireframe", 1440.0, 1024.0),
    ] },
    FramePresetGroup { id: "presentation", label: "Presentation", presets: &[p("Slide 16:9", 1920.0, 1080.0), p("Slide 4:3", 1024.0, 768.0)] },
    FramePresetGroup { id: "smartwatch", label: "Smartwatch", presets: &[
        p("Apple Watch Ultra 3", 211.0, 257.0), p("Apple Watch 46mm", 208.0, 248.0), p("Apple Watch 45mm", 198.0, 242.0),
        p("Apple Watch 44mm", 184.0, 224.0), p("Apple Watch 42mm", 187.0, 223.0), p("Apple Watch 41mm", 176.0, 215.0),
        p("Apple Watch 40mm", 162.0, 197.0),
    ] },
    FramePresetGroup { id: "paper", label: "Paper", presets: &[
        p("A4", 595.0, 842.0), p("A5", 420.0, 595.0), p("A6", 297.0, 420.0), p("Letter", 612.0, 792.0), p("Tabloid", 792.0, 1224.0),
    ] },
    FramePresetGroup { id: "social", label: "Social media", presets: &[
        p("X post", 1200.0, 675.0), p("X header", 1500.0, 500.0), p("Facebook post", 1200.0, 630.0),
        p("Facebook cover", 820.0, 312.0), p("Instagram post", 1080.0, 1350.0), p("Instagram square", 1080.0, 1080.0),
        p("Instagram story", 1080.0, 1920.0), p("Dribbble shot", 1600.0, 1200.0), p("LinkedIn cover", 1584.0, 396.0),
        p("YouTube thumbnail", 1280.0, 720.0),
    ] },
];

pub const NEW_FRAME_SIZE: (f64, f64) = (320.0, 240.0);
pub const FRAME_GAP: f64 = 48.0;
pub const FIRST_FRAME_ORIGIN: (f64, f64) = (80.0, 80.0);

pub fn find_preset(name: &str) -> Option<FramePreset> {
    let wanted = name.trim().to_lowercase();
    match wanted.as_str() {
        "android" | "pixel" => return Some(PIXEL_11),
        "ios" | "iphone" => return Some(IPHONE_18_PRO),
        _ => {}
    }
    FRAME_PRESET_GROUPS.iter().flat_map(|g| g.presets.iter()).find(|p| p.name.to_lowercase() == wanted).copied()
}

pub(crate) fn pixels(v: Option<&String>) -> Option<f64> {
    let value = v?.trim();
    value.strip_suffix("px").unwrap_or(value).parse::<f64>().ok().filter(|v| v.is_finite())
}

pub fn px(v: f64) -> String {
    let r = (v * 100.0).round() / 100.0;
    if r.fract() == 0.0 { format!("{}px", r as i64) } else { format!("{r}px") }
}

impl Document {
    /// Children of `parent` (`None`: the roots) in order.
    pub fn ordered_children(&self, parent: Option<&str>) -> Vec<&Node> {
        let mut out: Vec<&Node> = self.nodes.values().filter(|n| n.parent_id() == parent).collect();
        out.sort_by(|a, b| a.order().total_cmp(&b.order()).then_with(|| a.id().cmp(b.id())));
        out
    }

    /// Where the next top-level frame goes: a gap right of the rightmost positioned child.
    pub fn free_frame_spot(&self, parent: Option<&str>) -> (f64, f64) {
        self.free_frame_spot_with_outset(parent, 0.0)
    }

    pub fn bounded_page_size(&self, page: &str) -> Result<(f64, f64), String> {
        self.element(page).and_then(|e| Some((pixels(e.styles.get("width"))?, pixels(e.styles.get("height"))?)))
            .ok_or_else(|| "This page needs a fixed pixel size. Set its width and height or use an open page.".into())
    }

    /// A bounded page clips its children. Place from the top-left, wrapping
    /// below the last row when needed. Explicit coordinates may overlap.
    pub fn bounded_frame_spot(&self, page: &str, width: f64, height: f64, left: Option<f64>, top: Option<f64>) -> Result<(f64, f64), String> {
        let (w, h) = self.bounded_page_size(page)?;
        let fits = |x: f64, y: f64| x >= 0.0 && y >= 0.0 && x + width <= w && y + height <= h;
        let (mut right, mut bottom) = (0.0_f64, 0.0_f64);
        for child in self.ordered_children(Some(page)) {
            let Some(e) = child.as_element() else { continue };
            let px = |k: &str| pixels(e.styles.get(k));
            let device = DeviceFrame::of(child);
            let width = px("width").or(device.map(|d| d.preset.width)).unwrap_or(0.0);
            let height = px("height").or(device.map(|d| d.preset.height)).unwrap_or(0.0);
            let [outset, _, lower] = device.map_or([0.; 3], |d| d.outsets(width, height));
            right = right.max(px("left").unwrap_or(0.0) + width + outset);
            bottom = bottom.max(px("top").unwrap_or(0.0) + height + lower);
        }
        let gap = |edge: f64, free: f64| if edge > 0.0 && free >= edge + FRAME_GAP { edge + FRAME_GAP } else { edge };
        let x = left.unwrap_or_else(|| gap(right, w - width));
        let y = top.unwrap_or(0.0);
        if fits(x, y) && (left.is_none() || top.is_some() || x >= right) {
            return Ok((x, y));
        }
        let x = left.unwrap_or(0.0);
        let y = gap(bottom, h - height);
        if top.is_none() && fits(x, y) {
            return Ok((x, y));
        }
        Err(format!("A {width} × {height} frame won’t fit here on the {w} × {h} page. Use a smaller frame or add an open page."))
    }

    pub fn free_frame_spot_with_outset(&self, parent: Option<&str>, outset: f64) -> (f64, f64) {
        let mut right: Option<f64> = None;
        let mut top: Option<f64> = None;
        for child in self.ordered_children(parent) {
            let Node::Element(e) = child else { continue };
            if parent.is_none() && e.attributes.contains_key(PAGE_ATTRIBUTE) {
                continue;
            }
            if e.styles.get("position").map(String::as_str) != Some("absolute") {
                continue;
            }
            let (Some(left), Some(width)) = (pixels(e.styles.get("left")), pixels(e.styles.get("width"))) else { continue };
            let edge = left + width + DeviceFrame::of(child).map_or(0.0, |d| {
                let height = pixels(e.styles.get("height")).unwrap_or(d.preset.height);
                d.outset * d.scale(width, height).max(0.0)
            });
            right = Some(right.map_or(edge, |r: f64| r.max(edge)));
            let t = pixels(e.styles.get("top")).unwrap_or(0.0);
            top = Some(top.map_or(t, |x: f64| x.min(t)));
        }
        match right {
            None => FIRST_FRAME_ORIGIN,
            Some(r) => (r + FRAME_GAP + outset, top.unwrap_or(FIRST_FRAME_ORIGIN.1)),
        }
    }

    /// Order after every child of `parent`, spaced like sibling inserts.
    pub fn next_order(&self, parent: Option<&str>) -> f64 {
        self.ordered_children(parent).iter().map(|n| n.order()).fold(0.0, f64::max) + 1024.0
    }
}

pub struct FrameSpec<'a> {
    pub parent: Option<NodeId>,
    pub order: f64,
    pub name: &'a str,
    pub width: f64,
    pub height: f64,
    pub left: f64,
    pub top: f64,
}

pub fn frame_node(spec: FrameSpec<'_>) -> Node {
    frame_node_with_device(spec, None)
}

pub fn frame_node_with_device(spec: FrameSpec<'_>, device: Option<DeviceFrame>) -> Node {
    frame_node_from_preset(spec, None, device)
}

pub fn frame_node_from_preset(spec: FrameSpec<'_>, preset: Option<FramePreset>, device: Option<DeviceFrame>) -> Node {
    let mut attributes = crate::Props::new();
    attributes.insert(NAME_ATTRIBUTE.into(), spec.name.to_owned());
    let mut styles = crate::Props::new();
    for (k, v) in [
        ("position", "absolute".to_owned()),
        ("left", px(spec.left)),
        ("top", px(spec.top)),
        ("width", px(spec.width)),
        ("height", px(spec.height)),
        ("background", "#ffffff".to_owned()),
        ("overflow", "hidden".to_owned()),
    ] {
        styles.insert(k.into(), v);
    }
    if let Some(device) = device {
        attributes.insert(DEVICE_ATTRIBUTE.into(), device.id.to_owned());
    } else if let Some(p) = preset && p.width >= p.height && p.mockup().is_some_and(DeviceFrame::is_mobile) {
        attributes.insert(SCREEN_PRESET_ATTRIBUTE.into(), p.name.to_owned());
    }
    Node::Element(ElementNode { id: crate::new_id("element"), parent_id: spec.parent, order: spec.order, namespace: Namespace::Html, tag: "div".into(), attributes, styles })
}

pub struct PageSpec<'a> {
    pub name: &'a str,
    pub order: f64,
    pub width: f64,
    pub height: f64,
    pub background: Option<&'a str>,
    /// An open page has no edge, like Page 1; a bounded one paints and clips.
    pub open: bool,
}

pub fn page_node(spec: PageSpec<'_>) -> Node {
    let mut attributes = crate::Props::new();
    attributes.insert(PAGE_ATTRIBUTE.into(), spec.name.to_owned());
    let mut styles = crate::Props::new();
    styles.insert("position".into(), "relative".into());
    styles.insert("width".into(), px(spec.width));
    styles.insert("height".into(), px(spec.height));
    styles.insert("overflow".into(), if spec.open { "visible".into() } else { "hidden".into() });
    styles.insert("background".into(), if spec.open { "transparent".into() } else { spec.background.unwrap_or("#ffffff").to_owned() });
    Node::Element(ElementNode { id: crate::new_id("element"), parent_id: None, order: spec.order, namespace: Namespace::Html, tag: "div".into(), attributes, styles })
}
