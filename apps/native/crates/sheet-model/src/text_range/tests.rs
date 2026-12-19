use super::*;
use crate::{Transaction, html::Target};

fn paragraph(body: &str) -> (Document, String) {
    let blank = Document::empty("d", "Poster", 0.0);
    let html = format!("<style>:root{{--signal:#2248e8;--ink:#171717}}</style><p style='color:var(--ink)'>{body}</p>");
    let plan = blank.import_html(&html, Target::Append { parent: None }).expect("import");
    let doc = blank.apply(&Transaction::new("Import", plan.operations)).expect("apply").document;
    (doc, plan.roots[0].clone())
}

fn format(doc: &Document, id: &str, range: Range<usize>, style: (&str, &str)) -> (Document, Vec<String>) {
    let plan = doc.plan_text_range(id, TextRange::Graphemes(range), &[(style.0.into(), style.1.into())].into()).expect("plan");
    let result = doc.apply(&Transaction::new("Format", plan.operations)).expect("apply");
    let undo = result.document.apply(&result.inverse).expect("undo");
    assert_eq!(&undo.document, doc);
    assert_eq!(undo.document.apply(&undo.inverse).expect("redo").document, result.document);
    (result.document, plan.run_ids)
}

const SIGNAL: (&str, &str) = ("color", "var(--signal)");
const BOLD: (&str, &str) = ("font-weight", "700");

#[test]
fn signal_on_hall_is_editable_and_repeatable_by_run_or_paragraph() {
    let (doc, title) = paragraph("Radio Hall");
    let first = doc.index().children(&title)[0].clone();
    let (blue, spans) = format(&doc, &title, 6..10, SIGNAL);
    let hall = &spans[0];
    assert_eq!(blue.index().children(&title), &[first.clone(), hall.clone()]);
    assert_eq!(blue.element(hall).expect("run").styles["color"], SIGNAL.1);
    assert_eq!(blue.inline_text(hall).expect("word").text, "Hall");
    assert_eq!(blue.inline_text(&first).expect("space").text, "Radio ");
    assert_eq!(doc.nodes[&title], blue.nodes[&title]);
    assert_eq!(doc.variables(), blue.variables());
    let (bold, ids) = format(&blue, hall, 0..4, BOLD);
    assert_eq!(ids, spans);
    assert_eq!(blue.nodes.len(), bold.nodes.len());
    let styled = bold.element(hall).expect("still editable");
    assert_eq!(styled.styles[BOLD.0], BOLD.1);
    assert_eq!(styled.styles[SIGNAL.0], SIGNAL.1);
    let noop = bold.plan_text_range(&title, TextRange::Bytes(6..10), &[("font-weight".into(), "700".into())].into()).expect("same style");
    assert!(noop.operations.is_empty());
    let (partial, _) = format(&bold, &title, 7..9, ("color", "#fff"));
    assert_eq!(partial.inline_text(&title).expect("title").text, "Radio Hall");
    assert_eq!(partial.index().children(&title).len(), 4);
    for id in &partial.index().children(&title)[1..] {
        assert_eq!(partial.element(id).expect("flat span").styles["font-weight"], "700");
    }
}

#[test]
fn adjoining_edits_reuse_a_compatible_run_without_discarding_existing_ids() {
    let (doc, id) = paragraph("Radio Hall");
    let (mid, spans) = format(&doc, &id, 2..4, SIGNAL);
    let (more, updated) = format(&mid, &id, 4..5, SIGNAL);
    assert_eq!(spans, updated);
    assert_eq!(more.inline_text(&spans[0]).expect("merged").text, "dio");
    let (both, ids) = format(&more, &id, 1..2, SIGNAL);
    assert_eq!(spans, ids);
    assert_eq!(both.inline_text(&spans[0]).expect("merged").text, "adio");
    assert_eq!(both.inline_text(&id).expect("title").text, "Radio Hall");
    assert!(mid.nodes.keys().all(|id| both.nodes.contains_key(id)));
}

