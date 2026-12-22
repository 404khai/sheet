//! Offline, revision-scoped component review. See docs/development.md.
use rusqlite::{Connection, OpenFlags, params};
use sheet_db::{Applied, Db, LOCAL_USER};
use sheet_model::{Operation, Transaction};
use std::{collections::BTreeMap, error::Error, path::Path};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn logged(conn: &Connection, design: &str, revision: i64) -> Result<Transaction> {
    let body: String = conn.query_row(
        r#"SELECT "transaction" FROM canvas_transaction
           WHERE user_id=? AND design_id=? AND target_key='main' AND revision=?"#,
        params![LOCAL_USER, design, revision],
        |row| row.get(0),
    )?;
    Ok(serde_json::from_str(&body)?)
}

fn save(db: &Db, design: &str, revision: i64, tx: Transaction) -> Result<()> {
    eprintln!("Saving {} changes in one transaction…", tx.operations.len());
    match db.apply(design, revision, &tx, "sheet-relink")? {
        Applied::Applied { revision, .. } => {
            eprintln!("Saved revision {revision}. To reverse this change use --undo {revision}.")
        }
        _ => return Err("Revision changed. Review again.".into()),
    }
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let usage = "Usage: sheet-relink DATABASE [DESIGN (--undo REV | LIBRARY_REV USAGE_REV [--apply HEAD_REV])]";
    let path = Path::new(args.first().ok_or(usage)?);
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    if args.len() == 1 {
        let mut stmt = conn.prepare(
            r#"SELECT d.id,d.name,d.revision,t.revision,t."transaction"
            FROM design d JOIN canvas_transaction t ON d.id=t.design_id AND d.user_id=t.user_id
            WHERE d.user_id=? AND d.archived_at IS NULL AND t.target_key='main'
            AND (instr(t."transaction",'"component.define"')>0 OR instr(t."transaction",'"instance.create"')>0) ORDER BY d.id,t.revision"#,
        )?;
        let mut rows = stmt.query([LOCAL_USER])?;
        while let Some(row) = rows.next()? {
            let tx: Transaction = serde_json::from_str(&row.get::<_, String>(4)?)?;
            let names: Vec<_> = tx
                .operations
                .iter()
                .filter_map(|op| match op {
                    Operation::ComponentDefine { component, .. } => Some(&component.name),
                    _ => None,
                })
                .collect();
            let uses = tx
                .operations
                .iter()
                .filter(|op| matches!(op, Operation::InstanceCreate { id: Some(_), .. }))
                .count();
            println!(
                "{} {:?} head {} revision {} {:?}, {} definitions (e.g. {:?}), {uses} instances",
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, i64>(3)?,
                tx.label,
                names.len(),
                &names[..names.len().min(3)]
            );
        }
        return Ok(());
    }
    if !matches!(args.len(), 4 | 6) || (args.len() == 6 && args[4] != "--apply") {
        return Err(usage.into());
    }
    let design = &args[1];
    let db = Db::open_worker(path)?;
    eprintln!("Loading design…");
    let (head, doc) = db.current_design(design)?;
    if head.archived_at.is_some() {
        return Err("Restore the design first.".into());
    }
    if args[2] == "--undo" && args.len() == 4 {
        let rev = args[3].parse()?;
        if rev != head.revision {
            return Err("Only the latest revision can be reversed.".into());
        }
        let mut ops = vec![];
        for op in logged(&conn, design, rev)?.operations.into_iter().rev() {
            let Operation::InstanceRelink { before, after } = op else {
                return Err("Not a relink transaction.".into());
            };
            ops.push(Operation::InstanceRelink {
                before: after,
                after: before,
            });
        }
        if ops.is_empty() {
            return Err("Empty transaction.".into());
        }
        return save(
            &db,
            design,
            rev,
            Transaction::new("Reverse component relink", ops),
        );
    }
    if args.len() == 6 && args[5].parse::<i64>()? != head.revision {
        return Err("Review the current revision first.".into());
    }
    let mut library = vec![];
    for op in logged(&conn, design, args[2].parse()?)?.operations {
        if let Operation::ComponentDefine { component, .. } = op {
            library.push(component.id);
        }
    }
    let mut ids = vec![];
    for op in logged(&conn, design, args[3].parse()?)?.operations {
        if let Operation::InstanceCreate { id: Some(id), .. } = op {
            ids.push(id);
        }
    }
    if library.is_empty() || ids.is_empty() {
        return Err(
            "Select a revision defining components and one creating instances with stable IDs."
                .into(),
        );
    }
    let mut ops = vec![];
    let mut skipped = BTreeMap::new();
    for (i, id) in ids.iter().enumerate() {
        let name = doc
            .instances
            .get(id)
            .and_then(|v| doc.components.get(&v.component_id))
            .map(|c| c.name.as_str());
        match doc.plan_relink(id, &library) {
            Ok(op) => {
                if let Operation::InstanceRelink { before, after } = &op {
                    println!(
                        "{id} {name:?} {} -> {}",
                        before.component_id, after.component_id
                    );
                }
                ops.push(op);
            }
            Err(reason) => {
                println!("{id} {name:?} skipped: {reason}");
                *skipped.entry(reason).or_insert(0usize) += 1;
            }
        }
        if (i + 1) % 100 == 0 || i + 1 == ids.len() {
            eprintln!("Reviewed {}/{}", i + 1, ids.len());
        }
    }
    eprintln!(
        "{} eligible, {} skipped: {skipped:?}",
        ops.len(),
        ids.len() - ops.len()
    );
    if args.len() == 4 {
        eprintln!("Preview only. Append --apply {} to save.", head.revision);
    } else if !ops.is_empty() {
        save(
            &db,
            design,
            head.revision,
            Transaction::new("Relink component instances", ops),
        )?;
    }
    Ok(())
}
