use super::{GapGuide, Guide, Snapping};

fn snapping(rect: [f32; 4], targets: &[[f32; 4]]) -> Snapping {
    Snapping { rect, siblings: targets.to_vec(), ..Default::default() }
}

#[test]
fn an_edge_within_reach_catches_and_draws_one_guide_across_both_boxes() {
    let mut snap = snapping([0., 200., 50., 50.], &[[100., 0., 80., 40.]]);
    assert_eq!(snap.apply([96., 0.], 6., None), [100., 0.]);
    assert_eq!(snap.guides, [Guide { vertical: true, at: 100., from: 0., to: 250. }]);
}

#[test]
fn centres_catch_each_other_on_whole_points() {
    let mut snap = snapping([0., 0., 51., 20.], &[[100., 100., 100., 100.]]);
    let moved = snap.apply([123., 138.], 3., None);
    // Exactly centred would be x = 124.5, which layout cannot draw.
    assert_eq!(moved, [125., 140.]);
    assert_eq!(snap.guides.len(), 2);
}

#[test]
fn boxes_abut_but_a_centre_ignores_an_edge() {
    let target = [[100., 0., 100., 100.]];
    let mut snap = snapping([0., 300., 40., 40.], &target);
    // Its right edge meets the target's left edge.
    assert_eq!(snap.apply([58., 0.], 6., None), [60., 0.]);
    // Its centre over the target's left edge is not an alignment.
    assert_eq!(snap.apply([80., 0.], 6., None), [80., 0.]);
    assert!(snap.guides.is_empty());
}

#[test]
fn the_nearest_line_wins_and_nothing_catches_out_of_reach() {
    let mut snap = snapping([0., 500., 10., 10.], &[[100., 0., 50., 50.], [103., 60., 50., 50.]]);
    assert_eq!(snap.apply([102., 0.], 6., None)[0], 103.);
    assert_eq!(snap.apply([30., 0.], 6., None), [30., 0.]);
}

#[test]
fn targets_on_one_line_share_a_guide() {
    let mut snap = snapping([0., 100., 30., 30.], &[[50., 0., 20., 20.], [50., 200., 60., 20.]]);
    snap.apply([49., 0.], 6., None);
    assert_eq!(snap.guides, [Guide { vertical: true, at: 50., from: 0., to: 220. }]);
}

#[test]
fn a_row_or_column_extends_by_its_existing_gap_in_either_direction() {
    let mut row = snapping([0., 10., 40., 20.], &[[56., 0., 40., 60.], [0., 0., 40., 60.]]);
    assert_eq!(row.apply([109., 0.], 6., None), [112., 0.]);
    assert_eq!(row.gaps, [
        GapGuide { vertical: false, at: 20., from: 40., to: 56. },
        GapGuide { vertical: false, at: 20., from: 96., to: 112. },
    ]);
    assert!(row.gaps.iter().all(|g| g.distance() == 16.));
    assert_eq!(row.apply([-54., 0.], 6., None), [-56., 0.]);
    assert_eq!(row.gaps[0], GapGuide { vertical: false, at: 20., from: -16., to: 0. });

    let mut column = snapping([10., 0., 20., 40.], &[[0., 0., 60., 40.], [0., 56., 60., 40.]]);
    assert_eq!(column.apply([0., 115.], 6., None), [0., 112.]);
    assert_eq!(column.gaps, [
        GapGuide { vertical: true, at: 20., from: 40., to: 56. },
        GapGuide { vertical: true, at: 20., from: 96., to: 112. },
    ]);
    assert_eq!(column.apply([0., -53.], 6., None), [0., -56.]);
    assert_eq!(column.gaps[0], GapGuide { vertical: true, at: 20., from: -16., to: 0. });
}

#[test]
fn a_middle_layer_splits_the_space_between_its_neighbours() {
    let mut snap = snapping([200., 10., 40., 20.], &[[0., 0., 40., 60.], [112., 0., 80., 60.]]);
    assert_eq!(snap.apply([-141., 0.], 6., None), [-144., 0.]);
    assert_eq!(snap.gaps, [
        GapGuide { vertical: false, at: 20., from: 40., to: 56. },
        GapGuide { vertical: false, at: 20., from: 96., to: 112. },
    ]);
    // An odd point left over cannot be split evenly in whole-point layout.
    let mut snap = snapping([200., 10., 40., 20.], &[[0., 0., 40., 60.], [113., 0., 80., 60.]]);
    assert_eq!(snap.apply([-141., 0.], 6., None), [-141., 0.]);
    assert!(snap.gaps.is_empty());
}