#[test]
fn repeated_overlapping_edits_keep_a_flat_run_per_distinct_piece() {
    let phrase = "א👩🏽‍🎤e\u{301} 🇮🇳Radio Hallب";
    let (mut doc, title) = paragraph(phrase);
    let mut expected = vec![(None, None); phrase.graphemes(true).count()];
    for i in 0..32 {
        let start = (i * 7) % expected.len();
        let end = start + 1 + (i * 3) % (expected.len() - start);
        let patch = [SIGNAL, BOLD, ("color", "#fff"), ("font-weight", "500")][i % 4];
        for (color, weight) in &mut expected[start..end] {
            if patch.0 == "color" { *color = Some(patch.1); } else { *weight = Some(patch.1); }
        }
        let (next, _) = format(&doc, &title, start..end, patch);
        let input = next.inline_text(&title).expect("title");
        assert_eq!(input.text, phrase);
        assert!(input.runs.len() <= expected.len());
        let mut actual = Vec::new();
        for (id, bytes) in input.runs {
            let parent = next.nodes[&id].parent_id().expect("parent");
            let styles = if parent == title {
                (None, None)
            } else {
                let run = next.element(parent).expect("span");
                assert_eq!(run.parent_id.as_ref(), Some(&title));
                (run.styles.get("color").map(String::as_str), run.styles.get("font-weight").map(String::as_str))
            };
            actual.extend(input.text[bytes].graphemes(true).map(|_| styles));
        }
        assert_eq!(actual, expected, "edit {i}");
        doc = next;
    }
}

#[test]
fn across_links_and_marks_keeps_authored_attributes_whitespace_and_other_variables() {
    let (doc, id) = paragraph("Radio <a href='/live'><span data-name='Hall' style='font-weight:500'>Hall</span></a><br> Live!");
    let index = doc.index();
    let children = index.children(&id);
    let mut whitespace = doc.plan_text_edit(&children[0], "Radio  ".into()).expect("trailing space");
    whitespace.extend(doc.plan_text_edit(&children[3], "  Live!".into()).expect("leading space"));
    let doc = doc.apply(&Transaction::new("Type spaces", whitespace)).expect("save").document;
    let plain = doc.inline_text(&id).expect("text");
    assert_eq!(plain.text, "Radio  Hall\n  Live!");
    let (next, spans) = format(&doc, &id, 4..16, SIGNAL);
    assert_eq!(next.inline_text(&id).expect("after").text, plain.text);
    assert_eq!(spans.len(), 3);
    for node in doc.nodes.values() {
        if let Node::Element(e) = node {
            assert_eq!(next.element(&e.id), Some(e));
        }
    }
    let html = next.portable_node_html(&id);
    assert!(html.contains("href=\"/live\"") && html.contains("var(--signal)") && html.contains("var(--ink)"));
}

#[test]
fn offsets_are_logical_graphemes_not_unicode_scalars_or_utf16() {
    let (doc, id) = paragraph("א👩🏽‍🎤e\u{301}🇮🇳ب");
    let (next, spans) = format(&doc, &id, 1..4, BOLD);
    assert_eq!(next.inline_text(&spans[0]).expect("marked").text, "👩🏽‍🎤e\u{301}🇮🇳");
    let style = [("font-weight".into(), "600".into())].into();
    for range in [
        TextRange::Bytes(1..2), TextRange::Bytes(2..6), TextRange::Bytes(2.."א👩🏽‍🎤e".len()),
        TextRange::Graphemes(1..1), TextRange::Graphemes(2..usize::MAX), TextRange::Graphemes(5..6),
    ] {
        assert!(doc.plan_text_range(&id, range, &style).is_err());
    }
}

#[test]
fn a_run_id_cannot_bypass_a_grapheme_crossing_a_markup_boundary() {
    let (doc, id) = paragraph("e<span>\u{301}</span>cole");
    let first = doc.index().children(&id)[0].clone();
    let style = [("font-weight".into(), "700".into())].into();
    assert!(doc.plan_text_range(&first, TextRange::Graphemes(0..1), &style).is_err());
    let (after, spans) = format(&doc, &id, 0..1, BOLD);
    assert_eq!(spans.len(), 2);
    assert_eq!(after.inline_text(&id).expect("title").text, "e\u{301}cole");
}

#[test]
fn typing_next_to_a_hard_break_preserves_its_identity() {
    let (doc, id) = paragraph("Radio<br>Hall");
    let mut text = doc.inline_text(&id).expect("paragraph");
    let hard_break = text.runs[1].0.clone();
    text.update("Radio\nNew Hall", 10);
    let ops = text.text_operations(&doc).expect("after break");
    let next = doc.apply(&Transaction::new("Edit", ops)).expect("edit").document;
    assert_eq!(doc.nodes[&hard_break], next.nodes[&hard_break]);
    assert_eq!(next.inline_text(&id).expect("paragraph").text, "Radio\nNew Hall");
    text.update("RadioNew Hall", 5);
    assert!(text.text_operations(&doc).is_err());
}

