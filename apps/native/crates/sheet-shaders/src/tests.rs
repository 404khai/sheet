use serde_json::json;

use super::*;

#[test]
fn only_builds_before_windows_11_are_windows_10() {
    assert!(gpu::is_windows_10_build("10.0.19041.5965"));
    assert!(!gpu::is_windows_10_build("10.0.26100.1301"));
    assert!(!gpu::is_windows_10_build(""));
}

fn test_gpu() -> Option<rune::render::Gpu> {
    if gpu::cpu_only() { return None; }
    match gpu::offscreen_gpu() {
        Ok(gpu) => Some(gpu),
        Err(e) if std::env::var_os("RUNE_ALLOW_NO_GPU").is_some() => {
            eprintln!("skipping: no GPU ({e})");
            None
        }
        Err(e) => panic!("gpu: {e}"),
    }
}

#[test]
fn grouped_readbacks_preserve_pixel_order_and_distinct_uniforms() {
    let Some(gpu) = test_gpu() else { return };
    let mut renderer = Renderer::new(&gpu);
    let shaders = all();
    let params: Vec<_> = shaders.iter().map(Shader::defaults).collect();
    let mut draws: Vec<_> = shaders.iter().zip(&params).enumerate().map(|(i, (shader, params))| {
        gpu::Draw::new(shader, params, (103., 79.), 1.5, 0.7 * i as f32)
    }).collect();
    let expected: Vec<_> = shaders.iter().zip(&params).enumerate().map(|(i, (shader, params))| {
        renderer.render(shader, params, (103., 79.), 1.5, 0.7 * i as f32).expect("individual frame")
    }).collect();
    let before = renderer.submissions;
    let grouped = renderer.render_batch(&draws);
    assert_eq!(renderer.submissions - before, draws.len().div_ceil(gpu::MAX_BATCH));
    for ((expected, actual), shader) in expected.iter().zip(grouped).zip(shaders) {
        let actual = actual.expect("grouped frame");
        assert_eq!((actual.width, actual.height), (expected.width, expected.height));
        assert!(actual.rgba == expected.rgba, "different pixels for {}", shader.name);
    }
    draws.truncate(2);
    draws.push(gpu::Draw::new(&shaders[0], &params[0], (103., 79.), 1.5, 7.25));
    draws.push(gpu::Draw::new(&shaders[1], &params[1], (64., 32.), 1., 2.));
    let repeat = renderer.render(&shaders[0], &params[0], (103., 79.), 1.5, 7.25).expect("second time");
    let before = renderer.submissions;
    let grouped = renderer.render_batch(&draws);
    assert_eq!(renderer.submissions - before, 3);
    assert!(grouped[0].as_ref().expect("first time").rgba == expected[0].rgba);
    assert!(grouped[2].as_ref().expect("second time").rgba == repeat.rgba);
    assert_eq!(grouped[3].as_ref().expect("resized").rgba.len(), 64 * 32 * 4);
    assert!(renderer.render_batch(&[]).is_empty());
}

#[test]
#[ignore]
fn gallery_submissions() {
    let gpu = gpu::offscreen_gpu().expect("GPU");
    let mut renderer = Renderer::new(&gpu);
    let params: Vec<_> = all().iter().map(Shader::defaults).collect();
    let mut times = [Vec::new(), Vec::new()];
    for i in 0..26 {
        let seconds = i as f32 / 30.;
        let draws: Vec<_> = all().iter().zip(&params).map(|(shader, params)| {
            gpu::Draw::new(shader, params, (104., 78.), 2., seconds)
        }).collect();
        for mode in [i % 2, 1 - i % 2] {
            let before = renderer.submissions;
            let start = std::time::Instant::now();
            for group in draws.chunks(if mode == 0 { 1 } else { draws.len() }) {
                assert!(renderer.render_batch(group).iter().all(Result::is_ok));
            }
            if i >= 2 {
                times[mode].push((start.elapsed().as_micros(), renderer.submissions - before));
            }
        }
    }
    for (name, mut samples) in ["single", "grouped"].into_iter().zip(times) {
        samples.sort_unstable();
        let (median, count) = samples[samples.len() / 2];
        eprintln!("{name}: {count} submissions, {median} µs/gallery, {} shaders", all().len());
    }
}