#[test]
fn a_label_on_a_card_neither_breaks_the_row_nor_measures_through_the_card() {
    let mut snap = snapping([0., 20., 60., 20.], &[
        [380., 0., 100., 80.], [390., 10., 30., 40.], [580., 0., 100., 80.],
    ]);
    assert_eq!(snap.apply([497., 0.], 6., None)[0], 500.);
    assert_eq!(snap.gaps, [
        GapGuide { vertical: false, at: 30., from: 480., to: 500. },
        GapGuide { vertical: false, at: 30., from: 560., to: 580. },
    ]);
    assert_eq!(snap.apply([217., 0.], 6., None)[0], 220.);
    assert_eq!(snap.gaps.iter().map(|g| g.distance()).collect::<Vec<_>>(), [100., 100.]);
    assert_eq!(snap.apply([467., 0.], 6., None)[0], 467.);
    assert!(snap.gaps.is_empty());
    assert_eq!(super::spacings(&snap.siblings, 0, 60.).len(), 3);
}

#[test]
fn shared_edges_define_one_gap_and_extensions_clear_the_widest_box() {
    let cards = [[380., 0., 100., 80.], [580., 0., 100., 80.]];
    let mut row = vec![cards[0], cards[0], cards[1], [580., 10., 30., 40.]];
    let starts = |row: &[_]| {
        let mut xs: Vec<_> = super::spacings(row, 0, 60.).into_iter().map(|s| s.start).collect();
        xs.sort_by(f32::total_cmp);
        xs
    };
    assert_eq!(starts(&row), [220., 500., 780.]);
    // The backdrop covers the shorter box on the shared edge, but the
    // forward extension would pass through it.
    row.push([100., 0., 550., 80.]);
    assert_eq!(starts(&row), [220., 500.]);
}

#[test]
fn a_backdrop_must_contain_the_whole_row_including_the_landing() {
    let row = [[100., 0., 700., 80.], [380., 0., 100., 80.], [580., 0., 100., 80.]];
    let mut snap = snapping([0., 20., 60., 20.], &row);
    for (x, expected) in [(497., 500.), (217., 220.), (777., 777.)] {
        assert_eq!(snap.apply([x, 0.], 6., None)[0], expected);
        assert_eq!(snap.gaps.len(), if x == expected { 0 } else { 2 });
    }

    // Obstruct just one band, in the measured space or on the landing itself.
    for (left, width, x) in [(465., 24., 500.), (510., 20., 500.), (330., 60., 220.), (205., 40., 220.)] {
        let mut targets = row.to_vec();
        targets.push([left, 20., width, 20.]);
        let mut snap = snapping([0., 20., 60., 20.], &targets);
        snap.apply([x, 0.], 6., None);
        assert!(snap.gaps.is_empty(), "obstacle at {left}: {:?}", snap.gaps);
        assert_eq!(snap.apply([x - 3., 35.], 6., None)[0], x);
        assert_eq!(snap.gaps.len(), 2);
    }
}

#[test]
fn spacing_can_catch_both_axes_and_measures_the_final_overlap() {
    let mut snap = snapping([0., 0., 40., 40.], &[
        [0., 100., 40., 70.], [56., 100., 40., 70.],
        [100., 0., 70., 40.], [100., 56., 70., 40.],
    ]);
    assert_eq!(snap.apply([110., 111.], 6., None), [112., 112.]);
    assert_eq!(snap.gaps, [
        GapGuide { vertical: false, at: 132., from: 40., to: 56. },
        GapGuide { vertical: false, at: 132., from: 96., to: 112. },
        GapGuide { vertical: true, at: 132., from: 40., to: 56. },
        GapGuide { vertical: true, at: 132., from: 96., to: 112. },
    ]);
}

