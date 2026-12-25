//! Reads shadcn/ui and writes the copy Sheet ships: `cargo run -p sheet-kits --example bundle`.
//! `redraw` draws the source it already has again, after a change to the kit reader. Any other
//! argument reads that kit and says what it found, saving nothing.

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == sheet_kits::engine::WORKER) {
        std::process::exit(sheet_kits::engine::worker());
    }
    if let Err(e) = run(args.first().map(String::as_str)) {
        eprintln!("{e}");
        std::process::exit(1);
    }
}

fn run(input: Option<&str>) -> Result<(), String> {
    let start = std::time::Instant::now();
    if input == Some("redraw") {
        let store = sheet_kits::store::shadcn_sources().ok_or("The bundled source is damaged.")?;
        let had = sheet_kits::shadcn();
        let blank = sheet_kits::Kit { id: had.id.clone(), name: had.name.clone(), homepage: had.homepage.clone(), description: had.description.clone(), url: had.url.clone(), ..Default::default() };
        let kit = sheet_kits::engine::compile(store, blank, &mut |_, _| true)?;
        println!("{} components, {} linked, {} skipped, drawn in {:?}", kit.items.len(), kit.atoms.len(), kit.skipped.len(), start.elapsed());
        let data = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("data/shadcn.json.z");
        return std::fs::write(data, sheet_kits::store::pack(&kit)?).map_err(|e| e.to_string());
    }
    let registry = "https://ui.shadcn.com/r/styles/new-york-v4/registry.json";
    let (mut sources, mut kit) = sheet_kits::registry::fetch(input.unwrap_or(registry), true, &|_, _| true)?;
    if input.is_none() {
        let colors: serde_json::Value = ureq::get("https://ui.shadcn.com/r/colors/neutral.json").call().map_err(|e| e.to_string())
            .and_then(|r| r.into_string().map_err(|e| e.to_string())).and_then(|s| serde_json::from_str(&s).map_err(|e| e.to_string()))?;
        sources.id = "shadcn".into();
        sources.vars = colors["cssVars"].clone();
        // Parts shadcn's registry ships without an example.
        let examples = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("data/examples");
        let mut files: Vec<_> = std::fs::read_dir(examples).map_err(|e| e.to_string())?.flatten().map(|e| e.path()).collect();
        files.sort();
        for path in files {
            let name = path.file_stem().and_then(|n| n.to_str()).unwrap_or_default();
            let content = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
            sources.items.push(serde_json::json!({ "name": name, "type": "registry:example", "files": [{ "path": format!("examples/{name}.tsx"), "type": "registry:example", "content": content }] }));
        }
        kit = sheet_kits::Kit { id: "shadcn".into(), name: "shadcn/ui".into(), homepage: "https://ui.shadcn.com".into(), description: "Beautifully designed components, built with Radix and Tailwind.".into(), url: kit.url, ..Default::default() };
    }
    let fetched = start.elapsed();
    let kit = sheet_kits::engine::compile(&sources, kit, &mut |_, _| true)?;
    println!("{} ({}): {} components, {} linked, read in {fetched:?}, drawn in {:?}", kit.name, kit.id, kit.items.len(), kit.atoms.len(), start.elapsed() - fetched);
    for s in &kit.skipped {
        println!("  skipped {}: {}", s.name, s.reason);
    }
    if input.is_none() {
        let data = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("data");
        for (name, bytes) in [("shadcn.json.z", sheet_kits::store::pack(&kit)?), ("shadcn.src.json.z", sheet_kits::store::pack(&sources)?)] {
            println!("  {name}: {} bytes", bytes.len());
            std::fs::write(data.join(name), bytes).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}
