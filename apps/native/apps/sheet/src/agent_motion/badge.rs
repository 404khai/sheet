use rune::{El, Transition, el, row};
use sheet_server::{
    Activity,
    presence::{Phase, Target},
};

use crate::{
    editor::Editor,
    icons::presence_mark,
    theme::{Theme, mo, ty},
    widgets::label,
};

pub(super) fn action(a: &Activity) -> &'static str {
    match a.tool.as_str() {
        "getSelection" => "Checking selection",
        "getComputedStyles" | "getWebCSS" => "Inspecting styles",
        "getTreeSummary" | "getWebDocument" | "getWebHTML" => "Reading layers",
        "getWebScreenshot" => "Checking canvas",
        "setVariables" => "Updating styles",
        "setText" => "Editing text",
        "insertIcon" | "insertSvg" => "Adding artwork",
        "insertShader" | "styleShader" => "Shading",
        "createFrame" => "Drawing a frame",
        "writeHtml" => "Drawing layers",
        "setInteractions" => "Wiring controls",
        "applyWebTransaction" if matches!(a.intent.as_ref().map(|i| &i.target), Some(Target::Page)) => {
            "Changing background"
        }
        "applyWebTransaction" | "styleIcon" => "Editing layers",
        "waitForComments" => "Waiting for comments",
        "captureWebsite" => "Importing layers",
        _ => "Working in Sheet",
    }
}

/// Keep the cluster compact and keep the controls to its right still as calls start and finish.
pub(crate) fn badges(t: &Theme, ed: &Editor, compact: bool) -> El {
    if ed.agents.is_empty() {
        return el();
    }
    let mut group = row()
        .key("presence")
        .h(28.)
        .items_center()
        .gap(6.)
        .px(8.)
        .radius(14.)
        .fill(t.ink.alpha(if t.dark { 0.073 } else { 0.045 }))
        .border(1., t.ink.alpha(0.08))
        .label("Agents in this design")
        .role("group")
        .transition(Transition::scale(0.96).combined(Transition::opacity()))
        .transition_motion(mo::ENTER, mo::EXIT);
    let limit = if compact { 2 } else { 3 };
    for a in ed.agents.iter().take(limit) {
        let moving = ed.agent_motion.active_call(a.call);
        let busy = a.phase == Phase::Running || moving;
        let status = if busy { action(a) } else { "In this design" };
        let name = &a.agent.name;
        let mut agent = row()
            .key(format!("presence/{}", a.agent.session))
            .items_center()
            .gap(5.)
            .label(format!("{name}, {status}"))
            .help(format!("{name} · {status}"))
            .child(el().size(19., 20.).center().child(presence_mark(a.agent.kind, 18., t.ink)));
        if !compact && ed.agents.len() == 1 {
            agent = agent.child(label(name.clone(), ty::MEDIUM, t.ink));
        }
        group = group.child(agent);
    }
    if ed.agents.len() > limit {
        group = group.child(
            label(format!("+{}", ed.agents.len() - limit), ty::XS, t.muted_fg)
                .help(ed.agents.iter().skip(limit).map(|a| a.agent.name.as_str()).collect::<Vec<_>>().join(", ")),
        );
    }
    let working = ed.agents.iter().any(|a| a.phase == Phase::Running || ed.agent_motion.active_call(a.call));
    let mut signal = row().key("presence/status").size(12., 16.).items_center().justify_center().gap(2.);
    if working {
        let phase = ed.agent_motion.pulse();
        for i in 0..3 {
            let h = 4. + 7. * (phase - i as f32 * 0.9).sin().powi(2);
            signal = signal.child(el().size(2., h).radius(1.).fill(t.selection));
        }
    } else {
        signal = signal.child(el().size(6., 6.).radius(3.).fill(t.success));
    }
    group.child(signal)
}