#[test]
fn unrelated_rows_touching_boxes_and_parent_edges_do_not_define_gaps() {
    let pair = [[0., 0., 40., 60.], [56., 0., 40., 60.]];
    let mut snap = snapping([0., 0., 40., 20.], &pair);
    for y in [60., 100., 58.] {
        // At 58 the perpendicular edge catches, leaving the boxes just touching.
        assert_eq!(snap.apply([109., y], 6., None)[0], 109.);
        assert!(snap.gaps.is_empty());
    }
    let mut column = snapping([100., 0., 20., 40.], &[[0., 0., 60., 40.], [0., 56., 60., 40.]]);
    assert_eq!(column.apply([0., 109.], 6., None), [0., 109.]);
    assert!(column.gaps.is_empty());

    // The moving box overlaps both neighbours, but they don't overlap each other.
    let mut snap = snapping([0., 0., 40., 20.], &[pair[0], [56., 60., 40., 60.]]);
    assert_eq!(snap.apply([109., 50.], 6., None)[0], 109.);
    assert!(snap.gaps.is_empty());
    let mut snap = snapping([0., 0., 40., 20.], &pair[..1]);
    snap.parent = Some(pair[1]);
    assert_eq!(snap.apply([109., 10.], 6., None)[0], 109.);
    assert!(snap.gaps.is_empty());
    for gap in [-1., 0., 0.5] {
        let mut snap = snapping([0., 10., 40., 20.], &[pair[0], [40. + gap, 0., 40., 60.]]);
        snap.apply([80. + 2. * gap, 0.], 6., None);
        assert!(snap.gaps.is_empty());
    }
}

#[test]
fn a_tall_selection_uses_the_closest_gap_across_rows_and_never_skips_an_intervening_card() {
    let mut snap = snapping([0., 0., 40., 90.], &[
        [0., 0., 40., 40.], [56., 0., 40., 40.],
        [4., 50., 40., 40.], [59., 50., 40., 40.],
    ]);
    // Both rows overlap the selection. The upper one lands at 112, the lower one at 114.
    assert_eq!(snap.apply([111., 0.], 6., None)[0], 112.);
    assert_eq!(snap.gaps[0].at, 20.);
    assert_eq!(snap.apply([115., 0.], 6., None)[0], 114.);
    assert_eq!(snap.gaps[0].at, 70.);

    let mut blocked = snapping([0., 10., 40., 20.], &[
        [0., 0., 40., 60.], [56., 0., 40., 60.], [100., 0., 24., 60.],
    ]);
    assert_eq!(blocked.apply([109., 0.], 6., None)[0], 109.);
    assert!(blocked.gaps.is_empty());
}

#[test]
fn closest_catch_wins_with_stable_line_priority_on_ties() {
    let mut snap = snapping([0., 10., 40., 20.], &[
        [0., 0., 40., 60.], [56., 0., 40., 60.], [118., 150., 80., 20.],
    ]);
    for (x, expected) in [(114., 112.), (115., 118.), (116., 118.), (115., 118.)] {
        assert_eq!(snap.apply([x, 0.], 6., None)[0], expected);
        assert_eq!(snap.gaps.len(), if expected == 112. { 2 } else { 0 });
        assert_eq!(snap.guides.len(), usize::from(expected == 118.));
    }
    // A coincident alignment and gap should show both.
    let mut snap = snapping([0., 10., 40., 20.], &[
        [0., 0., 40., 60.], [56., 0., 40., 60.], [112., 150., 80., 20.],
    ]);
    assert_eq!(snap.apply([110., 0.], 6., None)[0], 112.);
    assert_eq!(snap.guides.len(), 1);
    assert_eq!(snap.gaps.len(), 2);
    // Compare the rounded alignment landing (117), not the unrounded centre (116.5),
    // against the closer spacing landing (112).
    let mut rounded = snapping([0., 10., 40., 20.], &[
        [0., 0., 40., 60.], [56., 0., 40., 60.], [96., 150., 81., 20.],
    ]);
    let zoom = 0.77_f32;
    assert_eq!(rounded.apply([88. / zoom, 0.], super::REACH / zoom, None)[0], 112.);
    assert_eq!(rounded.gaps.len(), 2);
    assert!(rounded.guides.is_empty());
}

#[test]
fn fractional_zoom_keeps_both_badges_on_a_coincident_centre_or_edge() {
    for (other, line) in [([92., 150., 80., 20.], 132.), ([72., 150., 80., 20.], 152.)] {
        let mut snap = snapping([0., 10., 40., 20.], &[
            [0., 0., 32., 60.], [56., 0., 32., 60.], other,
        ]);
        for zoom in [0.62, 0.77, 0.8437] {
            let centre = 112. * zoom;
            for px in (centre - super::REACH).ceil() as i32..=(centre + super::REACH).floor() as i32 {
                assert_eq!(snap.apply([px as f32 / zoom, 0.], super::REACH / zoom, None)[0], 112.);
                assert_eq!(snap.guides, [Guide { vertical: true, at: line, from: 10., to: 170. }]);
                assert_eq!(snap.gaps.len(), 2, "line {line}, zoom {zoom}, screen x {px}");
            }
        }
    }
}

