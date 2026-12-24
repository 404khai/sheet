//! Native, editor-only chrome around a design's logical screen.

use rune::{Color, El, el};
use sheet_model::frames::DeviceFrame;

fn ink(hex: &str) -> Color {
    rune::color::hex(hex).unwrap_or(Color::BLACK)
}

pub fn wrap(
    device: DeviceFrame,
    [x, y, w, h]: [f32; 4],
    clips: bool,
    content: El,
    guide: Option<Color>,
) -> El {
    let k = device.scale(w.into(), h.into()) as f32;
    if k <= 0.0 {
        return content;
    }
    let radius = device.corner_radius * k;
    let lip = 17.0 * k;
    let mut bezel = el()
        .key("device-bezel")
        .absolute(-lip, -lip)
        .size(w + lip * 2.0, h + lip * 2.0)
        .radius(radius + lip)
        .continuous_corners()
        .linear_gradient(
            115.0,
            [
                (0.0, ink("#494a50")),
                (0.26, ink("#202126")),
                (0.72, ink("#141519")),
                (1.0, ink("#33343b")),
            ],
        )
        .border(k, ink("#585960"))
        .a11y_hidden();
    let gasket = 10.0 * k;
    bezel = bezel.child(
        el().absolute(lip - gasket, lip - gasket)
            .size(w + gasket * 2.0, h + gasket * 2.0)
            .radius(radius + gasket)
            .continuous_corners()
            .fill(ink("#09090b"))
            .border(k, ink("#25262b")),
    );

    let mut preview = el().absolute(x, y).size(w, h);
    for (right, top, height) in [
        (false, 170.0, 37.0),
        (false, 232.0, 56.0),
        (false, 301.0, 56.0),
        (true, 257.0, 85.0),
    ] {
        let left = if right { w + lip - k } else { -lip - 3.0 * k };
        preview = preview.child(
            el().absolute(left, top * k)
                .size(4.0 * k, height * k)
                .radius(2.0 * k)
                .fill(ink("#2a2b30"))
                .border(0.65 * k, ink("#484950"))
                .a11y_hidden(),
        );
    }
    let content = content.absolute(0.0, 0.0);
    let screen = if clips {
        el().key("device-screen-mask")
            .absolute(0.0, 0.0)
            .size(w, h)
            .continuous_corners()
            .clip_rounded(radius)
            .child(content)
    } else {
        content
    };
    let island_width = 94.0 * k;
    let island = el()
        .key("device-island")
        .absolute((w - island_width) / 2.0, 12.0 * k)
        .size(island_width, 26.0 * k)
        .radius(13.0 * k)
        .fill(ink("#070709"))
        .a11y_hidden()
        .child(
            el().absolute(73.0 * k, 9.0 * k)
                .size(8.0 * k, 8.0 * k)
                .radius(4.0 * k)
                .fill(ink("#141721"))
                .child(
                    el().absolute(3.0 * k, 2.0 * k)
                        .size(2.0 * k, 2.0 * k)
                        .radius(k)
                        .fill(ink("#2b3246")),
                ),
        );
    preview = preview.child(bezel).child(screen).child(island);
    if let Some(ink) = guide {
        let side = 18.0 * k;
        let safe_area = el()
            .key("device-safe-area")
            .absolute(side, device.safe_top * k)
            .size(
                w - 2.0 * side,
                h - (device.safe_top + device.safe_bottom) * k,
            )
            .border_sides([k, 0.0, k, 0.0], ink.alpha(0.6))
            .border_dash(5.0 * k, 4.0 * k)
            .a11y_hidden();
        preview = preview.child(safe_area);
    }
    preview
}
