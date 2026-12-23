use super::{Guide, Snapping};

fn snapping(rect: [f32; 4], targets: &[[f32; 4]]) -> Snapping {
    Snapping { rect, targets: targets.to_vec(), ..Default::default() }
}

#[test]
fn an_edge_within_reach_catches_and_draws_one_guide_across_both_boxes() {
    let mut snap = snapping([0., 200., 50., 50.], &[[100., 0., 80., 40.]]);
    assert_eq!(snap.apply([96., 0.], 6.), [100., 0.]);
    assert_eq!(snap.guides, [Guide { vertical: true, at: 100., from: 0., to: 250. }]);
}

#[test]
fn centres_catch_each_other_on_whole_points() {
    let mut snap = snapping([0., 0., 51., 20.], &[[100., 100., 100., 100.]]);
    let moved = snap.apply([123., 138.], 3.);
    // Exactly centred would be x = 124.5, which layout cannot draw.
    assert_eq!(moved, [125., 140.]);
    assert_eq!(snap.guides.len(), 2);
}

#[test]
fn boxes_abut_but_a_centre_ignores_an_edge() {
    let target = [[100., 0., 100., 100.]];
    let mut snap = snapping([0., 300., 40., 40.], &target);
    // Its right edge meets the target's left edge.
    assert_eq!(snap.apply([58., 0.], 6.), [60., 0.]);
    // Its centre over the target's left edge is not an alignment.
    assert_eq!(snap.apply([80., 0.], 6.), [80., 0.]);
    assert!(snap.guides.is_empty());
}

#[test]
fn the_nearest_line_wins_and_nothing_catches_out_of_reach() {
    let mut snap = snapping([0., 500., 10., 10.], &[[100., 0., 50., 50.], [103., 60., 50., 50.]]);
    assert_eq!(snap.apply([102., 0.], 6.)[0], 103.);
    assert_eq!(snap.apply([30., 0.], 6.), [30., 0.]);
}

#[test]
fn targets_on_one_line_share_a_guide() {
    let mut snap = snapping([0., 100., 30., 30.], &[[50., 0., 20., 20.], [50., 200., 60., 20.]]);
    snap.apply([49., 0.], 6.);
    assert_eq!(snap.guides, [Guide { vertical: true, at: 50., from: 0., to: 220. }]);
}

#[test]
fn zoomed_in_a_centre_that_cannot_be_drawn_is_not_claimed() {
    // At 16x, half a point is 8 screen points: far enough to see the guide miss.
    let reach = super::REACH / 16.;
    let mut snap = snapping([0., 0., 51., 20.], &[[100., 100., 100., 100.]]);
    assert_eq!(snap.apply([124.4, 0.], reach), [124.4, 0.]);
    assert!(snap.guides.is_empty());
    // An edge that whole points can meet still catches.
    assert_eq!(snap.apply([99.8, 0.], reach), [100., 0.]);
    assert_eq!(snap.guides.len(), 1);
}