#[test]
fn typing_in_two_separate_runs_never_flattens_the_link_in_between() {
    let (doc, id) = paragraph("Radio <a href='/program'>Hall</a> Friday");
    let mut input = doc.inline_text(&id).expect("source");
    input.update("Radios Hall Friday", 6);
    input.update("Radios Hall Fridays", 19);
    let ops = input.text_operations(&doc).expect("edit");
    assert_eq!(ops.len(), 2);
    let next = doc.apply(&Transaction::new("Edit text", ops)).expect("apply").document;
    assert_eq!(next.inline_text(&id).expect("title").text, "Radios Hall Fridays");
    assert!(next.portable_node_html(&id).contains("<a href=\"/program\">Hall</a>"));
}

#[test]
fn replacing_copy_with_a_moved_caret_keeps_the_unchanged_suffix_in_its_run() {
    let (doc, id) = paragraph("Radio <a href='/program'>Hall</a>");
    let mut input = doc.inline_text(&id).expect("source");
    input.update("Studio Hall", 11);
    input.update("Studio ", 7);
    input.update("Studio Hall", 11);
    let ops = input.text_operations(&doc).expect("edits");
    assert_eq!(ops.len(), 1);
    let next = doc.apply(&Transaction::new("Edit", ops)).expect("apply").document;
    assert!(next.portable_node_html(&id).contains("Studio <a href=\"/program\">Hall</a>"));
}

#[test]
fn rejects_invalid_or_unsafe_targets_and_styles() {
    let (doc, id) = paragraph("Hall");
    for (k, v) in [("color", "var(--missing)"), ("color", "#fff;display:none"), ("font-weight", "0"), ("position", "absolute")] {
        assert!(doc.plan_text_range(&id, TextRange::Bytes(0..1), &[(k.into(), v.into())].into()).is_err());
    }
    let (mixed, group) = paragraph("<div>Radio</div><div>Hall</div>");
    assert!(mixed.inline_text(&group).is_err());
    let (doc, id) = paragraph("<span>Hall</span>");
    let child = doc.index().children(&id)[0].clone();
    assert_eq!(format(&doc, &child, 0..4, BOLD).0.nodes[&child], doc.nodes[&child]);
}

#[test]
fn hidden_or_locked_neighbouring_runs_never_absorb_the_selection() {
    use crate::LayerState;
    const RED: (&str, &str) = ("color", "#ff0000");
    let (doc, id) = paragraph("XAB");
    let (red, spans) = format(&doc, &id, 2..3, RED);
    let first = red.index().children(&id)[0].clone();
    for state in [LayerState { locked: false, hidden: true }, LayerState { locked: true, hidden: false }] {
        let held = red.apply(&Transaction::new("Layer", vec![Operation::LayerSetState { id: spans[0].clone(), state }])).expect("layer").document;
        let (next, ids) = format(&held, &first, 1..2, RED);
        assert_ne!(ids, spans);
        assert_eq!(next.nodes[&spans[0]], held.nodes[&spans[0]]);
        assert_eq!(next.inline_text(&spans[0]).expect("held run").text, "B");
        assert_eq!(next.inline_text(&ids[0]).expect("new run").text, "A");
        assert_eq!(next.inline_text(&first).expect("plain").text, "X");
    }
}

#[test]
fn a_nested_block_does_not_skip_the_grapheme_check_for_its_inline_neighbours() {
    let blank = Document::empty("d", "Poster", 0.0);
    let plan = blank.import_html("<div>e<span>\u{301}</span><div>Other</div></div>", Target::Append { parent: None }).expect("import");
    let doc = blank.apply(&Transaction::new("Import", plan.operations)).expect("apply").document;
    let first = doc.index().children(&plan.roots[0])[0].clone();
    let style = [("font-weight".into(), "700".into())].into();
    assert!(doc.plan_text_range(&first, TextRange::Graphemes(0..1), &style).is_err());
}

#[test]
fn a_combining_mark_typed_into_a_split_grapheme_keeps_the_other_runs() {
    let (doc, id) = paragraph("e<a href='/live'>\u{301}</a>x");
    let mut text = doc.inline_text(&id).expect("paragraph");
    let [(plain, _), (mark, _), ..] = text.runs.as_slice() else { panic!("runs") };
    let (plain, mark) = (plain.clone(), mark.clone());
    text.update("e\u{301}\u{300}x", "e\u{301}\u{300}".len());
    let next = doc.apply(&Transaction::new("Edit", text.text_operations(&doc).expect("edit"))).expect("apply").document;
    assert_eq!(next.nodes[&plain], doc.nodes[&plain]);
    assert!(matches!(&next.nodes[&mark], Node::Text(t) if t.text == "\u{301}\u{300}"));
    assert_eq!(next.inline_text(&id).expect("paragraph").text, "e\u{301}\u{300}x");
}
