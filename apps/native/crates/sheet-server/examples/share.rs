//! Shares a design on this machine only, to try the browser pages without a Cloudflare tunnel:
//! `cargo run -p sheet-server --example share -- <sheet.db> [design]`.

use std::path::PathBuf;
use std::time::Duration;

use sheet_db::{Db, Listing};
use sheet_server::share::{Target, Viewer};

const PORT: u16 = 4177;

fn main() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    let path = PathBuf::from(args.next().ok_or("Name a copy of a sheet.db to share from.")?);
    let db = Db::open(&path).map_err(|e| e.to_string())?;
    let design = match args.next() {
        Some(id) => id,
        None => match db.design_heads(Listing::Active).map_err(|e| e.to_string())?.first() {
            Some(head) => head.id.clone(),
            None => db.create("Shared design").map_err(|e| e.to_string())?.id,
        },
    };
    let viewer = Viewer::start(&path, format!("localhost:{PORT}"), PORT)?;
    let target = || Target { design: design.clone(), page: None };
    let (view, edit) = (viewer.share(target())?, viewer.share_editing(target())?);
    println!("View: {}\nEdit: {}", view.url().replace("https:", "http:"), edit.url().replace("https:", "http:"));
    loop { std::thread::sleep(Duration::from_secs(60)); }
}
