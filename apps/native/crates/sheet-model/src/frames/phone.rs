//! Phone hardware is presentation metadata. It adds no children, padding or hit targets.

use super::{DEVICE_ATTRIBUTE, DeviceFrame, DeviceKind::*, FramePreset};

/// A custom frame can be a phone screen even with no hardware attached.
#[inline]
pub fn phone_shaped(width: f32, height: f32) -> bool {
    (300. ..=500.).contains(&width) && height >= width * 1.5
}

impl FramePreset {
    /// Match native layout's pixel rounding and fit both axes inside the Play shell's limit.
    pub fn screen_size(self, width: f32) -> (f32, f32) {
        let width = f64::from(width).round().max(1.);
        let limit = 4096. / self.width.max(self.height);
        // A capped width can round down. Reading that width back must keep the same height.
        let scale = if width >= (self.width * limit).round() { limit } else { width / self.width };
        ((self.width * scale).round() as f32, (self.height * scale).round().max(1.) as f32)
    }
}

impl DeviceFrame {
    /// Identify an uncased mobile preset for Live and Expo. A landscape
    /// screen also needs its preset marker (older files kept only the name)
    /// because its dimensions alone can describe a desktop.
    pub fn mobile_preset(attrs: &crate::Props, width: f32, height: f32) -> Option<Self> {
        let name = attrs.get(super::SCREEN_PRESET_ATTRIBUTE).or_else(|| attrs.get(crate::NAME_ATTRIBUTE));
        super::FRAME_PRESET_GROUPS.iter()
            .filter(|group| matches!(group.id, "phone" | "tablet"))
            .flat_map(|group| group.presets)
            .find(|p| p.width as f32 == width && p.height as f32 == height
                && (height > width || name.is_some_and(|n| n == p.name)))
            .and_then(|p| p.mockup())
    }

    #[inline]
    pub fn is_mobile(self) -> bool {
        self.is_phone() || matches!(self.kind, IPad | IPadMini | PixelTablet | Surface)
    }

    pub fn is_phone(self) -> bool {
        matches!(self.kind, Island(_) | Notch | HomeButton | Duo | DuoOpen | Pixel | PixelFold)
    }

    pub fn phone_from_attributes(attributes: &crate::Props) -> Option<Self> {
        Self::by_id(attributes.get(DEVICE_ATTRIBUTE)?).filter(|device| device.is_phone())
    }

    pub fn android(self) -> bool {
        matches!(self.kind, Pixel | PixelFold | PixelTablet)
    }
}

/// Each override is a separate frame attribute so changing one never resets the others.
/// Missing attributes (including on existing mockups) use the device defaults.
pub mod status {
    use super::DeviceFrame;
    use crate::Props;

    pub const TIME: &str = "data-sheet-status-time";
    pub const BATTERY: &str = "data-sheet-status-battery";
    pub const SIGNAL: &str = "data-sheet-status-signal";
    pub const WIFI: &str = "data-sheet-status-wifi";
    pub const TONE: &str = "data-sheet-status-tone";

    pub fn attribute(key: &str) -> bool {
        matches!(key, TIME | BATTERY | SIGNAL | WIFI | TONE)
    }

    pub fn valid(key: &str, value: &str) -> bool {
        match key {
            TIME => value.split_once(':').is_some_and(|(h, m)| {
                (1..=2).contains(&h.len()) && m.len() == 2
                    && h.bytes().chain(m.bytes()).all(|b| b.is_ascii_digit())
                    && h.parse::<u8>().is_ok_and(|h| h < 24) && m.parse::<u8>().is_ok_and(|m| m < 60)
            }),
            BATTERY | SIGNAL => value.len() <= 3 && value.bytes().all(|b| b.is_ascii_digit())
                && value.parse::<u8>().is_ok_and(|n| n <= if key == BATTERY { 100 } else { 4 }),
            WIFI => matches!(value, "on" | "off"),
            TONE => matches!(value, "auto" | "light" | "dark"),
            _ => false,
        }
    }

    #[derive(Debug, PartialEq, Eq, serde::Serialize)]
    pub struct Bar<'a> {
        pub time: &'a str,
        pub battery: u8,
        pub signal: u8,
        pub wifi: bool,
        pub tone: &'a str,
    }

    impl DeviceFrame {
        pub fn status_bar(self, attributes: &Props) -> Bar<'_> {
            let get = |key| attributes.get(key).map(String::as_str).filter(|v| valid(key, v));
            Bar {
                time: get(TIME).unwrap_or(if self.android() { "9:30" } else { "9:41" }),
                battery: get(BATTERY).and_then(|v| v.parse().ok()).unwrap_or(100),
                signal: get(SIGNAL).and_then(|v| v.parse().ok()).unwrap_or(4),
                wifi: get(WIFI) != Some("off"),
                tone: get(TONE).unwrap_or("auto"),
            }
        }
    }
}