#[test]
fn selected_siblings_snap_by_their_union_not_the_held_box_or_its_contents() {
    let mut app = crate::App::init_at(":memory:".into(), true);
    app.create();
    app.with_editor(|ed, db| {
        ed.add_rect(db, [20., 20., 600., 400.]);
        ed.add_rect(db, [60., 80., 40., 60.]);
        ed.add_rect(db, [116., 80., 40., 60.]);
        ed.add_rect(db, [340., 90., 40., 20.]);
        ed.add_rect(db, [400., 90., 40., 20.]);
        ed.add_rect(db, [350., 95., 12., 10.]);
        let mut ids = ed.index.children(&ed.doc.roots[0]).to_vec();
        let child = ids.pop().expect("child");
        ed.move_layer(db, &child, Some((&ids[2], sheet_model::pages::DropZone::Inside)));
        assert_eq!(ed.index.children(&ids[2]), [child]);
        ed.select(Some(ids[2].clone()));
        ed.select_pointer(ids[3].clone(), true);
        for held in &ids[2..] {
            let super::Gesture::Moving { mut snap, .. } = ed.begin_move(held, [0., 0.]) else { panic!("moving") };
            assert_eq!(snap.rect, [340., 90., 100., 20.]);
            assert_eq!(snap.siblings, [[60., 80., 40., 60.], [116., 80., 40., 60.]]);
            assert_eq!(snap.parent, Some([20., 20., 600., 400.]));
            // Left edge, sibling centre, frame centre, then extend the row.
            assert_eq!(snap.apply([-277., 0.], 6., None)[0], -280.);
            assert_eq!(snap.apply([-251., 0.], 6., None)[0], -254.);
            assert_eq!(snap.apply([-67., 0.], 6., None)[0], -70.);
            assert_eq!(snap.apply([-165., 0.], 6., None)[0], -168.);
            assert_eq!(snap.gaps, [
                GapGuide { vertical: false, at: 100., from: 100., to: 116. },
                GapGuide { vertical: false, at: 100., from: 156., to: 172. },
            ]);
        }
    });
}

#[test]
fn spacing_respects_screen_slop_reach_and_live_modifiers() {
    use rune::Mods;
    let mut app = crate::App::init_at(":memory:".into(), true);
    app.create();
    app.with_editor(|ed, db| {
        ed.add_page(db);
        ed.add_rect(db, [0., 0., 40., 60.]);
        ed.add_rect(db, [56., 0., 40., 60.]);
        ed.add_rect(db, [107., 10., 40., 20.]);
        ed.set_camera([0., 0.], 2.);
        ed.gesture = ed.begin_move(ed.selected.as_deref().expect("layer"), [0., 0.]);
        let preview = |ed: &super::Editor| {
            let super::Gesture::Moving { moved, snap, .. } = &ed.gesture else { panic!("moving") };
            (*moved, snap.gaps.len())
        };
        let steer = |ed: &mut super::Editor, dx| {
            let pointer = super::MovePointer { travel: [dx, 0.], ..Default::default() };
            ed.steer_move(pointer, Mods::NONE).1
        };
        assert!(!steer(ed, super::SLOP));
        assert_eq!(preview(ed), ([1.5, 0.], 0));
        assert!(!steer(ed, 17.));
        assert!(steer(ed, 16.));
        for free in [Mods::CMD, Mods::CTRL] {
            assert_eq!(preview(ed), ([5., 0.], 2));
            ed.drag_modifiers(free);
            assert_eq!(preview(ed), ([8., 0.], 0));
            assert!(!ed.snap_guides_showing());
            ed.drag_modifiers(Mods::NONE);
            assert!(ed.snap_guides_showing());
        }
        assert!(steer(ed, 17.), "clear the last pair on leaving");
        assert!(!ed.snap_guides_showing());
    });
}