/// Every shader compiles and draws something that is not empty, on a real GPU.
#[test]
fn every_shader_draws() {
    let Some(gpu) = test_gpu() else { return };
    let mut r = Renderer::new(&gpu);
    assert!(!all().is_empty());
    for s in all() {
        let frame = match r.render(s, &s.defaults(), (160.0, 120.0), 1.0, 4.0) {
            Ok(f) => f,
            Err(e) => panic!("{e}"),
        };
        assert_eq!((frame.width, frame.height), (160, 120));
        let lit = frame.rgba.as_chunks::<4>().0.iter().filter(|p| p[3] > 0 && (p[0] > 8 || p[1] > 8 || p[2] > 8)).count();
        assert!(lit > 100, "{} drew {lit} lit pixels", s.name);
    }
}

/// Every colour of the list has a panel, not only the first.
#[test]
fn color_panels_use_every_color() {
    let Some(gpu) = test_gpu() else { return };
    let s = get("color-panels").expect("shader");
    let params = s.parse_params(&json!({ "colors": ["#f00", "#0f0", "#00f"], "fadeIn": 0 }));
    let frame = Renderer::new(&gpu).render(s, &params, (240.0, 180.0), 1.0, 4.0).unwrap_or_else(|e| panic!("{e}"));
    for channel in 0..3 {
        assert!(frame.rgba.as_chunks::<4>().0.iter().any(|p| p[channel] > 120), "no panel in color {channel}");
    }
}

/// A shader follows the picture it is given, and leaves it out until it has loaded.
#[test]
fn pictures_reach_every_shader_that_takes_one() {
    let Some(gpu) = test_gpu() else { return };
    let mut r = Renderer::new(&gpu);
    // A disc and a bar on nothing, so both the colours and the shape differ.
    let drawn = |ink: [u8; 4], inside: fn(f32, f32) -> bool| {
        let img = image::RgbaImage::from_fn(96, 64, |x, y| image::Rgba(if inside(x as f32 - 47.5, y as f32 - 31.5) { ink } else { [0; 4] }));
        rune::Pixels::from_rgba(96, 64, img.into_raw())
    };
    let disc = drawn([230, 40, 90, 255], |x, y| x.hypot(y) < 26.0);
    let bar = drawn([20, 120, 240, 255], |x, y| x.abs() < 40.0 && y.abs() < 10.0);
    let takers: Vec<_> = all().iter().filter(|s| s.takes_image()).collect();
    assert_eq!(takers.len(), 10);
    for s in takers {
        let params = s.parse_params(&json!({ "image": "asset:logo" }));
        assert_eq!(params.image(), Some("asset:logo"));
        let mut frame = |picture| r.render_batch(&[gpu::Draw::new(s, &params, (120.0, 90.0), 1.0, 4.0).with_picture(picture)])
            .remove(0).unwrap_or_else(|e| panic!("{e}")).rgba;
        let (first, second, none, again) = (frame(Some(&disc)), frame(Some(&bar)), frame(None), frame(Some(&disc)));
        assert!(first != second, "{} drew both pictures alike", s.name);
        assert!(first != none, "{} drew the same without its picture", s.name);
        assert!(first == again, "{} did not return to its first picture", s.name);
    }
}

