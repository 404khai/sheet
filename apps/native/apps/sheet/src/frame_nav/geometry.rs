//! Where the frame navigator goes. The toolbar stays put, so the corner takes whatever room is
//! left beside it, and moves above it when there is none. Everything is in canvas points.

/// The floating toolbar, 16 points above the canvas's bottom edge.
const TOOLBAR: [f32; 2] = [306., 48.];
const EDGE: f32 = 16.;
/// Clear space between two floating controls.
pub(crate) const GAP: f32 = 10.;
const ZOOM: f32 = 120.;
/// The agents beside zoom scroll in no less than this.
const TRAY: f32 = 34.;
/// A row of controls above the toolbar, and the gap under it.
const ROW: f32 = 50.;
const REST: f32 = 20.;
/// Height of the scrubber, which matches zoom.
pub(crate) const HEIGHT: f32 = 40.;
const MOST_TICKS: usize = 13;
const PITCH: [f32; 2] = [12., 16.];
/// Everything in the full scrubber but its ticks and count: padding, Fit, two rules, two arrows.
const FULL: f32 = 112.;
/// Two arrows and the padding.
const COMPACT: f32 = 66.;
/// Below this the full scrubber has no useful run of ticks.
const FULL_FROM: f32 = 208.;

/// From the scrubber's top edge to the preview above it.
pub(crate) const PREVIEW_GAP: f32 = 11.;
/// Preview padding, metadata and radar, without the artwork.
const PREVIEW_BODY: f32 = 80.;
const LEAST_ART: f32 = 40.;

/// The canvas and what else is on it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Canvas {
    /// Zoom sits at the bottom right and the toolbar never shifts: everywhere but macOS.
    pub flat: bool,
    pub width: f32,
    pub height: f32,
    /// Docked panels with their gutters, 0 while closed.
    pub layers: f32,
    pub inspector: f32,
    /// The inspector floating over the canvas on macOS.
    pub floating: Option<f32>,
    pub rulers: bool,
    /// Presence buttons beside zoom.
    pub agents: f32,
    /// How far down the controls along the top reach.
    pub top: f32,
}

