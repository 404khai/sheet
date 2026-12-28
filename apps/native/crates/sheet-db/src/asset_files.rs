use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::Path;

use sha2::{Digest, Sha256};

use crate::DbError;

pub(crate) const INLINE_LIMIT: usize = 8 * 1024 * 1024;

pub(crate) fn io(error: io::Error) -> DbError {
    DbError::Invalid(format!(
        "Could not read or write asset storage ({error}). Check the Sheet data folder and disk space."
    ))
}

pub(crate) fn write(dir: &Path, id: &str, bytes: &[u8]) -> Result<String, DbError> {
    let key = format!("{:x}", Sha256::digest(bytes));
    let path = dir.join(&key);
    if path.is_file() {
        return Ok(key);
    }
    fs::create_dir_all(dir).map_err(io)?;
    let temp = dir.join(format!(".{id}.tmp"));
    let result = (|| {
        let mut file = File::options().write(true).create_new(true).open(&temp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        // The published name only ever resolves to a complete file. A concurrent writer
        // with the same hash has the same bytes.
        match fs::rename(&temp, &path) {
            Err(_) if path.is_file() => Ok(()),
            result => result,
        }
    })();
    if temp.is_file() {
        let _ = fs::remove_file(&temp);
    }
    result.map_err(io)?;
    Ok(key)
}

pub(crate) fn is_key(key: &str) -> bool {
    key.len() == 64 && key.bytes().all(|b| b.is_ascii_hexdigit())
}

pub(crate) fn read(
    dir: &Path,
    key: &str,
    media: String,
) -> Result<Option<(String, usize, Box<dyn Read + Send>)>, DbError> {
    // Legacy databases may hold other kinds of storage keys.
    if !is_key(key) {
        return Ok(None);
    }
    let f = File::open(dir.join(key)).map_err(io)?;
    let len = f.metadata().map_err(io)?.len();
    if len > crate::Db::MAX_ASSET_BYTES as u64 {
        return Err(DbError::Invalid(
            "The asset file exceeds the 1 GiB limit.".into(),
        ));
    }
    Ok(Some((media, len as usize, Box::new(f.take(len)))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asset_files_survive_until_their_last_committed_reference_is_removed() {
        let dir = tempfile::tempdir().expect("asset directory");
        let path = dir.path().join("sheet.db");
        let assets = dir.path().join("assets");
        let bytes = vec![42; INLINE_LIMIT + 1];
        let db = crate::Db::open(&path).expect("database opens");
        let design = db.create("Import").expect("design");
        let staged = crate::ImportAsset::new("one.png".into(), "image/png", &bytes);
        let bad = crate::ImportAsset::new("rejected".into(), "application/octet-stream", &[0]);
        let tx = sheet_model::Transaction::new("Import", Vec::new());
        assert!(db.apply_import(&design.id, 0, &tx, &[staged, bad]).is_err());
        assert_eq!(fs::read_dir(&assets).expect("after rollback").count(), 0);

        let a = db.create_asset(None, "one.png", "image/png", &bytes).expect("store bytes");
        let b = db.create_asset(None, "two.png", "image/png", &bytes).expect("store same bytes");
        assert_eq!(fs::read_dir(&assets).expect("asset dir").count(), 1);
        db.delete_asset(&a).expect("delete one reference");
        drop(db);
        let db = crate::Db::open(&path).expect("reopen");
        assert!(db.asset_reader(&a).expect("query").is_none());
        assert_eq!(db.asset_bytes(&b).expect("read").expect("asset").1, bytes);
        db.delete_asset(&b).expect("delete last reference");
        assert_eq!(fs::read_dir(&assets).expect("asset dir").count(), 0);
    }

    #[test]
    fn nothing_else_writes_between_the_check_and_the_delete() {
        let dir = tempfile::tempdir().expect("asset directory");
        let path = dir.path().join("sheet.db");
        let db = crate::Db::open(&path).expect("database opens");
        let id = db.create_asset(None, "one.png", "image/png", &vec![42; INLINE_LIMIT + 1]).expect("store bytes");
        let other = rusqlite::Connection::open(&path).expect("another connection");
        other.busy_timeout(std::time::Duration::ZERO).expect("no waiting");
        let write = || other.execute("UPDATE asset SET name = 'taken' WHERE id = ?1", [&id]);

        assert!(!db.delete_asset_if(&id, |_| { assert!(write().is_err()); Ok(false) }).expect("refused"));
        assert!(db.asset_bytes(&id).expect("read").is_some());
        assert_eq!(write().expect("free again"), 1);
        assert!(db.delete_asset_if(&id, |_| { assert!(write().is_err()); Ok(true) }).expect("deleted"));
        assert!(db.asset_bytes(&id).expect("read").is_none());
    }
}
