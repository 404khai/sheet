use rune::{El, Transition, el, row};
use sheet_server::{Activity, presence::Target};

use crate::{
    editor::Editor,
    icons::presence_mark,
    theme::{Theme, mo, ty},
    widgets::{Felt, label},
};

pub(super) fn action(a: &Activity) -> &'static str {
    match a.tool.as_str() {
        "getSelection" => tr!("Checking selection"),
        "getComputedStyles" | "getWebCSS" => tr!("Inspecting styles"),
        "getTreeSummary" | "getWebDocument" | "getWebHTML" => tr!("Reading layers"),
        "getWebScreenshot" => tr!("Checking canvas"),
        "setVariables" => tr!("Updating styles"),
        "setText" => tr!("Editing text"),
        "insertIcon" | "insertSvg" => tr!("Adding artwork"),
        "insertShader" | "styleShader" => tr!("Shading"),
        "createFrame" => tr!("Drawing a frame"),
        "writeHtml" => tr!("Drawing layers"),
        "setInteractions" => tr!("Wiring controls"),
        "applyWebTransaction" if matches!(a.intent.as_ref().map(|i| &i.target), Some(Target::Page)) => {
            tr!("Changing background")
        }
        "applyWebTransaction" | "styleIcon" => tr!("Editing layers"),
        "waitForComments" => tr!("Waiting for comments"),
        "captureWebsite" => tr!("Importing layers"),
        _ => tr!("Working in Sheet"),
    }
}

/// The tray grows to the left so zoom stays put. Overflow remains reachable
/// without covering the title or moving the other canvas controls.
pub(crate) fn width(ed: &Editor) -> f32 {
    let count = ed.participants().count();
    if count == 0 { 0. } else { 4. + 30. * count.min(5) as f32 }
}

pub(crate) fn badges(t: &Theme, ed: &Editor, available: f32) -> Option<El> {
    let width = width(ed);
    if width == 0. { return None; }
    let group = row().key("presence").h(34.).px(3.).gap(2.).items_center()
        .label(tr!("Follow an agent")).role("group").animated_changes();
    let mut group = if cfg!(target_os = "macos") {
        crate::theme::control(t, group, 10.)
    } else {
        crate::theme::glass(t, group.radius(17.).continuous_corners(), 17., crate::lens::Glass::chrome(t.dark))
    };
    for agent in ed.participants() {
        let name = &agent.name;
        let following = ed.agent_motion.following() && ed.agent_motion.leader.as_ref() == Some(agent);
        let key = if agent.session.is_empty() { name } else { &agent.session };
        let status = if following { format!("Following {name} · Click to unfollow") } else { format!("Follow {name}") };
        let mut button = el().key(format!("presence/{key}")).size(28., 28.).radius(8.).continuous_corners()
            .center().role("switch").focusable(true).felt().press_scale(mo::PRESS).motion(mo::HOVER)
            .checked(following).label(status.clone()).help(status)
            .transition(Transition::scale(0.94).combined(Transition::opacity()))
            .transition_motion(mo::ENTER, mo::EXIT)
            .child(presence_mark(agent.kind, 18., t.ink));
        if following {
            let ink = if t.selection.luminance() > 0.179 { rune::Color::BLACK } else { rune::Color::WHITE };
            button = button.fill(t.selection.alpha(0.12)).hover(t.selection.alpha(0.19))
                .border(1., t.selection.alpha(0.6))
                .child(el().key("follow/check").absolute(17., 17.).size(12., 12.).radius(6.).center()
                    .fill(t.selection).border(1., t.float).inert().a11y_hidden()
                    .child(rune::icon(&crate::icons::solid::CHECK, 8.).color(ink)));
        } else {
            button = button.hover(t.hover);
        }
        if let Some((_, suffix)) = name.rsplit_once(' ') && suffix.parse::<usize>().is_ok() {
            button = button.child(label(suffix.to_owned(), ty::XS, t.ink)
                .absolute(0., 0.).px(2.).radius(4.).fill(t.float).inert().a11y_hidden());
        }
        let selected = agent.clone();
        group = group.child(button.on_press(move |s: &mut crate::App| {
            if let Some(ed) = s.editor_mut() {
                ed.toggle_follow(&selected);
            }
        }));
    }
    Some(group.w(width.min(available.max(34.))).scroll_x().scroll_x_wheel(true))
}