#[test]
fn liquid_metal_clips_the_picture_to_its_fitted_bounds() {
    let Some(gpu) = test_gpu() else { return };
    let mut renderer = Renderer::new(&gpu);
    let shader = get("liquid-metal").expect("shader");
    let wide = rune::Pixels::from_rgba(80, 40, [255; 4].repeat(80 * 40));
    for fit in ["contain", "cover"] {
        let params = shader.parse_params(&json!({ "image": "asset:wide", "colorBack": "#00000000", "fit": fit, "scale": 1 }));
        let draw = gpu::Draw::new(shader, &params, (80., 80.), 1., 4.).with_picture(Some(&wide));
        let frame = renderer.render_batch(&[draw]).remove(0).expect("liquid metal");
        let alpha = |y: usize| frame.rgba.as_chunks::<4>().0[y * 80 + 40][3];
        assert_eq!(alpha(40), 255, "{fit} must shade the center");
        assert_eq!(alpha(4), if fit == "contain" { 0 } else { 255 }, "{fit} at the top");
    }
}

#[test]
fn image_toggle_and_frame_params_are_kept() {
    let s = get("halftone-dots").expect("shader");
    let p = s.parse_params(&json!({ "image": " https://a.test/b.png ", "inverted": true, "originalColors": "yes", "frame": 1500, "speed": 2 }));
    assert_eq!(p.image(), Some("https://a.test/b.png"));
    assert_eq!(p.get("inverted"), Some(&ParamValue::Toggle(true)));
    assert_eq!(p.get("originalColors"), Some(&ParamValue::Toggle(false)));
    assert_eq!(p.time(1.0), 3.5);
    assert_eq!(s.uniforms(&p)["u_inverted"], Uniform::Float(1.0));
    assert_eq!(s.parse_params(&serde_json::from_str(&p.to_json_string()).expect("json")), p);
    assert!(get("waves").expect("shader").placeholder().is_none());
    assert!(s.defaults().image().is_none() && s.placeholder().is_some());
}

#[test]
fn only_shaders_that_use_the_time_animate() {
    let moves = |name: &str, speed: f64| {
        let s = get(name).expect("shader");
        s.animates(&s.parse_params(&json!({ "speed": speed })))
    };
    assert!(moves("dithering", 0.5) && !moves("dithering", 0.0));
    assert!(!moves("paper-texture", 1.0) && !moves("static-mesh-gradient", 1.0));
}

#[test]
fn a_box_blur_is_the_mean_of_the_square_around_each_pixel() {
    for (w, h) in [(1, 1), (1, 9), (7, 1), (5, 8), (13, 11)] {
        let picture: Vec<u8> = (0..w * h).map(|i| (i * 97 % 251) as u8).collect();
        for radius in [0, 1, 2, 5, 12, 40] {
            let blurred = crate::picture::box_blur(&picture, w, h, radius);
            for (i, value) in blurred.iter().enumerate() {
                let near = |at: usize, middle: usize| at.abs_diff(middle) <= radius;
                let square: Vec<u32> = (0..w * h).filter(|j| near(j % w, i % w) && near(j / w, i / w)).map(|j| u32::from(picture[j])).collect();
                let count = square.len() as u32;
                assert_eq!(u32::from(*value), (square.iter().sum::<u32>() + count / 2) / count, "{w}×{h}, radius {radius}, px {i}");
            }
        }
    }
}

#[test]
fn a_glow_over_nothing_keeps_its_light() {
    let mut pixels = [40, 80, 120, 0, 40, 80, 120, 60, 40, 80, 120, 240];
    gpu::unpremultiply(&mut pixels);
    assert_eq!(pixels, [85, 170, 255, 120, 85, 170, 255, 120, 43, 85, 128, 240]);
}

#[test]
fn an_on_off_choice_reads_true_and_false() {
    let s = get("color-panels").expect("shader");
    let edges = |raw| s.parse_params(&json!({ "edges": raw })).get("edges").cloned();
    assert_eq!(edges(json!(true)), Some(ParamValue::Choice("on".into())));
    assert_eq!(edges(json!(false)), Some(ParamValue::Choice("off".into())));
    assert_eq!(edges(json!("on")), edges(json!(true)));
}

