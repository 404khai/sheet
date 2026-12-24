use std::collections::HashMap;

use rusqlite::params;
use serde::{Deserialize, Serialize};
use sheet_model::NodeId;

use crate::remote::{Edit, Outgoing};
use crate::{Db, DbError, LOCAL_USER, sql};

pub const LIMIT: usize = 8;
pub const MAX_SPACING: u16 = 512;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Grid {
    pub spacing: u16,
    pub rgb: u32,
    pub opacity: u8,
    pub visible: bool,
}

fn valid(grids: &[Grid]) -> bool {
    grids.len() <= LIMIT && grids.iter().all(|g| {
        (1..=MAX_SPACING).contains(&g.spacing) && g.rgb <= 0xffffff && g.opacity <= 100
    })
}

impl Db {
    pub fn frame_grids(&self, design: &str) -> Result<HashMap<NodeId, Vec<Grid>>, DbError> {
        let mut stmt = self.conn.prepare(
            "SELECT frame_id, grids FROM design_frame_grids WHERE design_id = ?1 AND user_id = ?2"
        ).map_err(sql("read frame grids"))?;
        let rows = stmt.query_map(params![design, LOCAL_USER], |r| {
            Ok((r.get(0)?, r.get::<_, String>(1)?))
        }).map_err(sql("read frame grids"))?;
        let mut out = HashMap::new();
        for row in rows {
            let (id, json) = row.map_err(sql("read frame grids"))?;
            if let Ok(grids) = serde_json::from_str::<Vec<Grid>>(&json)
                && !grids.is_empty() && valid(&grids)
            {
                out.insert(id, grids);
            }
        }
        Ok(out)
    }

    pub fn set_frame_grids(&self, design: &str, frame: &str, grids: &[Grid]) -> Result<(), DbError> {
        if !valid(grids) {
            return Err(DbError::Invalid("Check the grid size, colour and opacity.".into()));
        }
        if grids.is_empty() {
            self.conn.execute(
                "DELETE FROM design_frame_grids WHERE design_id = ?1 AND user_id = ?2 AND frame_id = ?3",
                params![design, LOCAL_USER, frame],
            ).map_err(sql("remove frame grids"))?;
        } else {
            let json = serde_json::to_string(grids).map_err(|e| DbError::Invalid(format!("Could not encode grids ({e}).")))?;
            self.conn.execute(
                "INSERT INTO design_frame_grids (design_id, user_id, frame_id, grids) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(design_id, user_id, frame_id) DO UPDATE SET grids = excluded.grids",
                params![design, LOCAL_USER, frame, json],
            ).map_err(sql("save frame grids"))?;
        }
        self.outbox.push(|| Outgoing { edit: Edit::Grids { frame: frame.into(), grids: grids.to_vec() }, files: Vec::new() });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grids_are_local_view_state_not_document_edits() {
        let db = Db::in_memory().expect("db");
        let a = db.create("First").expect("design");
        let b = db.create("Second").expect("design");
        let grid = Grid { spacing: 8, rgb: 0x4d6bfa, opacity: 10, visible: true };
        let coarse = Grid { spacing: 32, visible: false, ..grid };
        db.set_frame_grids(&a.id, "board", &[grid, coarse]).expect("save");
        db.set_frame_grids(&a.id, "other", &[grid]).expect("other board");
        assert!(db.frame_grids(&b.id).expect("different design").is_empty());
        assert_eq!(db.revision(&a.id).expect("revision"), Some(a.revision));
        assert!(db.set_frame_grids(&a.id, "board", &[Grid { spacing: 0, ..grid }]).is_err());
        assert_eq!(db.frame_grids(&a.id).expect("read")["board"], [grid, coarse]);
        db.set_frame_grids(&a.id, "board", &[]).expect("clear");
        assert_eq!(db.frame_grids(&a.id).expect("read"), HashMap::from([("other".to_owned(), vec![grid])]));
    }
}
