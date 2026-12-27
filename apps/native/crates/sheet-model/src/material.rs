//! A material belongs to the design, independent of the window hosting the editor.
//! Keep the authoring vocabulary and the browser fallback in sync with the canvas.

pub const PROPERTY: &str = "-sheet-material";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    LiquidGlass,
    ClearGlass,
    Window,
    Sidebar,
    Popover,
}

impl Kind {
    pub const ALL: [Self; 5] = [Self::LiquidGlass, Self::ClearGlass, Self::Window, Self::Sidebar, Self::Popover];

    pub fn name(self) -> &'static str {
        match self {
            Self::LiquidGlass => "liquid-glass",
            Self::ClearGlass => "liquid-glass-clear",
            Self::Window => "vibrancy",
            Self::Sidebar => "vibrancy-sidebar",
            Self::Popover => "vibrancy-popover",
        }
    }

    pub fn glass(self) -> bool {
        matches!(self, Self::LiquidGlass | Self::ClearGlass)
    }

    /// Gaussian sigma in design pixels, before zoom and screen scale.
    pub fn blur(self) -> f32 {
        match self {
            Self::LiquidGlass => 6.,
            Self::ClearGlass => 1.,
            Self::Window => 28.,
            Self::Sidebar => 36.,
            Self::Popover => 22.,
        }
    }

    pub fn saturation(self) -> f32 {
        match self {
            Self::LiquidGlass => 1.35,
            Self::ClearGlass => 1.1,
            Self::Window => 1.65,
            Self::Sidebar => 1.8,
            Self::Popover => 1.5,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Material {
    pub kind: Kind,
    pub dark: bool,
}

impl Material {
    /// `-sheet-material: <kind> [light | dark]?`. The default is fixed so a design
    /// keeps its appearance across themes, headless screenshots and other machines.
    pub fn parse(value: &str) -> Option<Self> {
        let mut words = value.split_ascii_whitespace();
        let name = words.next()?;
        let kind = Kind::ALL.into_iter().find(|k| name.eq_ignore_ascii_case(k.name()))?;
        let dark = match words.next() {
            None => false,
            Some(word) if word.eq_ignore_ascii_case("light") => false,
            Some(word) if word.eq_ignore_ascii_case("dark") => true,
            _ => return None,
        };
        words.next().is_none().then_some(Self { kind, dark })
    }

    pub fn css(self) -> String {
        if self.dark { format!("{} dark", self.kind.name()) } else { self.kind.name().to_owned() }
    }

    /// Base tint in straight sRGB, kept translucent even over a transparent stage.
    pub fn tint(self) -> [u8; 4] {
        match (self.kind, self.dark) {
            (Kind::LiquidGlass, false) => [255, 255, 255, 58],
            (Kind::LiquidGlass, true) => [18, 19, 24, 94],
            (Kind::ClearGlass, false) => [255, 255, 255, 16],
            (Kind::ClearGlass, true) => [12, 14, 20, 38],
            (Kind::Window, false) => [248, 248, 250, 164],
            (Kind::Window, true) => [28, 28, 31, 172],
            (Kind::Sidebar, false) => [240, 242, 247, 126],
            (Kind::Sidebar, true) => [27, 29, 34, 138],
            (Kind::Popover, false) => [255, 255, 255, 194],
            (Kind::Popover, true) => [38, 38, 42, 202],
        }
    }
}