#[test]
fn edge_and_heat_maps_have_the_right_shape() {
    use crate::picture::Treatment;
    let disc = image::RgbaImage::from_fn(200, 100, |x, y| {
        image::Rgba(if (x as f32 - 99.5).hypot(y as f32 - 49.5) < 40.0 { [0, 0, 0, 255] } else { [0; 4] })
    });
    let edge = Treatment::LiquidMetal.apply(disc.clone());
    assert_eq!(edge.dimensions(), (200, 100));
    assert_eq!(edge.get_pixel(2, 2).0, [255, 0, 255, 255]);
    let [middle, half, rim] = [100, 132, 138].map(|x| edge.get_pixel(x, 50)[0]);
    assert!(middle < 10 && middle < half && half < rim, "{middle} {half} {rim}");
    let heat = Treatment::Heatmap.apply(disc);
    assert_eq!(heat.dimensions(), (1750, 1250));
    assert_eq!(heat.get_pixel(0, 0).0, [255, 255, 255, 255]);
    assert_eq!(heat.get_pixel(875, 625).0[0], 0);
    assert!(heat.get_pixel(875, 625)[1] > 60);
}

/// `SHEET_SHADER_SHEET=out.png cargo test -p sheet-shaders contact_sheet -- --ignored` draws
/// every shader at its defaults, five to a row, for checking them by eye. The ones that take
/// a picture get the PNG at `SHEET_SHADER_PICTURE` when it is set.
#[test]
#[ignore]
fn contact_sheet() {
    let Ok(path) = std::env::var("SHEET_SHADER_SHEET") else { return };
    let Ok(gpu) = gpu::offscreen_gpu() else { return };
    let mut r = Renderer::new(&gpu);
    let picture = std::env::var("SHEET_SHADER_PICTURE").ok().map(|path| {
        let img = image::open(path).expect("picture").to_rgba8();
        rune::Pixels::from_rgba(img.width(), img.height(), img.into_raw())
    });
    let given = json!({ "image": if picture.is_some() { "asset:picture" } else { "" } });
    let (w, h, cols) = (240u32, 180u32, 5u32);
    let rows = (all().len() as u32).div_ceil(cols);
    let mut sheet = image::RgbaImage::from_pixel(w * cols, h * rows, image::Rgba([255, 255, 255, 255]));
    for (i, s) in all().iter().enumerate() {
        let params = s.parse_params(&given);
        let draw = gpu::Draw::new(s, &params, (w as f32, h as f32), 1.0, 4.0).with_picture(picture.as_ref());
        let f = match r.render_batch(&[draw]).remove(0) {
            Ok(f) => f,
            Err(e) => {
                eprintln!("{e}");
                continue;
            }
        };
        let Some(img) = image::RgbaImage::from_raw(f.width, f.height, f.rgba) else { continue };
        image::imageops::overlay(&mut sheet, &img, ((i as u32 % cols) * w) as i64, ((i as u32 / cols) * h) as i64);
    }
    let _ = sheet.save(path);
}

