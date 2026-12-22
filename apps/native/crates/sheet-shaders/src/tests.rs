use serde_json::json;

use super::*;

#[test]
fn only_builds_before_windows_11_are_windows_10() {
    assert!(gpu::is_windows_10_build("10.0.19041.5965"));
    assert!(!gpu::is_windows_10_build("10.0.26100.1301"));
    assert!(!gpu::is_windows_10_build(""));
}

#[test]
fn grouped_readbacks_preserve_pixel_order_and_distinct_uniforms() {
    let gpu = match gpu::offscreen_gpu() {
        Ok(gpu) => gpu,
        Err(_) if std::env::var("RUNE_ALLOW_NO_GPU").is_ok() => return,
        Err(e) => panic!("{e}"),
    };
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
    let gpu = match gpu::offscreen_gpu() {
        Ok(g) => g,
        Err(e) if std::env::var("RUNE_ALLOW_NO_GPU").is_ok() => return eprintln!("skipping: no GPU ({e})"),
        Err(e) => panic!("{e}"),
    };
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

/// `SHEET_SHADER_SHEET=out.png cargo test -p sheet-shaders contact_sheet -- --ignored` draws
/// every shader at its defaults, five to a row, for checking them by eye.
#[test]
#[ignore]
fn contact_sheet() {
    let Ok(path) = std::env::var("SHEET_SHADER_SHEET") else { return };
    let Ok(gpu) = gpu::offscreen_gpu() else { return };
    let mut r = Renderer::new(&gpu);
    let (w, h, cols) = (240u32, 180u32, 5u32);
    let rows = (all().len() as u32).div_ceil(cols);
    let mut sheet = image::RgbaImage::from_pixel(w * cols, h * rows, image::Rgba([255, 255, 255, 255]));
    for (i, s) in all().iter().enumerate() {
        let Ok(f) = r.render(s, &s.defaults(), (w as f32, h as f32), 1.0, 4.0) else { continue };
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

    if gpu::offscreen_gpu().is_err() && std::env::var_os("RUNE_ALLOW_NO_GPU").is_some() {
        return;
    }
    let player = Player::spawn();
    assert!(player.set_jobs(Vec::new()).is_empty());
    assert!(!player.probe().0);
    // On Wayland the window can still report itself shown while occluded.
    player.observe_window(|| true);
    let shader = get("mesh-gradient").expect("shader");
    let frames = player.set_jobs(vec![Job {
        key: JobKey::Node("live".into()), shader,
        params: shader.parse_params(&json!({"speed": 1.0})),
        size: (40.0, 30.0), scale: 1.0, still: false,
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
