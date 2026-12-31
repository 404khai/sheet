//! `sheet project`: the project folders designs sync with. Agents can create
//! designs in an open project, but only the app and this CLI can open one.
use std::path::Path;

use sheet_db::{Db, DbError, repository::projects::Scope};

const HELP: &str = "sheet project open <folder>
sheet project list
sheet project sync
sheet project upgrade <folder>";

pub fn run(args: impl Iterator<Item = String>) -> i32 {
    let args: Vec<_> = args.collect();
    match execute(&args.iter().map(String::as_str).collect::<Vec<_>>()) {
        Ok(message) => {
            println!("{message}");
            0
        }
        Err(e) => {
            eprintln!("Sheet project: {e}");
            1
        }
    }
}

fn execute(args: &[&str]) -> Result<String, DbError> {
    let db = || Db::open(&sheet_db::default_path());
    match args {
        ["open", folder] => {
            let db = db()?;
            let project = db.open_project(Path::new(folder))?;
            let designs: Vec<_> = db.project_heads()?.into_iter().map(|d| serde_json::json!({"id": d.id, "name": d.name})).collect();
            Ok(serde_json::json!({"root": project.root, "designs": designs}).to_string())
        }
        ["list"] => {
            let projects: Vec<_> = db()?.projects()?.into_iter().map(|p| serde_json::json!({"root": p.root, "current": p.current})).collect();
            Ok(serde_json::Value::Array(projects).to_string())
        }
        ["sync"] => {
            let pending = db()?.sync_projects(Scope::Everything)?;
            Ok(serde_json::json!({"synced": !pending}).to_string())
        }
        ["upgrade", folder] => {
            let designs = db()?.upgrade_project(Path::new(folder))?;
            Ok(serde_json::json!({"upgraded": designs}).to_string())
        }
        _ => Err(DbError::Invalid(HELP.into())),
    }
}