#[test]
fn zoomed_in_a_centre_that_cannot_be_drawn_is_not_claimed() {
    // At 16x, half a point is 8 screen points: far enough to see the guide miss.
    let reach = super::REACH / 16.;
    let mut snap = snapping([0., 0., 51., 20.], &[[100., 100., 100., 100.]]);
    assert_eq!(snap.apply([124.4, 0.], reach, None), [124.4, 0.]);
    assert!(snap.guides.is_empty());
    // An edge that whole points can meet still catches.
    assert_eq!(snap.apply([99.8, 0.], reach, None), [100., 0.]);
    assert_eq!(snap.guides.len(), 1);
}

#[test]
fn a_dragged_edge_snaps_to_a_target_edge_and_draws_one_guide() {
    let mut snap = snapping([0., 0., 50., 50.], &[[100., 0., 60., 60.]]);
    let (delta, lines) = snap.apply_resize([1, 0], [44., 0.], 6.);
    assert_eq!(delta, [50., 0.]);
    snap.guide_resize([1, 0], lines, Some([0., 0., 100., 50.]), 6.);
    assert_eq!(snap.guides, [Guide { vertical: true, at: 100., from: 0., to: 60. }]);
}

#[test]
fn a_left_edge_snaps_to_a_right_edge_and_a_centre_line_catches_an_edge() {
    let mut snap = snapping([200., 0., 50., 50.], &[[100., 0., 40., 40.]]);
    let (delta, lines) = snap.apply_resize([-1, 0], [-57., 0.], 6.);
    assert_eq!(delta, [-60., 0.]);
    snap.guide_resize([-1, 0], lines, Some([140., 0., 110., 50.]), 6.);
    assert_eq!(snap.guides, [Guide { vertical: true, at: 140., from: 0., to: 50. }]);

    let mut snap = snapping([0., 0., 50., 20.], &[[110., 100., 100., 100.]]);
    let (delta, lines) = snap.apply_resize([1, 0], [106., 0.], 6.);
    assert_eq!(delta, [110., 0.]);
    snap.guide_resize([1, 0], lines, Some([0., 0., 160., 20.]), 6.);
    assert_eq!(snap.guides, [Guide { vertical: true, at: 160., from: 0., to: 200. }]);
}

#[test]
fn a_corner_snaps_both_edges_and_catches_on_both_axes() {
    let mut snap = snapping([0., 0., 50., 50.], &[[100., 120., 60., 60.]]);
    let (delta, lines) = snap.apply_resize([1, 1], [48., 68.], 6.);
    assert_eq!(delta, [50., 70.]);
    snap.guide_resize([1, 1], lines, Some([0., 0., 100., 120.]), 6.);
    assert_eq!(snap.guides, [
        Guide { vertical: true, at: 100., from: 0., to: 180. },
        Guide { vertical: false, at: 120., from: 0., to: 160. },
    ]);
}

#[test]
fn a_snap_that_would_shrink_below_minimum_size_or_miss_the_line_is_ignored() {
    // Catching the target's right edge at 10 from a box starting at x=20 would need width -5.
    let snap = snapping([20., 0., 5., 5.], &[[0., 0., 10., 10.]]);
    assert_eq!(snap.apply_resize([1, 0], [-13., 0.], 6.), ([-13., 0.], [None; 2]));

    let snap = snapping([0., 0., 50., 50.], &[[100., 0., 60., 60.]]);
    assert_eq!(snap.apply_resize([1, 0], [30., 0.], 6.), ([30., 0.], [None; 2]));
}

#[test]
fn zoomed_in_a_centre_that_cannot_be_drawn_does_not_catch_a_resize() {
    let reach = super::REACH / 16.;
    let snap = snapping([0., 0., 50., 20.], &[[100., 100., 101., 100.]]);
    // The target centre is x=150.5; rounding the width can only land on 150 or 151.
    assert_eq!(snap.apply_resize([1, 0], [100.6, 0.], reach), ([100.6, 0.], [None; 2]));
}

