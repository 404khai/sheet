//! Serves the web version on this machine only, to try it without a Cloudflare tunnel:
//! `cargo run -p sheet-server --example web -- <copy of a sheet.db>`. It prints a new pairing code
//! each time one is used up.

use std::path::PathBuf;
use std::time::Duration;

use sheet_db::Db;
use sheet_server::web::Web;

const PORT: u16 = 4177;

fn main() -> Result<(), String> {
    let path = PathBuf::from(std::env::args().nth(1).ok_or("Name a copy of a sheet.db to serve.")?);
    let db = Db::open(&path).map_err(|e| e.to_string())?;
    let _sync = sheet_db::repository::projects::SyncWorker::start(&path).map_err(|e| e.to_string())?;
    drop(db);
    let web = Web::start(&path, format!("localhost:{PORT}"), PORT)?;
    println!("Open http://localhost:{PORT}");
    loop {
        if web.code().is_none() {
            web.new_code()?;
            if let Some((code, _)) = web.code() { println!("Code: {code}"); }
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}
