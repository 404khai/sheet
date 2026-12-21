//! The working mark: a 3×3 grid of dots that flickers in a dither pattern
//! while an agent works. It appears on the design's tab, its page row and the
//! frame being edited, so you can see where an agent is from anywhere in the window.

use rune::{Color, El, col, el, row};
use sheet_server::{Activity, presence::Phase};

/// A finished call keeps the mark on this long, so it holds steady across the
/// gaps between an agent's tool calls.
pub(super) const LINGER_MS: i64 = 2500;
/// How long one dither pattern stays on screen.
pub(crate) const STEP_MS: u64 = 110;
const PALETTE: [&str; 6] = ["#2ec5f0", "#4d6bfa", "#8b5cf6", "#d946ef", "#f97316", "#facc15"];

/// Whether `a` is still at work: running a call, or between calls.
pub(crate) fn working(a: &Activity, now: i64) -> bool {
    match a.phase {
        Phase::Running => true,
        Phase::Complete => now - a.at_ms < LINGER_MS,
        Phase::Failed => false,
    }
}

/// The pattern shown now. With reduced motion it holds still.
pub(crate) fn frame(reduced: bool) -> u64 {
    if reduced { 0 } else { sheet_db::now_ms().max(0) as u64 / STEP_MS }
}

fn mix(mut x: u64) -> u64 {
    x ^= x >> 33;
    x = x.wrapping_mul(0xff51_afd7_ed55_8ccd);
    x ^= x >> 33;
    x = x.wrapping_mul(0xc4ce_b9fe_1a85_ec53);
    x ^ (x >> 33)
}

/// Which of the nine cells are lit at `frame`, and in which palette colour.
/// At least two cells are always lit, so the mark never blinks out.
pub(crate) fn cells(seed: u64, frame: u64) -> [Option<usize>; 9] {
    let mut out = [None; 9];
    let a = (frame % 9) as usize;
    // A second cell, never the first one.
    let b = (a + 1 + ((frame * 4 + 3) % 8) as usize) % 9;
    for (i, cell) in out.iter_mut().enumerate() {
        let h = mix(seed ^ frame.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ (i as u64) << 56);
        if i == a || i == b || h % 100 < 30 {
            *cell = Some((h >> 8) as usize % PALETTE.len());
        }
    }
    out
}

/// A stable seed for a mark's key, so two marks on screen flicker differently.
pub(crate) fn seed(key: &str) -> u64 {
    key.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ b as u64).wrapping_mul(0x0100_0000_01b3))
}

/// A `size`-point square of dots.
pub(crate) fn dots(key: &str, size: f32, frame: u64) -> El {
    let dot = (size / 4.).max(1.5);
    let gap = ((size - 3. * dot) / 2.).max(0.5);
    let lit = cells(seed(key), frame);
    let mut grid = col().key(format!("dither/{key}")).size(size, size).gap(gap).inert().a11y_hidden();
    for r in 0..3 {
        let mut line = row().gap(gap);
        for c in 0..3 {
            let fill = lit[r * 3 + c]
                .map_or(Color::TRANSPARENT, |i| rune::color::hex(PALETTE[i]).unwrap_or(Color::WHITE));
            line = line.child(el().size(dot, dot).radius(dot / 2.).fill(fill));
        }
        grid = grid.child(line);
    }
    grid
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_pattern_lights_at_least_two_cells_and_changes_over_time() {
        let seed = seed("tab/design");
        let mut previous = None;
        let mut changed = 0;
        for frame in 0..200 {
            let lit = cells(seed, frame);
            assert!(lit.iter().flatten().count() >= 2, "frame {frame} went dark");
            assert!(lit.iter().flatten().all(|&i| i < PALETTE.len()));
            if previous.is_some_and(|p| p != lit) {
                changed += 1;
            }
            previous = Some(lit);
        }
        assert!(changed > 190, "the mark should flicker, it changed {changed} times");
    }

    #[test]
    fn a_finished_call_keeps_working_briefly() {
        use sheet_server::{Agent, AgentKind};
        let agent = Agent { session: "s".into(), kind: AgentKind::Codex, name: "Codex".into() };
        let at = |phase, at_ms| Activity {
            agent: agent.clone(), tool: "writeHtml".into(), node_ids: Vec::new(), at_ms, call: 1, phase, intent: None,
        };
        assert!(working(&at(Phase::Running, 0), 60_000));
        assert!(working(&at(Phase::Complete, 1000), 2000));
        assert!(!working(&at(Phase::Complete, 1000), 1000 + LINGER_MS));
        assert!(!working(&at(Phase::Failed, 1000), 1001));
    }
}
