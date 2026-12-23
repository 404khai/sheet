//! Hand-offs: a signed, expiring link that gives an outside agent one design's document, its
//! HTML and CSS, and its assets, without MCP. Tokens are `base64url(claims).base64url(hmac)`
//! with HMAC-SHA256, the same as the TS server made, so links it handed out still open.

use std::io::{self, Write};
use std::path::Path;

use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::Sha256;
use sheet_db::b64;
use sheet_db::{Db, now_ms};
use sheet_model::Document;

pub const TTL_SECONDS: i64 = 7 * 24 * 60 * 60;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Claims {
    pub design_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft_id: Option<String>,
    pub user_id: String,
    /// Seconds since the epoch.
    pub expires_at: i64,
    pub nonce: String,
}

fn configured_secret() -> Option<String> {
    std::env::var("SHEET_HANDOFF_SECRET").ok().filter(|key| key.len() >= 16)
}

pub(crate) fn existing_secret(data_dir: &Path) -> Option<String> {
    configured_secret().or_else(|| read_key(&data_dir.join("handoff.key")).ok())
}

/// The signing secret: `SHEET_HANDOFF_SECRET`, else `handoff.key` beside the database,
/// created with 32 random bytes the first time.
pub fn secret(data_dir: &Path) -> Result<String, String> {
    if let Some(key) = configured_secret() {
        return Ok(key);
    }
    let path = data_dir.join("handoff.key");
    match read_key(&path) {
        Ok(key) => return Ok(key),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("Could not read the hand-off key: {e}")),
    }
    let mut bytes = [0u8; 32];
    getrandom::getrandom(&mut bytes).map_err(|e| format!("no randomness for a hand-off key ({e})"))?;
    let key = b64::encode_url(&bytes);
    let dir = if data_dir.as_os_str().is_empty() { Path::new(".") } else { data_dir };
    let mut file = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
    file.write_all(key.as_bytes()).map_err(|e| e.to_string())?;
    // Publish only a complete key. HTTP workers or another process can create it first.
    match file.persist_noclobber(&path) {
        Ok(_) => Ok(key),
        Err(e) if e.error.kind() == io::ErrorKind::AlreadyExists => read_key(&path).map_err(|e| e.to_string()),
        Err(e) => Err(format!("Could not save the hand-off key: {}", e.error)),
    }
}

fn read_key(path: &Path) -> io::Result<String> {
    let secret = std::fs::read_to_string(path)?;
    let key = secret.trim();
    if key.len() < 32 {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "the saved key is too short"));
    }
    Ok(key.to_owned())
}

/// Shows that a server holds `secret` without either side sending it or a token. The prefix
/// keeps a proof from ever passing as a link signature.
pub(crate) fn proof(secret: &str, challenge: &str) -> Option<String> {
    if challenge.is_empty() || challenge.len() > 64 || !challenge.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_')) {
        return None;
    }
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).ok()?;
    mac.update(b"sheet-ready:");
    mac.update(challenge.as_bytes());
    Some(b64::encode_url(&mac.finalize().into_bytes()))
}

/// A link token for `design` (and branch `draft`), and when it expires (ms).
pub fn create(secret: &str, design: &str, draft: Option<&str>) -> Result<(String, i64), String> {
    let mut nonce = [0u8; 16];
    getrandom::getrandom(&mut nonce).map_err(|e| e.to_string())?;
    let claims = Claims { design_id: design.into(), draft_id: draft.map(Into::into), user_id: sheet_db::LOCAL_USER.into(), expires_at: now_ms() / 1000 + TTL_SECONDS, nonce: b64::encode_url(&nonce) };
    let payload = b64::encode_url(&serde_json::to_vec(&claims).map_err(|e| e.to_string())?);
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).map_err(|e| e.to_string())?;
    mac.update(payload.as_bytes());
    let sig = b64::encode_url(&mac.finalize().into_bytes());
    Ok((format!("{payload}.{sig}"), claims.expires_at * 1000))
}

/// The claims of a valid, unexpired token.
pub fn read(secret: &str, token: &str) -> Option<Claims> {
    if token.len() > 2000 {
        return None;
    }
    let mut parts = token.split('.');
    let (payload, sig) = (parts.next()?, parts.next()?);
    if parts.next().is_some() {
        return None;
    }
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).ok()?;
    mac.update(payload.as_bytes());
    mac.verify_slice(&b64::decode(sig)?).ok()?;
    let claims: Claims = serde_json::from_slice(&b64::decode(payload)?).ok()?;
    let ok = !claims.design_id.is_empty()
        && claims.design_id.len() <= 128
        && claims.user_id == sheet_db::LOCAL_USER
        && claims.draft_id.as_ref().is_none_or(|d| !d.is_empty() && d.len() <= 128)
        && claims.expires_at > now_ms() / 1000;
    ok.then_some(claims)
}

fn target(db: &Db, claims: &Claims) -> Option<(String, Document, i64, i64)> {
    let main = db.get(&claims.design_id).ok()?;
    let (document, revision, updated) = match &claims.draft_id {
        Some(id) => {
            let (d, _, doc) = db.draft(&claims.design_id, id).ok()?;
            (doc, d.revision, d.updated_at)
        }
        None => (main.document, main.summary.revision, main.summary.updated_at),
    };
    Some((main.summary.name, document, revision, updated))
}

pub(crate) fn references_asset(db: &Db, claims: &Claims, id: &str) -> bool {
    target(db, claims).is_some_and(|(_, doc, _, _)| sheet_render::asset_ids_in(&doc).iter().any(|asset| asset == id))
}

/// The hand-off payload (`sheet.design-handoff` v4), or `None` when the design is gone.
pub fn payload(db: &Db, token: &str, claims: &Claims, origin: &str) -> Option<Value> {
    let (name, doc, revision, updated) = target(db, claims)?;
    let ids = sheet_render::asset_ids_in(&doc);
    let assets: Vec<Value> = db
        .assets(sheet_db::AssetScope::All)
        .ok()?
        .into_iter()
        .filter(|(id, ..)| ids.contains(id))
        .map(|(id, name, media, size)| {
            json!({ "id": id, "name": name, "mediaType": media, "size": size, "source": format!("/api/asset/{id}"), "url": format!("{origin}/api/handoff/{token}/asset/{id}") })
        })
        .collect();
    Some(json!({
        "schema": "sheet.design-handoff",
        "version": 4,
        "assets": assets,
        "design": {
            "id": claims.design_id, "name": name, "updatedAt": crate::tools::iso(updated), "revision": revision,
            "html": doc.portable_html(), "css": doc.to_css(), "document": doc,
        },
        "guidance": {
            "sourceOfTruth": "WebDocument is authored HTML and CSS as structured data. Render the included HTML and CSS directly.",
            "hierarchy": "Use parentId and numeric order to reconstruct the DOM. Template roots are definitions, not rendered content.",
            "cascade": "Stylesheets apply in stylesheetOrder and rules in ruleOrder. The browser resolves authored conditions.",
            "components": "Instances are ordinary nodes plus bindings and explicit overrides.",
            "computed": "Computed styles and geometry are browser output and are never stored.",
        },
    }))
}