#[test]
fn guides_are_not_siblings_and_dense_squares_never_win_over_lines_or_gaps() {
    let mut snap = snapping([0., 10., 40., 20.], &[[0., 0., 40., 60.], [56., 0., 40., 60.]]);
    snap.extra[0].squares.push(super::GridStep { origin: 0., step: 1., len: 500. });
    assert_eq!(snap.apply([109., 0.], 6., None)[0], 112.);
    assert_eq!(snap.gaps.len(), 2);
    assert_eq!(snap.apply([52., 0.], 6., None)[0], 56.);
    assert_eq!(snap.apply_resize([1, 0], [13., 0.], 6.).0[0], 16.);
    snap.extra[0].fixed = vec![156., 180.];
    assert_eq!(snap.apply([153., 0.], 6., None)[0], 156.);
    assert_eq!(snap.apply_resize([1, 0], [138., 0.], 6.).0[0], 140.);
    assert!(snap.gaps.is_empty());
    assert_eq!(snap.apply([241.3, 0.], 6., None)[0], 241.);
    assert_eq!(snap.apply_resize([1, 0], [241.3, 0.], 6.).0[0], 241.);
    assert_eq!(snap.apply([521.3, 0.], 6., None)[0], 521.3);
}

#[test]
fn visible_ruler_guides_snap_moves_and_resizes_without_creating_gaps() {
    use crate::{App, editor::Gesture};
    use sheet_db::guides::CanvasGuide;
    let mut app = App::init_at(":memory:".into(), true);
    app.create();
    app.with_editor(|ed, db| {
        ed.add_rect(db, [10., 30., 20., 20.]);
        let id = ed.selected.clone().expect("selected");
        ed.canvas_guides.insert(None, vec![
            CanvasGuide { vertical: true, at: 110. },
            CanvasGuide { vertical: true, at: 210. },
            CanvasGuide { vertical: false, at: 130. },
        ]);
        ed.rulers = false;
        assert_eq!(ed.snapping(&[&id]).apply([97., 97.], 6., None), [97., 97.]);
        ed.rulers = true;
        let mut snap = ed.snapping(&[&id]);
        assert_eq!(snap.apply([97., 97.], 6., None), [100., 100.]);
        assert!(snap.caught(0) && snap.caught(1));
        assert!(snap.siblings.is_empty() && snap.gaps.is_empty());
        assert_eq!(snap.apply([137., 0.], 6., None), [137., 0.]);
        assert!(snap.gaps.is_empty());
        assert_eq!(snap.apply([97., 0.], 6., Some(0)), [97., 0.]);
        let (delta, lines) = snap.apply_resize([1, 1], [78., 78.], 6.);
        assert_eq!(delta, [80., 80.]);
        snap.guide_resize([1, 1], lines, Some([10., 30., 100., 100.]), 6.);
        assert!(snap.caught(0) && snap.caught(1));
        ed.set_camera([0., 0.], 1.);
        ed.gesture = ed.begin_move(&id, [20., 40.]);
        let pointer = super::MovePointer { travel: [97., 97.], at: [117., 137.] };
        ed.steer_move(pointer, rune::Mods::NONE);
        assert!(ed.snap_guides_showing());
        for rulers in [false, true] {
            ed.rulers = rulers;
            ed.refresh_snap_lines(rune::Mods::NONE);
            assert_eq!(ed.snap_guides_showing(), rulers);
        }
        for mods in [rune::Mods { cmd: true, ..Default::default() }, rune::Mods { ctrl: true, ..Default::default() }] {
            ed.drag_modifiers(mods);
            assert!(!ed.snap_guides_showing());
            assert!(matches!(ed.gesture, Gesture::Moving { moved: [97., 97.], .. }));
            ed.drag_modifiers(rune::Mods::NONE);
            assert!(ed.snap_guides_showing());
        }
        ed.gesture = Gesture::Idle;
        ed.begin_resize([1, 1]);
        ed.preview_resize([78., 78.], false);
        assert!(ed.snap_guides_showing());
        ed.drag_modifiers(rune::Mods { ctrl: true, ..Default::default() });
        assert!(!ed.snap_guides_showing());
        ed.end_resize(db, true);
    });
}

