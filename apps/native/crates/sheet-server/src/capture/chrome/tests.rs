use super::*;

#[test]
fn startup_failure_identifies_the_missing_port_file_and_bounds_browser_output() {
    use std::io::Write;
    let mut log = tempfile::tempfile().expect("log");
    write!(log, "AppArmor denied: {}LOG_TAIL", "x".repeat(4096)).expect("write");
    let message = startup_error("exited", log).0;
    assert!(message.contains("DevToolsActivePort"));
    assert!(message.contains("SHEET_CHROME"));
    assert!(message.contains("AppArmor denied"));
    assert!(!message.contains("LOG_TAIL"));
    assert!(message.len() < 2400);
}

#[cfg(target_os = "linux")]
#[test]
fn snap_profiles_are_private_disposable_and_visible_outside_snaps_tmp() {
    use std::os::unix::fs::PermissionsExt;
    let home = tempfile::tempdir().expect("home");
    let new_profile = || {
        profile(Path::new("/snap/bin/chromium"), Some(home.path()))
            .unwrap_or_else(|err| panic!("{}", err.0))
    };
    let first = new_profile();
    let path = first.path().to_owned();
    assert!(path.starts_with(home.path().join("snap/chromium/common")));
    assert_eq!(path.metadata().expect("mode").permissions().mode() & 0o777, 0o700);
    assert_ne!(path, new_profile().path());
    drop(first);
    assert!(!path.exists());
}

#[test]
#[ignore = "requires Chrome or SHEET_CHROME"]
fn captures_the_settled_headline_without_baking_it_into_the_background() {
    let server = tiny_http::Server::http("127.0.0.1:0").expect("fixture");
    let url = format!("http://{}/", server.server_addr());
    let fixture = std::thread::spawn(move || {
        let request = server.recv_timeout(Duration::from_secs(12)).expect("request").expect("navigation");
        let html = r#"<style>
            body, h1 { margin: 0 }
            canvas { position: absolute; inset: 0; z-index: -1; background: white }
            @media (prefers-reduced-motion: no-preference) {
                h1 { animation: enter 1s 5s backwards }
                @keyframes enter { from { opacity: 0 } }
            }
            </style><canvas></canvas><h1>Editable</h1>"#;
        let header = tiny_http::Header::from_bytes("Content-Type", "text/html").expect("header");
        request.respond(tiny_http::Response::from_string(html).with_header(header)).expect("fixture");
    });
    let page = capture(&json!({"url":url,"width":640,"height":480,"waitMs":0}))
        .unwrap_or_else(|err| panic!("{}", err.0));
    fixture.join().expect("fixture");
    assert!(page.layers.iter().any(|l| l.text.as_deref() == Some("Editable")));
    let images = page.images().unwrap_or_else(|err| panic!("{}", err.0));
    let crop = images.values().next().expect("canvas");
    let pixels = image::load_from_memory(crop).expect("image").to_rgb8();
    assert!(pixels.as_raw().iter().all(|&channel| channel == 255));
}

#[test]
#[ignore = "requires Chrome or SHEET_CHROME"]
fn a_fixed_background_below_the_first_screen_is_in_the_full_page_image() {
    let server = tiny_http::Server::http("127.0.0.1:0").expect("fixture");
    let url = format!("http://{}/", server.server_addr());
    let fixture = std::thread::spawn(move || {
        let request = server.recv_timeout(Duration::from_secs(12)).expect("request").expect("navigation");
        // A solid blue image, far below the 480 pixel screen.
        let html = r#"<style>body { margin: 0 } main { height: 2000px }
            footer { height: 100px; background: url("data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='10' height='10'%3E%3Crect width='10' height='10' fill='blue'/%3E%3C/svg%3E") center/cover fixed }
            </style><main></main><footer></footer>"#;
        let header = tiny_http::Header::from_bytes("Content-Type", "text/html").expect("header");
        request.respond(tiny_http::Response::from_string(html).with_header(header)).expect("fixture");
    });
    let page = capture(&json!({"url":url,"width":640,"height":480,"waitMs":0,"fullPage":true}))
        .unwrap_or_else(|err| panic!("{}", err.0));
    fixture.join().expect("fixture");
    let images = page.images().unwrap_or_else(|err| panic!("{}", err.0));
    let crop = images.values().next().expect("footer image");
    let pixels = image::load_from_memory(crop).expect("image").to_rgb8();
    assert!(pixels.pixels().all(|pixel| pixel.0 == [0, 0, 255]));
}