/// How the bottom of the canvas is shared.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Dock {
    pub scrubber: Option<Scrubber>,
    pub stack_zoom: bool,
    /// Room for the presence buttons.
    pub tray: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Scrubber {
    pub x: f32,
    pub bottom: f32,
    pub width: f32,
    /// Arrows and the count, without ticks.
    pub compact: bool,
    pub ticks: usize,
    pub pitch: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Preview {
    pub width: f32,
    /// 0 when only the metadata and radar fit.
    pub art: f32,
}

impl Dock {
    /// Rows of controls above the toolbar, which a message has to clear.
    pub fn rows(&self) -> usize {
        let scrubber = self.scrubber.map_or(0, |s| ((s.bottom - REST) / ROW).round() as usize);
        scrubber.max(usize::from(self.stack_zoom))
    }

    /// How much of the canvas's bottom edge the rows above the toolbar take from a frame that
    /// is brought into view.
    pub fn covered(&self) -> f32 {
        self.rows() as f32 * ROW
    }
}

impl Canvas {
    const fn gutter(&self) -> f32 { if self.flat { 10. } else { 8. } }

    /// Left edge of the toolbar. On macOS it is centred on the window until a panel is in the way.
    fn toolbar(&self) -> f32 {
        let room = (self.width - TOOLBAR[0] - 16.).max(0.);
        let offset = if self.flat { 0. } else { (self.inspector - self.layers).clamp(-room, room) };
        (self.width + offset - TOOLBAR[0]) * 0.5
    }

    pub fn left(&self) -> f32 {
        EDGE + self.ruler()
    }

    fn ruler(&self) -> f32 {
        if self.rulers { crate::guides::RULER_SIDE } else { 0. }
    }

    /// The right edge for something at the height of a floating inspector.
    fn right(&self, inset: f32) -> f32 {
        self.floating.map_or(self.width - inset, |w| self.width - 10. - w - GAP)
    }

    fn both_panels(&self) -> bool {
        self.layers > 0. && (self.inspector > 0. || self.floating.is_some())
    }

    /// `count` is the width of the frame count in the full and compact scrubber.
    pub fn dock(&self, frames: usize, count: [f32; 2]) -> Dock {
        let toolbar = self.toolbar();
        let tray = self.agents.min((self.width - 150.).max(TRAY));
        let zoom = ZOOM + if self.agents > 0. { 8. + tray } else { 0. };
        let beside_zoom = self.width - EDGE - (toolbar + TOOLBAR[0]) - GAP;
        let stack_zoom = self.flat
            && (self.width < TOOLBAR[0] + 2. * (ZOOM + EDGE + self.gutter() + self.agents) || beside_zoom < zoom);
        let mut dock = Dock { scrubber: None, stack_zoom, tray: self.width - 150. };
        if frames < 2 { return dock; }

        let x = self.left();
        let available = toolbar - x - GAP;
        let room = available - FULL - count[0];
        let fit = (room / PITCH[0]).floor().max(0.) as usize;
        let compact = available < FULL_FROM || self.both_panels() || fit < 2;
        let ticks = if compact { 0 } else { frames.min(MOST_TICKS).min(fit) };
        let pitch = if compact { 0. } else { (room / ticks as f32).floor().clamp(PITCH[0], PITCH[1]) };
        let width = if compact { COMPACT + count[1] } else { FULL + count[0] + ticks as f32 * pitch };
        let mut scrubber = Scrubber { x, bottom: REST, width, compact, ticks, pitch };
        if available < width || compact && stack_zoom {
            scrubber.bottom += ROW + 4.;
            if stack_zoom {
                // Zoom took this row too. Its agents give way first, then the scrubber moves up.
                let left = self.width - EDGE - ZOOM - (x + width + GAP);
                let least = if self.agents > 0. { 8. + self.agents.min(TRAY) } else { 0. };
                if left < least { scrubber.bottom += ROW } else if self.agents > 0. { dock.tray = left - 8. }
            }
            // Beside a floating inspector, which reaches down past this row.
            scrubber.x = x.min(self.right(EDGE) - width).max(self.ruler() + 8.);
        }
        dock.scrubber = Some(scrubber);
        dock
    }

    /// The preview above the scrubber, smaller where the canvas is.
    pub fn preview(&self, scrubber: &Scrubber, art: bool) -> Preview {
        let short = self.height < 500.;
        let ideal = if short { 220. } else if self.width < 515. { 218. } else { 246. };
        let width = (self.right(EDGE) - scrubber.x).clamp(160., ideal);
        let full = if short { 78. } else { (width - 16.) * 9. / 14. };
        let room = self.height - scrubber.bottom - HEIGHT - PREVIEW_GAP - self.top - GAP - PREVIEW_BODY;
        let art = if art { full.min(room) } else { 0. };
        Preview { width, art: if art < LEAST_ART { 0. } else { art } }
    }

    /// The frame grid's `[left, top, width, height]`, above every control along the bottom.
    pub fn grid(&self, dock: &Dock, scrubber: &Scrubber) -> [f32; 4] {
        let left = self.ruler() + GAP;
        let right = self.right(GAP);
        let zoom = if dock.stack_zoom { REST + ROW + 4. + HEIGHT } else { 0. };
        let covered = (scrubber.bottom + HEIGHT).max(EDGE + TOOLBAR[1]).max(zoom);
        let width = (right - left).clamp(0., 458.);
        let top = self.top + GAP;
        [scrubber.x.min(right - width).max(left), top, width, (self.height - covered - GAP - top).max(0.)]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const COUNT: [f32; 2] = [64., 60.];

    fn canvas(flat: bool, width: f32) -> Canvas {
        Canvas { flat, width, height: 820., layers: 0., inspector: 0., floating: None, rulers: false, agents: 0., top: 46. }
    }

    fn overlap(a: [f32; 4], b: [f32; 4]) -> bool {
        a[0] < b[0] + b[2] - 0.01 && b[0] < a[0] + a[2] - 0.01 && a[1] < b[1] + b[3] - 0.01 && b[1] < a[1] + a[3] - 0.01
    }

    /// `[x, y, w, h]` from the bottom up of everything along the canvas's bottom edge.
    fn boxes(c: &Canvas, dock: &Dock) -> Vec<(&'static str, [f32; 4])> {
        let mut out = vec![("toolbar", [c.toolbar(), EDGE, TOOLBAR[0], TOOLBAR[1]])];
        if let Some(s) = dock.scrubber { out.push(("scrubber", [s.x, s.bottom, s.width, HEIGHT])); }
        if c.flat {
            let tray = if c.agents > 0. { 8. + c.agents.min(dock.tray.max(TRAY)) } else { 0. };
            let bottom = if dock.stack_zoom { 74. } else { 20. };
            out.push(("zoom", [c.width - EDGE - ZOOM - tray, bottom, ZOOM + tray, HEIGHT]));
        }
        if let Some(w) = c.floating { out.push(("inspector", [c.width - 10. - w, 76., w, c.height])); }
        out
    }

    #[test]
    fn nothing_along_the_bottom_ever_overlaps() {
        for flat in [false, true] {
            for rulers in [false, true] {
                for agents in [0., 34., 154.] {
                    for (layers, inspector, floating) in [(0., 0., None), (268., 0., None), (0., 296., None), (268., 296., None), (0., 0., Some(288.)), (268., 0., Some(272.))] {
                        if flat && floating.is_some() { continue; }
                        for total in [2, 10, 13, 14, 1000] {
                            for count in [COUNT, [96., 90.]] {
                                let least = if floating.is_some() { 624 } else { 322 };
                                for width in (least..1800).step_by(3) {
                                    let c = Canvas { rulers, agents, layers, inspector, floating, ..canvas(flat, width as f32) };
                                    let dock = c.dock(total, count);
                                    let all = boxes(&c, &dock);
                                    for (i, (a, ra)) in all.iter().enumerate() {
                                        for (b, rb) in &all[i + 1..] {
                                            assert!(!overlap(*ra, *rb), "{a} {ra:?} meets {b} {rb:?} in {c:?}");
                                        }
                                    }
                                    let s = dock.scrubber.expect("scrubber");
                                    assert!(s.x >= 0. && s.x + s.width <= c.width, "{s:?} leaves {c:?}");
                                    assert!(s.ticks <= MOST_TICKS && s.ticks <= total);
                                    assert!(s.compact || s.ticks >= 2 && (12. ..=16.).contains(&s.pitch));
                                    let p = c.preview(&s, true);
                                    let card = [s.x, s.bottom + HEIGHT + PREVIEW_GAP, p.width, PREVIEW_BODY + p.art];
                                    for (name, rect) in &all[1..] {
                                        if *name == "inspector" { assert!(!overlap(card, *rect), "preview {card:?} meets {name} in {c:?}"); }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn the_ticks_go_below_208_points_and_when_both_panels_are_open() {
        // The toolbar's left edge is (C - 306) / 2, and the scrubber starts 16 in, 10 short of it.
        let at = |available: f32| canvas(true, 2. * (available + 26.) + 306.);
        assert!(at(207.9).dock(12, COUNT).scrubber.expect("shown").compact);
        assert!(at(208.).dock(12, [46., 46.]).scrubber.expect("shown").ticks > 0);
        let both = Canvas { layers: 268., inspector: 296., ..canvas(false, 1300.) };
        assert!(both.dock(12, COUNT).scrubber.expect("shown").compact);
        let layers = Canvas { inspector: 0., ..both };
        assert!(!layers.dock(12, COUNT).scrubber.expect("shown").compact);
    }

    #[test]
    fn a_wide_count_goes_compact_before_it_runs_out_of_ticks() {
        let c = canvas(true, 2. * (208. + 26.) + 306.);
        let s = c.dock(1000, [80., 74.]).scrubber.expect("shown");
        assert!(s.compact && s.ticks == 0);
    }

    #[test]
    fn a_wide_canvas_shows_thirteen_ticks_at_most() {
        for (total, ticks) in [(2, 2), (10, 10), (11, 11), (13, 13), (14, 13), (1000, 13)] {
            let s = canvas(true, 1600.).dock(total, COUNT).scrubber.expect("shown");
            assert_eq!((s.ticks, s.pitch, s.bottom), (ticks, 16., 20.));
            assert_eq!(s.width, 112. + 64. + ticks as f32 * 16.);
        }
        assert_eq!(canvas(true, 1600.).dock(1, COUNT).scrubber, None);
        assert_eq!(canvas(true, 1600.).dock(0, COUNT).scrubber, None);
    }

    #[test]
    fn both_stacked_pills_share_a_row_only_when_they_fit() {
        let s = |width, agents| {
            let c = Canvas { agents, ..canvas(true, width) };
            let dock = c.dock(12, COUNT);
            assert!(dock.stack_zoom);
            (dock.scrubber.expect("shown").bottom, dock.tray, dock.rows())
        };
        assert_eq!(s(560., 0.), (74., 410., 1));
        let (bottom, tray, rows) = s(430., 154.);
        assert_eq!((bottom, rows), (74., 1));
        assert!((34. ..154.).contains(&tray), "the agents scroll in what is left: {tray}");
        assert_eq!(s(324., 34.).0, 124., "the scrubber moves up rather than over zoom");
        assert_eq!(s(324., 34.).2, 2);
    }

    #[test]
    fn the_grid_stays_clear_of_the_panels_and_controls_around_it() {
        let c = Canvas { floating: Some(288.), rulers: true, ..canvas(false, 700.) };
        let dock = c.dock(12, COUNT);
        let [x, y, w, h] = c.grid(&dock, &dock.scrubber.expect("shown"));
        assert!(x >= 44. && x + w <= 700. - 10. - 288. - 10.);
        assert_eq!(y, 56.);
        assert!(y + h <= 820. - 64. - 10.);
        let wide = canvas(false, 1400.);
        let dock = wide.dock(12, COUNT);
        assert_eq!(wide.grid(&dock, &dock.scrubber.expect("shown"))[2], 458.);
    }

    #[test]
    fn a_short_canvas_gives_up_the_artwork_before_the_radar() {
        let s = canvas(true, 1400.).dock(12, COUNT).scrubber.expect("shown");
        let art = |height| Canvas { height, ..canvas(true, 1400.) }.preview(&s, true).art;
        assert!((art(820.) - 147.857).abs() < 0.01);
        assert_eq!(art(480.), 78.);
        assert_eq!(art(240.), 0.);
        assert_eq!(canvas(true, 1400.).preview(&s, false).art, 0.);
    }
}