#[test]
fn nested_layers_snap_to_the_enclosing_boards_whole_point_bands_on_any_page() {
    use sheet_db::frame_grids::{Grid, GridKind};
    let mut app = crate::App::init_at(":memory:".into(), true);
    app.create();
    app.with_editor(|ed, db| {
        for added in [false, true] {
            if added { ed.add_page(db); }
            ed.add_frame(db, 1440., 640., "Board");
            let board = ed.selected.clone().expect("frame");
            let [x, y, ..] = ed.displayed_rect(&board).expect("frame rect");
            ed.add_rect(db, [x + 30., y + 30., 24., 24.]);
            let id = ed.selected.clone().expect("layer");
            ed.group(db);
            assert_ne!(ed.doc.nodes[&id].parent_id(), Some(board.as_str()));
            ed.select(Some(id.clone()));
            let columns = Grid { kind: GridKind::Columns, ..Grid::default() };
            let rows = Grid { kind: GridKind::Rows, count: 6, ..Grid::default() };
            db.set_frame_grids(&ed.design.id, &board, &[columns, rows, Grid::default()]).expect("grids");
            ed.load_frame_grids(db);
            let mut snap = ed.snapping(&[&id]);
            assert_eq!(snap.extra[0].fixed.first(), Some(&x));
            assert_eq!(snap.extra[0].fixed[1], x + 102.);
            assert_eq!(snap.extra[1].fixed[1], y + 90.);
            assert_eq!(snap.extra[0].squares.len(), 1);
            let reach = super::REACH / 4.;
            assert_eq!(snap.apply([71., 59.], reach, None), [72., 60.]);
            assert!(snap.caught(0) && snap.caught(1));
            let (delta, lines) = snap.apply_resize([1, 1], [47., 35.], reach);
            assert_eq!(delta, [48., 36.]);
            snap.guide_resize([1, 1], lines, Some([x + 30., y + 30., 72., 60.]), reach);
            assert!(snap.caught(0) && snap.caught(1));
            ed.layout_grids = false;
            assert_eq!(ed.snapping(&[&id]).apply([71., 59.], reach, None), [71., 59.]);
            ed.layout_grids = true;
            ed.select(Some(board.clone()));
            assert!(ed.snapping(&[&board]).extra[0].fixed.is_empty());
        }
    });
}

#[test]
fn indexed_snapping_and_context_hits_match_the_full_sibling_walk() {
    use sheet_model::frames::{FrameSpec, frame_node};
    use crate::{App, editor::Editor};
    let mut app = App::init_at(":memory:".into(), true);
    let db = app.db.as_ref().expect("db");
    let id = db.create("Boards").expect("create").id;
    let mut doc = db.get(&id).expect("document").document;
    // Include a partial block and a partial group at the end of the page.
    for i in 0..1_113 {
        let node = frame_node(FrameSpec {
            parent: None, name: "Card", order: i as f64, width: 120., height: 75.,
            left: (i % 40 * 150) as f64, top: (i / 40 * 95) as f64,
        });
        doc.roots.push(node.id().to_owned());
        doc.nodes.insert(node.id().to_owned(), node);
    }
    let frames = doc.roots.clone();
    db.save(&id, &doc, 0).expect("save");
    app.open(&id);
    let ed = app.editor_mut().expect("editor");
    ed.viewport = [0., 0., 500., 380.];
    let direct = |ed: &Editor, skip: &str| {
        let [l, t, r, b] = ed.padded_view().expect("viewport");
        frames.iter().filter(|id| id.as_str() != skip)
            .filter_map(|id| ed.displayed_rect(id))
            .filter(|&[x, y, w, h]| x <= r && x + w >= l && y <= b && y + h >= t)
            .collect::<Vec<_>>()
    };
    for index in [0, 15, 16, 511, 512, 730, 1_023, 1_112] {
        let id = &frames[index];
        let [x, y, ..] = ed.displayed_rect(id).expect("frame");
        ed.set_camera([-x, -y], 1.);
        assert!(ed.sibling_candidates(None, ed.padded_view().expect("view")).is_some());
        assert_eq!(ed.snapping(&[id]).siblings, direct(ed, id));
        assert_eq!(ed.hits_at([x + 5., y + 5.]), std::slice::from_ref(id));
        assert_eq!(ed.zoom_limit_at([x + 5., y + 5.]), (500_f32 / 120.).max(380. / 75.));
    }
    // A transform may project a distant frame into the same hit point.
    app.with_editor(|ed, db| {
        ed.patch_styles(db, &frames[0], [("transform".to_owned(), Some("translateX(150px)".to_owned()))].into(), "Transform");
        assert_eq!(ed.hits_at([160., 10.]), [frames[1].clone(), frames[0].clone()]);
        ed.select_marquee(None, [150., 0., 120., 75.], false);
        assert!(ed.selection().eq(&frames[..2]));
        ed.select_marquee(None, [0., 0., 120., 75.], false);
        assert!(ed.selected.is_none(), "the transformed layer left its original box");
    });
}
