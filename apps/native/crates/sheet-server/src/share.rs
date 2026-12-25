//! View-only web links: a design marked public on the hosted web version. Only the read-only
//! viewer is reachable, never the loopback MCP server.

use serde_json::{Value, json};

use crate::tools::{Ctx, Out, ToolError, load, opt_str, str_arg};
use crate::web::{HOST, device_id};

fn link(ctx: &Ctx<'_>, design: &str) -> Result<String, ToolError> {
    let device = device_id(ctx.db).map_err(ToolError)?;
    Ok(format!("https://{HOST}/d/{device}/{design}"))
}

pub(crate) fn share(ctx: &Ctx<'_>, args: &Value) -> Out {
    let design = str_arg(args, "designId")?;
    let (_, revision) = load(ctx.db, design)?;
    let url = link(ctx, design)?;
    match ctx.db.set_public(design, true) {
        Ok(()) => {}
        Err(sheet_db::DbError::NotFound { .. }) => {
            return Err(ToolError("This design is archived, so it cannot be shared. Restore it first, then share again. Nothing was changed.".into()));
        }
        Err(error) => return Err(error.into()),
    }
    Ok(json!({ "designId": design, "public": true, "url": url, "revision": revision, "localOnly": false }))
}

pub(crate) fn stop(ctx: &Ctx<'_>, args: &Value) -> Out {
    if args.get("confirmed").and_then(Value::as_bool) != Some(true) {
        return Err(ToolError("Stopping sharing ends public access to this design. Ask the user first, then pass confirmed: true. Nothing was changed.".into()));
    }
    let design = str_arg(args, "designId")?;
    load(ctx.db, design)?;
    ctx.db.set_public(design, false)?;
    Ok(json!({ "designId": design, "public": false, "stopped": true }))
}

pub(crate) fn list(ctx: &Ctx<'_>, args: &Value) -> Out {
    if let Some(design) = opt_str(args, "designId") {
        load(ctx.db, design)?;
        let public = ctx.db.is_public(design)?;
        let url = if public { Some(link(ctx, design)?) } else { None };
        return Ok(json!({ "designId": design, "public": public, "url": url }));
    }
    let mut shares = Vec::new();
    for design in ctx.db.public_designs()? {
        let name = ctx.db.get(&design).ok().map(|record| record.summary.name);
        shares.push(json!({ "designId": design, "name": name, "url": link(ctx, &design)? }));
    }
    Ok(json!({ "shares": shares }))
}

#[cfg(test)]
mod tests;
