//! Pictures of every component: `cargo run -p sheet-kits --example contact -- <dir> [dark]` with
//! shadcn, or a saved kit as `<dir> <light|dark> <ui-kits/name.kit>`.

use std::sync::Arc;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let dir = std::path::PathBuf::from(args.first().map_or("contact", String::as_str));
    let dark = args.get(1).is_some_and(|a| a == "dark");
    let kit = match args.get(2) {
        Some(path) => sheet_kits::store::read(std::path::Path::new(path)).unwrap_or_else(|e| {
            eprintln!("{e}");
            std::process::exit(1);
        }),
        None => sheet_kits::shadcn().clone(),
    };
    std::fs::create_dir_all(&dir).expect("folder");
    let images = sheet_render::Images::default();
    for item in &kit.items {
        let sets = std::iter::once(("standard".to_owned(), kit.standard(item))).chain(item.examples.iter().map(|e| (e.name.clone(), e.nodes.clone())));
        for (name, layers) in sets {
            let start = std::time::Instant::now();
            let doc = match sheet_kits::stage(&kit, &layers, dark) {
                Ok(d) => d,
                Err(e) => { println!("{} / {name}: {e}", item.name); continue }
            };
            let staged = start.elapsed();
            let prepared = sheet_render::lay_out_recorded(&doc, &None, &images);
            match sheet_render::capture::thumbnail_prepared(Arc::new(doc), prepared, (420.0, 320.0), 16.0, 1.0, &images) {
                Ok(Some(px)) => {
                    let path = dir.join(format!("{}--{}.png", item.name.replace('/', "_"), name.replace([' ', '/'], "_")));
                    std::fs::write(path, sheet_render::capture::encode_png(&px).expect("png")).expect("write");
                    if start.elapsed().as_millis() > 200 { println!("{} / {name}: staged in {staged:?}, drawn in {:?}", item.name, start.elapsed()) }
                }
                Ok(None) => println!("{} / {name}: empty", item.name),
                Err(e) => println!("{} / {name}: {e}", item.name),
            }
        }
    }
}
