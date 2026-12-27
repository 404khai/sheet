//! Data that the canvas and exported prototype can run without accepting authored scripts.

use crate::NodeId;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

pub const ATTRIBUTE: &str = "data-sheet-interactions";
pub const ID_ATTRIBUTE: &str = "data-sheet-play-id";
pub const RUNTIME: &str = include_str!("interaction_runtime.js");

/// Device sizes for a Play session. A preset only changes the preview.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PreviewDevice {
    #[default]
    Frame,
    Phone,
    Tablet,
    Desktop,
}

impl PreviewDevice {
    pub const OPTIONS: [Self; 4] = [Self::Frame, Self::Phone, Self::Tablet, Self::Desktop];

    pub fn label(self) -> &'static str {
        match self {
            Self::Frame => "Frame size",
            Self::Phone => "Phone",
            Self::Tablet => "Tablet",
            Self::Desktop => "Desktop",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Frame => "frame",
            Self::Phone => "phone",
            Self::Tablet => "tablet",
            Self::Desktop => "desktop",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::OPTIONS.into_iter().find(|device| device.key() == key)
    }

    /// Infer a device for frames without hardware metadata. Small labels keep their own size.
    pub fn for_screen(width: f32, height: f32) -> Self {
        if width < 240.0 || height < 300.0 {
            Self::Frame
        } else if width <= 600.0 {
            Self::Phone
        } else if width <= 1100.0 {
            Self::Tablet
        } else {
            Self::Desktop
        }
    }

    pub fn size(self) -> Option<(f32, f32)> {
        match self {
            Self::Frame => None,
            Self::Phone => Some((402.0, 874.0)),
            Self::Tablet => Some((820.0, 1180.0)),
            Self::Desktop => Some((1440.0, 900.0)),
        }
    }

    /// The browser shell, HTML frame and reference image must agree on the viewport.
    pub fn viewport(self, element: Option<&crate::ElementNode>) -> (f32, f32) {
        let length = |name, fallback| {
            element
                .and_then(|e| e.styles.get(name))
                .and_then(|value| value.split("!important").next()?.trim().strip_suffix("px"))
                .and_then(|value| value.parse::<f32>().ok())
                .filter(|value| value.is_finite() && *value >= 1.0)
                .unwrap_or(fallback)
        };
        if self == Self::Phone {
            if let Some(phone) = element.and_then(|e| crate::frames::DeviceFrame::phone_from_attributes(&e.attributes)) {
                return phone.preset.screen_size(length("width", phone.preset.width as f32));
            }
            let width = length("width", 0.);
            if Self::for_screen(width.round(), length("height", 0.).round()) == Self::Phone {
                return crate::frames::IPHONE_18_PRO.screen_size(width);
            }
        }
        self.size().unwrap_or_else(|| {
            let axis = |key, fallback| length(key, fallback).min(4096.).round();
            (axis("width", 1440.), axis("height", 900.))
        })
    }

    pub fn apply(self, element: &mut crate::ElementNode) {
        let size = self.viewport(Some(element));
        self.apply_viewport(element, size);
    }

