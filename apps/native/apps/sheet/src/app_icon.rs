use std::sync::OnceLock;

use rune::{El, Pixels, SurfaceFit, el};

use crate::App;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AppIcon {
    PitCrew,
    SketchClub,
    NightHike,
    PocketArcade,
    #[default]
    FieldKit,
}

impl AppIcon {
    pub const ALL: [Self; 5] = [Self::PitCrew, Self::SketchClub, Self::NightHike, Self::PocketArcade, Self::FieldKit];

    pub fn id(self) -> &'static str {
        match self {
            Self::PitCrew => "pit-crew",
            Self::SketchClub => "sketch-club",
            Self::NightHike => "night-hike",
            Self::PocketArcade => "pocket-arcade",
            Self::FieldKit => "field-kit",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::PitCrew => "Pit Crew",
            Self::SketchClub => "Sketch Club",
            Self::NightHike => "Night Hike",
            Self::PocketArcade => "Pocket Arcade",
            Self::FieldKit => "Field Kit",
        }
    }

    pub fn parse(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|icon| icon.id() == id)
    }

    fn png(self) -> &'static [u8] {
        match self {
            Self::PitCrew => include_bytes!("../icons/alternates/pit-crew.png"),
            Self::SketchClub => include_bytes!("../icons/alternates/sketch-club.png"),
            Self::NightHike => include_bytes!("../icons/alternates/night-hike.png"),
            Self::PocketArcade => include_bytes!("../icons/alternates/pocket-arcade.png"),
            Self::FieldKit => include_bytes!("../icons/icon.png"),
        }
    }

    pub fn view(self, size: f32) -> El {
        static CACHE: [OnceLock<Option<Pixels>>; AppIcon::ALL.len()] = [const { OnceLock::new() }; AppIcon::ALL.len()];
        let image = CACHE[self as usize].get_or_init(|| {
            image::load_from_memory(self.png())
                .map(|img| {
                    let rgba = img.thumbnail(256, 256).into_rgba8();
                    Pixels::from_rgba(rgba.width(), rgba.height(), rgba.into_raw())
                })
                .inspect_err(|e| eprintln!("Could not decode the {} icon: {e}", self.name()))
                .ok()
        });
        let tile = el().size(size, size).a11y_hidden();
        match image {
            Some(px) => tile.pixels_fit(px, SurfaceFit::Fit),
            None => tile,
        }
    }

    pub fn apply(self) -> Result<(), String> {
        match self {
            #[cfg(target_os = "macos")]
            Self::FieldKit => {
                let bundled = std::env::current_exe().is_ok_and(|exe| {
                    exe.ancestors().nth(2).is_some_and(|dir| dir.ends_with("Contents") && dir.join("Info.plist").is_file())
                });
                if bundled {
                    rune::set_app_icon_choice(rune::AppIcon::Bundle)
                } else {
                    // 256 px from icon.icns, all the Dock shows; its 1024 px image decodes to 12 MB.
                    rune::set_app_icon(include_bytes!("../icons/dock.png").as_slice())
                }
            }
            #[cfg(target_os = "windows")]
            Self::FieldKit => {
                rune::set_app_icon_resource(1);
                Ok(())
            }
            #[cfg(target_os = "linux")]
            Self::FieldKit => rune::set_app_icon(include_bytes!("../icons/linux/256.png").as_slice()),
            _ => rune::set_app_icon(self.png()),
        }
    }
}

impl App {
    pub fn choose_app_icon(&mut self, choice: AppIcon) {
        if choice == self.prefs.app_icon {
            return;
        }
        if !self.headless {
            if let Err(error) = choice.apply() {
                if let Some(settings) = &mut self.settings {
                    settings.messages = vec![format!("Could not switch to {} ({error}). Try another icon.", choice.name())];
                }
                return;
            }
            #[cfg(any(target_os = "windows", target_os = "linux"))]
            if let Some(window) = self.window.as_ref().and_then(rune::WindowHandle::native_window) {
                let icons = rune_host::platform::app_icon::with_icon(Default::default());
                window.set_window_icon(icons.window_icon);
                #[cfg(target_os = "windows")]
                {
                    use rune_window::platform::windows::WindowExtWindows;
                    window.set_taskbar_icon(icons.windows.taskbar_icon);
                }
            }
        }
        if let Some(settings) = &mut self.settings {
            settings.messages.clear();
        }
        self.set_prefs(|prefs| prefs.app_icon = choice);
    }
}
