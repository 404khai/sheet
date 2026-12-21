//! Frames and pages as the editor and the agent tools both make them.


use crate::{Document, ElementNode, NAME_ATTRIBUTE, Namespace, Node, NodeId, PAGE_ATTRIBUTE};

/// Persisted editor presentation metadata. Markup exports omit this attribute.
pub const DEVICE_ATTRIBUTE: &str = "data-sheet-device";
pub const IPHONE_18_PRO: FramePreset = p("iPhone 18 Pro", 402.0, 874.0);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DeviceFrame {
    pub id: &'static str,
    pub preset: FramePreset,
    pub corner_radius: f32,
    /// Space outside the logical screen for the body and hardware buttons.
    pub outset: f64,
    pub safe_top: f32,
    pub safe_bottom: f32,
}

const IPHONE_18_PRO_DEVICE: DeviceFrame = DeviceFrame {
    id: "iphone-18-pro",
    preset: IPHONE_18_PRO,
    corner_radius: 62.0,
    outset: 21.0,
    safe_top: 62.0,
    safe_bottom: 34.0,
};

impl DeviceFrame {
    pub fn by_id(id: &str) -> Option<Self> {
        (id == IPHONE_18_PRO_DEVICE.id).then_some(IPHONE_18_PRO_DEVICE)
    }

    pub fn of(node: &Node) -> Option<Self> {
        match node {
            Node::Element(e) => e.attributes.get(DEVICE_ATTRIBUTE).and_then(|id| Self::by_id(id)),
            _ => None,
        }
    }

    pub fn scale(self, width: f64, height: f64) -> f64 {
        (width / self.preset.width).min(height / self.preset.height)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FramePreset {
    pub name: &'static str,
    pub width: f64,
    pub height: f64,
}

impl FramePreset {
    pub fn device(self) -> Option<DeviceFrame> {
        (self == IPHONE_18_PRO).then_some(IPHONE_18_PRO_DEVICE)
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
        p("iPhone 13 mini", 375.0, 812.0), p("iPhone SE", 375.0, 667.0), p("Google Pixel 11", 412.0, 924.0),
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
            let outset = device.map_or(0.0, |d| d.outset * d.scale(width, height).max(0.0));
            right = right.max(px("left").unwrap_or(0.0) + width + outset);
            bottom = bottom.max(px("top").unwrap_or(0.0) + height + outset);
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
        styles.insert("container-type".into(), "inline-size".into());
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