#[test]
fn hiding_releases_the_renderer_and_restore_retries_without_a_new_plan() {
    use std::time::{Duration, Instant};
    fn wait_for(description: &str, mut ready: impl FnMut() -> bool) {
        let start = Instant::now();
        while !ready() {
            assert!(start.elapsed() < Duration::from_secs(10), "{description}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    if test_gpu().is_none() { return; }
    let player = Player::spawn();
    assert!(player.set_jobs(Vec::new()).is_empty());
    assert!(!player.probe().0);
    // On Wayland the window can still report itself shown while occluded.
    player.observe_window(|| true);
    let shader = get("mesh-gradient").expect("shader");
    let frames = player.set_jobs(vec![Job {
        key: JobKey::Node("live".into()), shader,
        params: shader.parse_params(&json!({"speed": 1.0})),
        size: (40.0, 30.0), scale: 1.0, picture: None, still: false,
    }]);
    let generation = || frames.nodes["live"].signature().1;
    wait_for("initial frame", || generation() > 0);
    let first = player.probe().1;
    assert!(first.renderer.upgrade().is_some());

    player.set_live_visibility(false);
    wait_for("release the original renderer", || first.renderer.upgrade().is_none());
    let paused = generation();
    player.refresh_visibility();
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(generation(), paused);
    assert_eq!(player.probe().1.attempts, first.attempts);

    player.fail_next_gpu_start();
    player.set_live_visibility(true);
    wait_for("resume without a new job or focus event", || generation() > paused);
    let restored = player.probe().1;
    assert!(restored.attempts >= first.attempts + 2);
    assert!(restored.renderer.upgrade().is_some());
    assert!(!restored.renderer.ptr_eq(&first.renderer));
    player.set_jobs(Vec::new());
    wait_for("retire the empty player", || !player.probe().0 && restored.renderer.upgrade().is_none());
}

/// Supply the same visibility signal as the native window and count published
/// pixel generations. Running this separately leaves the timing suites alone.
#[test]
#[ignore = "requires a GPU, see LATENCY.md"]
fn bench_player_visibility() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    let visible = Arc::new(AtomicBool::new(true));
    let player = Player::spawn();
    let (send, hidden) = std::sync::mpsc::sync_channel(1);
    player.observe_window({
        let visible = visible.clone();
        move || {
            let shown = visible.load(Ordering::Acquire);
            if !shown {
                let _ = send.try_send(());
            }
            shown
        }
    });
    let shader = get("mesh-gradient").expect("registered shader");
    let frames = player.set_jobs(vec![Job {
        key: JobKey::Node("live".into()),
        shader,
        params: shader.parse_params(&json!({ "speed": 1.0 })),
        size: (640.0, 360.0),
        scale: 1.0,
        picture: None,
        still: false,
    }]);
    let generation = || frames.nodes["live"].signature().1;
    let wait_for_frame = |before| {
        let start = Instant::now();
        while generation() == before {
            assert!(start.elapsed() < Duration::from_secs(15), "no live frame, check GPU availability");
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    let sample = || {
        let before = generation();
        std::thread::sleep(Duration::from_secs(2));
        generation() - before
    };
    wait_for_frame(generation());
    let running = sample();
    visible.store(false, Ordering::Release);
    player.refresh_visibility();
    hidden.recv_timeout(Duration::from_secs(5)).expect("minimize");
    let paused = sample();
    let last = generation();
    let start = Instant::now();
    visible.store(true, Ordering::Release);
    player.refresh_visibility();
    wait_for_frame(last);
    let resume_us = start.elapsed().as_micros();
    let restored = sample();
    assert!(running > 0 && restored > 0);
    assert_eq!(paused, 0);
    println!("visibility,{running},{paused},{restored},{resume_us}");
}

/// Clear parts of a picture, and the room around it, show the back as much as it covers.
#[test]
fn faded_backs_and_the_room_around_a_picture_stay_see_through() {
    let Some(gpu) = test_gpu() else { return };
    let mut r = Renderer::new(&gpu);
    let mut frame = |name: &str, params: serde_json::Value, picture: Option<&rune::Pixels>, size| {
        let s = get(name).expect("shader");
        r.render_batch(&[gpu::Draw::new(s, &s.parse_params(&params), size, 1.0, 0.0).with_picture(picture)]).remove(0).unwrap_or_else(|e| panic!("{e}"))
    };
    let at = |f: &gpu::Frame, x: u32, y: u32| -> [u8; 4] { f.rgba.as_chunks::<4>().0[(y * f.width + x) as usize] };
    let near = |got: [u8; 4], want: [u8; 4]| got.iter().zip(want).all(|(a, b)| a.abs_diff(b) <= 4);

    let missing = frame("heatmap", json!({ "image": "asset:gone", "colorBack": "#ffffff80" }), None, (60.0, 60.0));
    assert!(near(at(&missing, 30, 30), [255, 255, 255, 128]), "{:?}", at(&missing, 30, 30));

    let faded = rune::Pixels::from_rgba(8, 8, [255, 0, 0, 128].repeat(64));
    let water = frame("water", json!({ "image": "asset:a", "colorBack": "#0000ff80", "highlights": 0, "waves": 0, "caustic": 0, "scale": 1, "fit": "cover" }), Some(&faded), (60.0, 60.0));
    assert!(at(&water, 30, 30)[3].abs_diff(191) <= 4, "{:?}", at(&water, 30, 30));

    let mut dots = |alpha: u8| {
        let picture = rune::Pixels::from_rgba(8, 8, [20, 20, 20, alpha].repeat(64));
        let f = frame("halftone-dots", json!({ "image": "asset:a", "originalColors": true, "size": 1, "colorBack": "#00000000", "grainMixer": 0, "grainOverlay": 0, "fit": "cover" }), Some(&picture), (60.0, 60.0));
        f.rgba.as_chunks::<4>().0.iter().map(|p| p[3]).max().unwrap_or(0)
    };
    let (solid, faded) = (dots(255), dots(128));
    assert!(solid > 250 && faded.abs_diff(128) <= 8, "{solid} and {faded}");

    let wide = rune::Pixels::from_rgba(80, 40, [200, 200, 200, 255].repeat(3200));
    let dithered = frame("image-dithering", json!({ "image": "asset:a", "originalColors": true, "fit": "contain", "size": 1 }), Some(&wide), (80.0, 80.0));
    assert_eq!(at(&dithered, 40, 4)[3], 0);
    assert_eq!(at(&dithered, 40, 40)[3], 255);
}

#[test]
fn every_shader_fits_an_element_shader() {
    for shader in all() {
        let source = element::wgsl(shader).unwrap_or_else(|e| panic!("{}: {e}", shader.name));
        let prelude = rune::ELEMENT_SHADER_PRELUDE_WGSL;
        if shader.fragment.contains("textureGrad(") {
            assert!(source.contains("textureSampleGrad("), "{}", shader.name);
        }
        let module = naga::front::wgsl::parse_str(&format!("{prelude}{source}")).unwrap_or_else(|e| panic!("{}: {}", shader.name, e.emit_to_string(&format!("{prelude}{source}"))));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
            .validate(&module).unwrap_or_else(|e| panic!("{}: {e:?}", shader.name));
        let drawn = element::element(shader, &shader.defaults(), &source.as_str().into(), None, true);
        assert!(drawn.uniform_data().len() <= rune::MAX_SHADER_UNIFORM_FLOATS);
        assert_eq!(drawn.uses_clock(), shader.animates(&shader.defaults()), "{}", shader.name);
    }
}

#[test]
fn custom_wgsl_links_into_every_preset() {
    fn check(name: &str, wgsl: &str) {
        let module = naga::front::wgsl::parse_str(wgsl).unwrap_or_else(|e| panic!("{name}: {}", e.emit_to_string(wgsl)));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
            .validate(&module).unwrap_or_else(|e| panic!("{name}: {}", e.emit_to_string(wgsl)));
    }
    let program = custom::Custom::parse(custom::STARTER).expect("starter");
    for shader in all() {
        let params = shader.with_custom(&json!({"custom.contrast": 85}), Some(program.clone()));
        assert_eq!(params.number("custom.contrast"), 3.);
        let (_, native) = gpu::fragment(shader, Some(&program)).expect(&shader.name);
        check(&shader.name, &native);
        let source = rune::ShaderSpec::new(element::wgsl(shader).expect("wgsl"));
        let drawn = element::element(shader, &params, &source, None, true);
        check(&shader.name, &format!("{}{}", rune::ELEMENT_SHADER_PRELUDE_WGSL, drawn.spec().source()));
        let used = element::element(shader, &shader.defaults(), &source, None, true).uniform_data().len();
        assert!(used + 16 <= rune::MAX_SHADER_UNIFORM_FLOATS, "{} uses {used}", shader.name);
    }
}

#[test]
fn custom_wgsl_draws_without_changing_the_preset() {
    let Some(gpu) = test_gpu() else { return };
    let mut renderer = Renderer::new(&gpu);
    let s = get("liquid-metal").expect("metal");
    let source = "// @param name=tint type=color default=#fa0\nfn shade(uv: vec2f, t: f32, res: vec2f) -> vec4f { return u_params[0]; }";
    let program = custom::Custom::parse(source).expect("program");
    for color in ["#ff0000", "#00ff00"] {
        let p = s.with_custom(&json!({"custom.tint":color}), Some(program.clone()));
        let frame = renderer.render(s, &p, (32., 24.), 1., 0.).expect("frame");
        let expected = shader_color(color).map(|v| (v * 255.) as u8);
        assert!(frame.rgba.chunks_exact(4).all(|c| c == expected));
        assert_ne!(frame.rgba, renderer.render(s, &s.defaults(), (32., 24.), 1., 0.).expect("original").rgba);
    }
    for bad in ["", "fn shade() {}", "fn shade() {", "@fragment fn main() {}"] {
        assert!(custom::Custom::parse(bad).is_err());
    }
}

#[test]
fn wgsl_annotations_and_program_survive_a_parameter_patch() {
    let source = r#"// @param name="amount" label="Band size" type="float" default=0.25 min=0 max=1
// @param name="tint" type="color" default=#aabbcc
// @param name="on" type="bool" default=true
fn shade(uv:vec2f, t:f32, res:vec2f) -> vec4f {
    var pixel = base;
    for (var i = 0; i < 3; i++) { pixel = mix(pixel, u_params[1], u_params[0].x); }
    return select(base, pixel, u_params[2].x > 0.);
}"#;
    let shader = get("water").expect("water");
    let mut surface = node(shader, &Options::default());
    let Node::Element(ref mut element) = surface else { panic!("element") };
    element.attributes.insert(custom::ATTRIBUTE.into(), source.into());
    let (_, params) = info(Some(&surface)).expect("shader");
    let program = params.custom.as_ref().expect("program");
    assert_eq!(program.labels[0], "Band size");
    assert!(program.library.contains("sheet_fuel -= 1u"));
    let (_, code) = gpu::fragment(shader, Some(program)).expect("linked");
    let module = naga::front::wgsl::parse_str(&code).expect("guarded WGSL");
    naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
        .validate(&module).expect("valid loop");
    let patch = patch_operation(Some(&surface), Some(&json!({"custom.amount": 0.7, "speed": 0.5})), None, None).expect("patch");
    let Operation::NodePatch { patch: NodePatch::Element { attributes, .. }, .. } = patch else { panic!("patch") };
    let raw: Value = serde_json::from_str(attributes[PARAMS_ATTRIBUTE].as_deref().expect("assigned")).expect("json");
    assert_eq!(raw["custom.amount"], json!(0.7));
    assert_eq!(raw["custom.on"], json!(true));
    assert_eq!(raw["custom.tint"], json!("#aabbcc"));
    for prefix in ["// @param name=x min=3 max=0", "// @param name=on", "var<private> bad: f32;", "@group(0) @binding(1) var image: texture_2d<f32>;"] {
        assert!(custom::Custom::parse(&format!("{prefix}\n{source}")).is_err());
    }
}

#[test]
fn custom_wgsl_limits_helper_expansion_and_isolates_user_types() {
    let mut chain = String::from("fn h0(x: f32) -> f32 { return sin(x); }
");
    for k in 1..=10 {
        chain.push_str(&format!("fn h{k}(x: f32) -> f32 {{ return h{}(h{}(x)); }}
", k - 1, k - 1));
    }
    chain.push_str("fn shade(uv: vec2f, t: f32, res: vec2f) -> vec4f { return vec4f(h10(uv.x + t), 0., 0., 1.); }");
    assert!(custom::Custom::parse(&chain).is_err());

    let small = "
fn leaf(x: f32) -> f32 { return sin(x); }
fn mid(x: f32) -> f32 { return leaf(x) + leaf(x * 2.0); }
struct SheetUniforms { c: vec4f }
fn shade(uv: vec2f, t: f32, res: vec2f) -> vec4f {
    var v = mid(uv.x + t);
    return SheetUniforms(vec4f(v, base.g, base.b, base.a)).c;
}";
    let program = custom::Custom::parse(small).expect("small helper graph with user struct");
    let shader = get("water").expect("water");
    gpu::fragment(shader, Some(&program)).expect("linked user struct");

    let compute_only = "fn shade(uv: vec2f, t: f32, res: vec2f) -> vec4f { workgroupBarrier(); return base; }";
    assert!(custom::Custom::parse(compute_only).is_err());

    let myloop = "struct myloop { c: vec4f }
fn shade(uv: vec2f, t: f32, res: vec2f) -> vec4f { return myloop(base).c; }";
    let myloop_program = custom::Custom::parse(myloop).expect("struct ending in loop");
    gpu::fragment(shader, Some(&myloop_program)).expect("linked myloop");

    let colliding = "struct A { c: vec4f }
struct sheet_user_A { c: vec4f }
fn shade(uv: vec2f, t: f32, res: vec2f) -> vec4f { return A(base).c + sheet_user_A(base).c; }";
    let colliding_program = custom::Custom::parse(colliding).expect("colliding user struct names");
    gpu::fragment(shader, Some(&colliding_program)).expect("linked colliding structs");

    let fuel_shadow = "fn shade(uv: vec2f, t: f32, res: vec2f) -> vec4f { var sheet_fuel: u32 = 1u; loop { sheet_fuel = 1u; if uv.x < 0.0 { break; } } return base; }";
    let fuel_program = custom::Custom::parse(fuel_shadow).expect("fuel shadow");
    let shared_decl = fuel_program.library.lines().next().expect("fuel decl");
    let fuel_name = shared_decl.strip_prefix("var<private> ").and_then(|s| s.split(':').next()).expect("fuel name");
    assert!(fuel_program.library.contains(&format!("if {fuel_name} == 0u {{ break; }} {fuel_name} -= 1u;")));
    assert!(!fuel_program.library.contains(&format!("var {fuel_name}:")));
    gpu::fragment(shader, Some(&fuel_program)).expect("linked fuel shadow");

    let finish_local = "fn shade(uv: vec2f, t: f32, res: vec2f) -> vec4f { var sheet_finish: vec4f = base; return sheet_finish; }";
    let finish_program = custom::Custom::parse(finish_local).expect("finish local");
    assert!(finish_program.library.contains("fn sheet_finish("));
    gpu::fragment(shader, Some(&finish_program)).expect("linked finish local");
}

#[test]
fn custom_wgsl_clock_fallback_on_presets_without_speed() {
    let program = custom::Custom::parse(
        "fn shade(uv: vec2f, t: f32, res: vec2f) -> vec4f { return vec4f(0.5 + 0.5 * sin(t), 0., 0., 1.); }",
    ).expect("program");
    for name in ["waves", "dot-grid"] {
        let shader = get(name).expect(name);
        let plain = shader.defaults();
        assert!(!shader.animates(&plain));
        assert_eq!(plain.time(2.0), 0.0);
        let params = shader.with_custom(&json!({}), Some(program.clone()));
        assert!(shader.animates(&params));
        assert_eq!(params.time(2.0), 2.0);
        let spec = rune::ShaderSpec::new(element::wgsl(shader).expect("wgsl"));
        assert!(element::element(shader, &params, &spec, None, true).uses_clock());
    }
    let water = get("water").expect("water");
    let stopped = water.with_custom(&json!({"speed": 0}), Some(program));
    assert!(!water.animates(&stopped));
    assert_eq!(stopped.time(2.0), 0.0);
}