    /// Apply a viewport already measured by the layout engine or the browser shell.
    pub fn apply_viewport(self, element: &mut crate::ElementNode, (width, height): (f32, f32)) {
        if self == Self::Frame { return; }
        if self == Self::Phone {
            element.styles.insert("overflow-x".into(), "hidden !important".into());
            element.styles.insert("overflow-y".into(), "scroll !important".into());
        }
        for (key, value) in [
            ("width", format!("{width}px")),
            ("height", format!("{height}px")),
            ("min-width", "0".into()),
            ("min-height", "0".into()),
            ("max-width", "none".into()),
            ("max-height", "none".into()),
            ("box-sizing", "border-box".into()),
        ] {
            element
                .styles
                .insert(key.into(), format!("{value} !important"));
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Interaction {
    pub id: String,
    pub trigger: Trigger,
    pub action: Action,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum Trigger {
    Click,
    HoverIn,
    HoverOut,
    Press,
    Release,
    Focus,
    Blur,
    KeyDown { key: String },
    AfterDelay { ms: u32 },
    ScrollInto,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum Action {
    Navigate {
        frame: NodeId,
        #[serde(default)]
        transition: Transition,
    },
    Back,
    SetAttribute {
        target: NodeId,
        name: String,
        value: Option<String>,
    },
    SetVariant {
        instance: NodeId,
        prop: String,
        value: String,
    },
    ToggleClass {
        target: NodeId,
        class: String,
    },
    SetVariableMode {
        mode: String,
    },
    PlayAnimation {
        target: NodeId,
        name: String,
    },
    OpenUrl {
        url: String,
    },
    ScrollTo {
        target: NodeId,
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Transition {
    #[default]
    Instant,
    Dissolve,
    Slide,
    Push,
}

impl Action {
    pub fn target_mut(&mut self) -> Option<&mut NodeId> {
        match self {
            Self::Navigate { frame, .. } => Some(frame),
            Self::SetVariant { instance, .. } => Some(instance),
            Self::SetAttribute { target, .. }
            | Self::ToggleClass { target, .. }
            | Self::PlayAnimation { target, .. }
            | Self::ScrollTo { target } => Some(target),
            _ => None,
        }
    }
}

/// Attribute actions are limited to state. Resource URLs and event handlers are never actions.
pub fn state_attribute(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    !lower.starts_with("data-sheet-")
        && (lower.starts_with("data-")
            || lower.starts_with("aria-")
            || matches!(
                lower.as_str(),
                "open" | "hidden" | "checked" | "disabled" | "value"
            ))
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
}

pub fn web_url(url: &str) -> bool {
    !url.chars().any(|c| c.is_control() || c.is_whitespace())
        && ["https://", "http://", "mailto:"].iter().any(|prefix| {
            url.strip_prefix(prefix)
                .is_some_and(|tail| !tail.is_empty())
        })
}

fn token(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 160
        && !value.chars().any(|c| c.is_whitespace() || c.is_control())
}

pub fn validate(interactions: &[Interaction]) -> Result<(), String> {
    if interactions.len() > 64 {
        return Err("An element can have up to 64 interactions.".into());
    }
    let mut ids = HashSet::new();
    for interaction in interactions {
        if !token(&interaction.id) || !ids.insert(&interaction.id) {
            return Err("Give each interaction a unique id without spaces.".into());
        }
        match &interaction.trigger {
            Trigger::AfterDelay { ms } if *ms > 3_600_000 => {
                return Err("Use a delay of one hour or less.".into());
            }
            Trigger::KeyDown { key } if key.is_empty() || key.len() > 64 => {
                return Err("Use a nonempty key name.".into());
            }
            _ => {}
        }
        match &interaction.action {
            Action::SetAttribute { name, value, .. }
                if !state_attribute(name)
                    || value.as_ref().is_some_and(|value| value.len() > 4096) =>
            {
                return Err("Use a state attribute such as aria-expanded or data-state, with a value under 4096 bytes.".into());
            }
            Action::SetVariant { prop, value, .. }
                if !crate::components::valid_prop_name(prop)
                    || !token(value)
                    || !state_attribute(&crate::components::data_attribute(prop)) =>
            {
                return Err("Pass a valid component variant property and option.".into());
            }
            Action::ToggleClass { class, .. } if !token(class) => {
                return Err("Pass one class name.".into());
            }
            Action::SetVariableMode { mode } | Action::PlayAnimation { name: mode, .. }
                if !token(mode) =>
            {
                return Err("Pass a nonempty mode or animation name without spaces.".into());
            }
            Action::OpenUrl { url } if !web_url(url) || url.len() > 4096 => {
                return Err("Use an HTTP, HTTPS or mailto URL.".into());
            }
            _ => {}
        }
    }
    Ok(())
}

pub(crate) const MAX_ENCODED_BYTES: usize = 320_000;

pub fn decode(raw: &str) -> Option<Vec<Interaction>> {
    if raw.len() > MAX_ENCODED_BYTES {
        return None;
    }
    let interactions = serde_json::from_str::<Vec<Interaction>>(raw).ok()?;
    validate(&interactions).ok()?;
    Some(interactions)
}

/// Remap in-subtree targets when a duplicate or a component instance gets fresh ids.
pub fn remap_element(
    element: &mut crate::ElementNode,
    clone_id: impl FnMut(&str) -> Option<NodeId>,
) {
    if let Some(json) = element.attributes.get(ATTRIBUTE).and_then(|raw| remap(raw, clone_id)) {
        element.attributes.insert(ATTRIBUTE.into(), json);
    }
}

/// Encoded interactions with other targets, or `None` when they keep the ones they have.
pub(crate) fn remap(raw: &str, mut clone_id: impl FnMut(&str) -> Option<NodeId>) -> Option<String> {
    let mut list = decode(raw)?;
    let mut remapped = false;
    for item in &mut list {
        if let Some(target) = item.action.target_mut()
            && let Some(copy) = clone_id(target)
            && *target != copy
        {
            *target = copy;
            remapped = true;
        }
    }
    serde_json::to_string(&list).ok().filter(|_| remapped)
}

impl crate::Document {
    pub fn interactions(&self, id: &str) -> Vec<Interaction> {
        self.element(id)
            .and_then(|e| e.attributes.get(ATTRIBUTE))
            .and_then(|raw| decode(raw))
            .unwrap_or_default()
    }
}
