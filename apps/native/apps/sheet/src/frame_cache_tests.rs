use super::*;
use sheet_model::{Transaction, html::Target};

fn fixture(root_style: &str, content: &str, media: bool) -> bool {
    let html = format!("<main style='width:360px;height:230px;overflow:hidden;{root_style}'>{content}</main>");
    let empty = Document::empty("frame-cache", "Frame Cache", 0.0);
    let plan = empty.import_html(&html, Target::Append { parent: None }).unwrap();
    let doc = empty.apply(&Transaction::new("Frame", plan.operations)).unwrap().document;
    let images = Images::default();
    let (styled, layout) = sheet_render::lay_out(&doc, &None, &images);
    let root = layout.boxes[0].children[0];
    let mut frames = sheet_render::Frames::default();
    if media {
        let node = &styled.nodes[layout.boxes[layout.boxes[root].children[0]].styled];
        frames.nodes.insert(node.node_id().unwrap().to_owned(), Pixels::new());
    }
    let paint = Paint { doc: &doc, styled: &styled, layout: &layout, images: &images, media: &frames, skip: None, scale: 1.0 };
    eligible(&paint, root)
}

#[test]
fn backdrop_requires_an_opaque_clipped_root() {
    let glass = "<aside style='margin:16px;width:305px;height:172px;backdrop-filter:blur(16px)'>Glass</aside>";
    assert!(fixture("background:#d8e4f8", glass, false));
    assert!(!fixture("background:#d8e4f880", glass, false));
    assert!(!fixture("background:#d8e4f8;overflow:visible", glass, false));
    assert!(!fixture("background:#d8e4f8;backdrop-filter:blur(16px)", "", false));
}

#[test]
fn backdrop_must_be_inset_from_every_frame_edge() {
    let inset = |left, top, right, bottom| {
        let glass = format!("<aside style='position:absolute;left:{left}px;top:{top}px;right:{right}px;bottom:{bottom}px;backdrop-filter:blur(16px)'>Glass</aside>");
        fixture("position:relative;background:#d8e4f8", &glass, false)
    };
    assert!(inset(16, 16, 16, 16));
    assert!(inset(24, 35, 31, 23));
    assert!(!inset(0, 16, 16, 16));
    assert!(!inset(16, 15, 16, 16));
    assert!(!inset(16, 16, 15, 16));
    assert!(!inset(16, 16, 16, 15));
}

#[test]
fn foreground_blur_requires_an_image_and_excludes_live_media() {
    let blur = "<p style='filter:blur(4px)'>Blurred label</p>";
    let image = "<img src='asset://art' width='120' height='80'>";
    assert!(!fixture("", "", false));
    assert!(!fixture("", blur, false));
    assert!(!fixture("", image, false));
    assert!(fixture("", &format!("{blur}{image}"), false));
    assert!(!fixture("", &format!("{blur}{image}"), true));
}

#[test]
fn raster_limits_use_rounded_up_device_dimensions() {
    let size = |w, h, scale| raster_size([0.0, 0.0, w, h], scale);
    assert_eq!(size(1024.0, 1024.0, 2.0), Some(4_194_304));
    assert_eq!(size(1024.1, 1024.0, 2.0), None);
    assert_eq!(size(4096.0, 1.0, 1.0), Some(4096));
    assert_eq!(size(4096.1, 1.0, 1.0), None);
    assert_eq!(size(0.0, 1.0, 1.0), None);
    assert_eq!(size(f32::NAN, 1.0, 1.0), None);
}

#[test]
fn zoom_tiers_stay_stable_across_small_pinches() {
    for (zoom, tier) in [(0.1, 0.5), (0.625, 0.5), (0.626, 1.0), (1.0, 1.0), (1.25, 1.0),
                         (1.251, 2.0), (2.5, 2.0), (2.501, 4.0)] {
        assert_eq!(zoom_tier(zoom), tier);
    }
}

#[test]
fn raster_lookup_prefers_the_exact_tier_and_never_uses_stale_content() {
    let cache = FrameCache::default();
    let frame = FrameKey {
        design: "design".into(), page: None, frame: "root/frame".into(),
        canvas_gen: 2, frame_gen: 3, dark: false,
    };
    assert!(cache.get(&frame, 2.0).is_none());
    let pixels = |side: u32| Some(Pixels::from_rgba(side, 1, vec![0; side as usize * 4]));
    let insert = |scale: f32, pixels| {
        cache.state.borrow_mut().rasters.push_back((Key { frame: frame.clone(), scale: scale.to_bits() }, pixels));
    };
    insert(1.0, pixels(1));
    insert(2.0, None);
    assert_eq!(cache.get(&frame, 2.0).unwrap().size(), (1, 1));
    insert(4.0, pixels(4));
    assert_eq!(cache.get(&frame, 1.0).unwrap().size(), (1, 1));
    assert!(cache.get(&FrameKey { frame_gen: 4, ..frame }, 1.0).is_none());
}
