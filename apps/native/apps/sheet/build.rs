fn main() {
    let out = std::env::var_os("OUT_DIR").expect("Cargo sets OUT_DIR");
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
        embed_resource::compile_for(
            "icons/sheet.rc",
            ["sheet"],
            embed_resource::ParamsIncludeDirs(["icons"]),
        )
        .manifest_required()
        .expect("could not embed Sheet's Windows app icon");
    }
}
