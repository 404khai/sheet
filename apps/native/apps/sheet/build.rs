fn main() {
    let out = std::env::var_os("OUT_DIR").expect("Cargo sets OUT_DIR");
    release_notes(std::path::Path::new(&out));
    let options = rune_i18n::codegen::Options::new().with_later(false);
    rune_i18n::codegen::generate_with(std::path::Path::new("i18n"), std::path::Path::new(&out), options)
        .expect("could not read the language catalogs in i18n/");
    println!("cargo:rerun-if-changed=icons/sheet.rc");
    println!("cargo:rerun-if-changed=icons/icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos")
        && std::env::var_os("CARGO_CFG_DEBUG_ASSERTIONS").is_some()
    {
        // Give the bare executable launched by cargo run the same identity as Sheet Dev.app.
        println!("cargo:rerun-if-changed=Info-Dev.plist");
        let plist = concat!(env!("CARGO_MANIFEST_DIR"), "/Info-Dev.plist");
        println!("cargo:rustc-link-arg-bin=sheet=-Wl,-sectcreate,__TEXT,__info_plist,{plist}");
    }
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile_for("icons/sheet.rc", ["sheet"], embed_resource::ParamsIncludeDirs(["icons"]))
            .manifest_required()
            .expect("could not embed Sheet's Windows app icon");
    }
}

/// Embed just the installed version. A development build can run before its
/// release notes are written. A broken entry must never silently ship.
fn release_notes(out: &std::path::Path) {
    println!("cargo:rerun-if-changed=releases");
    let version = std::env::var("CARGO_PKG_VERSION").expect("Cargo sets the version");
    let path = format!("releases/{version}.json");
    let rows = match std::fs::read_to_string(&path) {
        Ok(source) => serde_json::from_str::<Vec<serde_json::Value>>(&source)
            .unwrap_or_else(|e| panic!("Fix {path} before building ({e})")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            println!("cargo:warning=No {path} yet. The What's New dialog will be hidden.");
            vec![]
        }
        Err(e) => panic!("Could not read {path} ({e})"),
    };
    let mut notes = String::from("vec![");
    for (i, row) in rows.iter().enumerate() {
        let field = |key: &str| {
            row[key]
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| panic!("{path}, entry {} needs a nonempty {key}", i + 1))
        };
        let (icon, title, detail) = (field("icon"), field("title"), field("detail"));
        // Rust string escaping keeps the JSON plain data. tr! validates the
        // English keys at compile time and resolves the chosen locale at view time.
        notes.push_str(&format!("Note {{ icon: {icon:?}, title: tr!({title:?}), detail: tr!({detail:?}) }},"));
    }
    notes.push(']');
    std::fs::write(out.join("release_notes.rs"), notes).expect("write the embedded release notes");
}
