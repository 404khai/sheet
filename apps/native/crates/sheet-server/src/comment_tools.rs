//! MCP review tools. A claim is a short lease, and fixes wait on Sheet's existing branch review.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use sheet_db::comments::{Anchor, Comment, ImageSize, Markup, NewComment, Position, Status};
use sheet_model::{Document, Node, PageId};

use crate::presence::CLAIM_MS;
use crate::tools::{CONTENT_KEY, Ctx, Out, ToolError, design_images, iso, load, opt_str, str_arg};

/// Leave at least two HTTP workers free for writes and other calls.
static WAITERS: AtomicUsize = AtomicUsize::new(0);
struct WaitSlot;
impl WaitSlot {
    fn take() -> Result<Self, ToolError> {
        WAITERS
            .try_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                (n < 2).then_some(n + 1)
            })
            .map(|_| Self)
            .map_err(|_| {
                ToolError(
                    "Two agents are already waiting. Use listComments or retry shortly.".into(),
                )
            })
    }
}
impl Drop for WaitSlot {
    fn drop(&mut self) {
        WAITERS.fetch_sub(1, Ordering::Release);
    }
}

fn status_json(status: &Status) -> Value {
    let mut json = json!(status);
    // Only the server needs the session identifier used to enforce the lease.
    if let Some(obj) = json.as_object_mut() {
        obj.remove("session");
    }
    json
}

fn ids(args: &Value, plural: &str, singular: &str) -> Result<Vec<String>, ToolError> {
    if let Some(value) = args.get(plural) {
        let values = value
            .as_array()
            .ok_or_else(|| ToolError(format!("Pass {plural} as an array of IDs.")))?;
        if values.is_empty() || values.len() > 100 {
            return Err(ToolError(format!("Pass 1 to 100 IDs in {plural}.")));
        }
        let mut out = Vec::with_capacity(values.len());
        for v in values {
            let id = v
                .as_str()
                .filter(|s| !s.is_empty())
                .ok_or_else(|| ToolError(format!("Each member of {plural} must be an ID.")))?;
            if !out.iter().any(|item| item == id) {
                out.push(id.to_owned());
            }
        }
        return Ok(out);
    }
    Ok(vec![str_arg(args, singular)?.to_owned()])
}

fn page(doc: &Document, c: &Comment) -> PageId {
    match &c.anchor {
        Anchor::Node { node_id, .. } | Anchor::Text { node_id, .. }
            if doc.nodes.contains_key(node_id) =>
        {
            sheet_render::page_of(doc, node_id)
        }
        _ => c.anchor.position().and_then(|p| p.page_id),
    }
}

fn record(doc: &Document, c: &Comment, include_html: bool) -> Value {
    let exists = doc.nodes.contains_key(&c.node_id);
    let mut record = json!({
        "id": c.id, "threadId": c.id, "nodeId": c.node_id, "nodeLabel": c.node_label,
        "body": c.body, "author": c.author, "resolved": c.resolved_at.is_some(), "createdAt": iso(c.created_at),
        "nodeExists": exists, "html": (exists && include_html).then(|| doc.node_html(&c.node_id)),
        "anchor": c.anchor, "status": status_json(&c.status), "messages": c.messages, "markup": c.markup,
        "allowDirectFix": c.allow_direct,
        "pageId": page(doc, c),
    });
    let count: usize = c.messages.iter().map(|m| m.attachments.len()).sum();
    if count > 0 {
        record["attachmentCount"] = json!(count);
        record["attachmentHint"] = json!("Use getCommentContext with the threadId to view pictures, or add attachmentId to retrieve one picture.");
    }
    record
}

fn element_id<'a>(doc: &'a Document, id: &'a str) -> Option<&'a str> {
    match doc.nodes.get(id)? {
        Node::Element(_) => Some(id),
        Node::Text(text) => text.parent_id.as_deref(),
    }
}

fn drawn_ancestor<'a>(doc: &'a Document, layout: &sheet_layout::Layout, mut id: &'a str) -> Option<usize> {
    loop {
        if let Some(&index) = layout.by_node.get(id) {
            return Some(index);
        }
        id = doc.nodes.get(id)?.parent_id()?;
    }
}

fn fixed_position(
    doc: &Document,
    id: &str,
    at: [f32; 2],
    images: &sheet_render::Images,
) -> Option<Position> {
    let element = element_id(doc, id)?;
    let page_id = sheet_render::page_of(doc, element);
    let (_, layout) = sheet_render::lay_out(doc, &page_id, images);
    let [x, y, w, h] = layout.boxes[drawn_ancestor(doc, &layout, element)?].rect;
    Some(Position {
        page_id,
        at: [x + w * at[0], y + h * at[1]],
    })
}

fn crop_area(
    doc: &Document,
    c: &Comment,
    page: &PageId,
    images: &sheet_render::Images,
) -> Option<([f32; 4], Vec<Markup>)> {
    let padded = |[x, y, w, h]: [f32; 4]| [x - 24.0, y - 24.0, w + 48.0, h + 48.0];
    match &c.anchor {
        Anchor::Region { rect, .. } => return Some((padded(*rect), Vec::new())),
        Anchor::Node { node_id, .. } | Anchor::Text { node_id, .. }
            if doc.nodes.contains_key(node_id) =>
        {
            let (styled, layout) = sheet_render::lay_out(doc, page, images);
            if let Anchor::Text { start, end, .. } = &c.anchor
                && let Some(Node::Text(node)) = doc.nodes.get(node_id)
                && let Some(owner) = node.parent_id.as_ref().and_then(|id| styled.by_id.get(id))
                && let Some(b) = layout.boxes.iter().find(|b| b.styled == *owner && matches!(&b.content, sheet_layout::Content::Text(run) if run.text == node.text))
                && let sheet_layout::Content::Text(run) = &b.content
            {
                let [x, y, w, h] = b.rect;
                let rects: Vec<_> = sheet_render::text_host::review_text_boxes(run, [w, h], *start, *end)
                    .into_iter().map(|[left, top, w, h]| [x + left, y + top, w, h]).collect();
                if let Some([left, top, right, bottom]) = rects.iter().map(|[x, y, w, h]| [*x, *y, x + w, y + h])
                    .reduce(|[x, y, r, b], [nx, ny, nr, nb]| [x.min(nx), y.min(ny), r.max(nr), b.max(nb)])
                {
                    let ink = rects.into_iter().map(|rect| Markup::Highlight { rect }).collect();
                    return Some((padded([left, top, right - left, bottom - top]), ink));
                }
            }
            if let Some(box_id) = drawn_ancestor(doc, &layout, node_id) {
                return Some((padded(layout.boxes[box_id].rect), Vec::new()));
            }
        }
        _ => {}
    }
    c.anchor
        .position()
        .map(|p| ([p.at[0] - 100.0, p.at[1] - 75.0, 200.0, 150.0], Vec::new()))
}

impl Ctx<'_> {
    fn comment_author(&self) -> String {
        sheet_db::comments::agent_author(&self.agent.name, &self.agent.session)
    }

    pub(crate) fn comments_tool(&self, name: &str, args: &Value) -> Out {
        let design = str_arg(args, "designId")?;
        match name {
            "listComments" | "waitForComments" => return self.comments_list(name, design, args),
            _ if self.agent.session.is_empty() && name != "getCommentContext" => {
                return Err(ToolError("Initialize a new MCP session before changing comments.".into()));
            }
            "createComment" => return self.create_comment(design, args),
            "claimComment" if args.get("commentIds").is_some() => {
                let ids = ids(args, "commentIds", "commentId")?;
                let refs: Vec<_> = ids.iter().map(String::as_str).collect();
                let statuses = self.db.claim_comments(
                    design,
                    &refs,
                    self.agent.kind.label(),
                    &self.agent.session,
                    &self.agent.name,
                    CLAIM_MS,
                )?;
                return Ok(
                    json!({ "claimed": ids.into_iter().zip(statuses).map(|(id, status)| json!({ "commentId": id, "status": status_json(&status) })).collect::<Vec<_>>() }),
                );
            }
            "proposeFix" => {
                let ids = ids(args, "commentIds", "commentId")?;
                let refs: Vec<_> = ids.iter().map(String::as_str).collect();
                let branch = str_arg(args, "draftId")?;
                self.db
                    .propose_comment_fix(design, &refs, branch, &self.agent.session)?;
                return Ok(json!({ "commentIds": ids, "draftId": branch, "status": "proposed" }));
            }
            _ => {}
        }
        let id = opt_str(args, "threadId").map_or_else(|| str_arg(args, "commentId"), Ok)?;
        match name {
            "getCommentContext" => self.comment_context(design, id, args),
            "replyToComment" => {
                let reply = self.db.reply_to_comment(
                    design,
                    id,
                    &self.comment_author(),
                    str_arg(args, "body")?,
                )?;
                Ok(json!({ "commentId": id, "message": reply }))
            }
            "editCommentMessage" => {
                let message = str_arg(args, "messageId")?;
                self.db.edit_comment_message(
                    design,
                    id,
                    message,
                    &self.comment_author(),
                    str_arg(args, "body")?,
                )?;
                Ok(json!({ "commentId": id, "messageId": message }))
            }
            "reactToComment" => {
                let message = str_arg(args, "messageId")?;
                let agree = args.get("agree").and_then(Value::as_bool).unwrap_or(true);
                self.db
                    .set_comment_agreement(design, id, message, &self.comment_author(), agree)?;
                Ok(json!({ "commentId": id, "messageId": message, "agree": agree }))
            }
            "claimComment" => {
                let status = self.db.claim_comment(
                    design,
                    id,
                    self.agent.kind.label(),
                    &self.agent.session,
                    &self.agent.name,
                    CLAIM_MS,
                )?;
                Ok(json!({ "commentId": id, "status": status_json(&status) }))
            }
            "resolveComment" => {
                let resolved = args
                    .get("resolved")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                let transactions = if args.get("transactionIds").is_some() {
                    ids(args, "transactionIds", "transactionId")?
                } else {
                    Vec::new()
                };
                let status = self.db.resolve_comment_thread(
                    design,
                    id,
                    resolved,
                    &self.agent.name,
                    Some(&self.agent.session),
                    &transactions,
                )?;
                Ok(json!({ "commentId": id, "resolved": resolved, "status": status_json(&status) }))
            }
            _ => Err(ToolError(format!("Unknown comment tool {name}."))),
        }
    }

    fn comments_list(&self, name: &str, design: &str, args: &Value) -> Out {
        let wait = name == "waitForComments";
        let _slot = wait.then(WaitSlot::take).transpose()?;
        let draft = opt_str(args, "draftId");
        let (mut doc, mut revision) = load(self.db, design, draft)?;
        let timeout = args
            .get("timeoutMs")
            .and_then(Value::as_u64)
            .unwrap_or(15_000)
            .clamp(100, 20_000);
        let deadline = Instant::now() + Duration::from_millis(if wait { timeout } else { 0 });
        let status = opt_str(args, "status").unwrap_or("open");
        let node = opt_str(args, "nodeId");
        let page_id = args.get("pageId");
        let author = opt_str(args, "author");
        let agent = opt_str(args, "agent");
        let kind = self.agent.kind.label();
        loop {
            if wait && page_id.is_some() {
                let stored = match draft {
                    Some(id) => self.db.draft_revision(design, id)?,
                    None => self.db.revision(design)?,
                };
                if stored != Some(revision) {
                    (doc, revision) = load(self.db, design, draft)?;
                }
            }
            let threads: Vec<_> = self
                .db
                .comments(design)?
                .into_iter()
                .filter(|c| {
                    if wait {
                        let now = sheet_db::now_ms();
                        match &c.status {
                            Status::Assigned { .. } => {
                                c.status.claimable(kind, &self.agent.session, now)
                            }
                            Status::Working { expires, .. } => {
                                *expires <= now
                                    && c.status.claimable(kind, &self.agent.session, now)
                            }
                            _ => false,
                        }
                    } else {
                        match status {
                            "all" => true,
                            "open" => c.resolved_at.is_none(),
                            s => c.status.kind() == s,
                        }
                    }
                })
                .filter(|c| node.is_none_or(|n| c.anchor.node_ids().iter().any(|id| id == n)))
                .filter(|c| page_id.is_none_or(|p| p.as_str() == page(&doc, c).as_deref()))
                .filter(|c| author.is_none_or(|a| c.author.eq_ignore_ascii_case(a)))
                .filter(|c| {
                    agent.is_none_or(|a| {
                        c.status
                            .agent()
                            .is_some_and(|name| name.eq_ignore_ascii_case(a))
                    })
                })
                .collect();
            if !threads.is_empty() || Instant::now() >= deadline {
                let records = Value::Array(threads.iter().map(|c| record(&doc, c, !wait)).collect());
                return if wait && args["includeImage"] != false {
                    self.with_pictures(design, &threads, records, Vec::new(), None)
                } else {
                    Ok(records)
                };
            }
            std::thread::sleep(
                deadline
                    .saturating_duration_since(Instant::now())
                    .min(Duration::from_millis(200)),
            );
        }
    }

    fn create_comment(&self, design: &str, args: &Value) -> Out {
        let (doc, _) = load(self.db, design, opt_str(args, "draftId"))?;
        let mut anchor: Anchor = match args.get("anchor") {
            Some(value) => serde_json::from_value(value.clone())
                .map_err(|e| ToolError(format!("Invalid comment anchor ({e}).")))?,
            None => Anchor::Node {
                node_id: str_arg(args, "nodeId")?.to_owned(),
                at: None,
                fallback: None,
            },
        };
        anchor.validate(&doc)?;
        match &mut anchor {
            Anchor::Node {
                node_id,
                at,
                fallback,
            } if fallback.is_none() => {
                *fallback = fixed_position(
                    &doc,
                    node_id,
                    at.unwrap_or([1.0, 0.0]),
                    &design_images(self.db, &doc),
                );
            }
            Anchor::Text {
                node_id, fallback, ..
            } if fallback.is_none() => {
                *fallback =
                    fixed_position(&doc, node_id, [0.5, 0.0], &design_images(self.db, &doc));
            }
            _ => {}
        }
        let label = match &anchor {
            Anchor::Node { node_id, .. } | Anchor::Text { node_id, .. } => doc.layer_name(node_id),
            Anchor::Region { .. } => "Region".into(),
            Anchor::Canvas { .. } => "Canvas".into(),
        };
        let markup: Vec<Markup> = args
            .get("markup")
            .map(|v| serde_json::from_value(v.clone()))
            .transpose()
            .map_err(|e| ToolError(format!("Invalid comment markup ({e}).")))?
            .unwrap_or_default();
        let c = self.db.create_comment_thread(
            design,
            NewComment {
                anchor,
                label: &label,
                body: str_arg(args, "body")?,
                author: &self.comment_author(),
                markup,
                assign: None,
            },
        )?;
        Ok(record(&doc, &c, false))
    }

    fn comment_context(&self, design: &str, id: &str, args: &Value) -> Out {
        let draft = opt_str(args, "draftId");
        let (doc, revision) = load(self.db, design, draft)?;
        let c = self.db.comment(design, id)?;
        let mut nodes = Vec::new();
        let mut ids = Vec::new();
        for node in c.anchor.node_ids().iter().take(20) {
            let Some(element) = element_id(&doc, node) else {
                continue;
            };
            if !ids.contains(&element) {
                ids.push(element);
            }
            let instance = doc
                .instances
                .values()
                .find(|i| i.root_id == element || i.bindings.contains_key(element));
            let text = match (&c.anchor, doc.nodes.get(node)) {
                (Anchor::Text { start, end, .. }, Some(Node::Text(t))) => t.text.get(*start..*end),
                _ => None,
            };
            nodes.push(json!({
                "id": node, "html": doc.node_html(node), "text": text,
                "component": instance.map(|i| json!({ "id": i.component_id, "name": doc.components.get(&i.component_id).map(|comp| &comp.name), "props": i.props })),
            }));
        }
        let computed = if ids.is_empty() {
            Value::Null
        } else {
            // A comment on Main has no draft; naming one as null is not the same as leaving it out.
            let mut styles = json!({ "designId": design, "nodeIds": ids });
            if let Some(draft) = draft {
                styles["draftId"] = json!(draft);
            }
            self.get_computed_styles(&styles)?
        };
        let page_id = page(&doc, &c);
        let mut result = json!({ "thread": record(&doc, &c, false), "revision": revision, "nodes": nodes, "computed": computed });
        if args.get("includeActivity").and_then(Value::as_bool) == Some(true) {
            result["activity"] = json!(self.db.comment_activity(design, id)?);
        }
        if !args
            .get("includeImage")
            .and_then(Value::as_bool)
            .unwrap_or(true)
        {
            return Ok(result);
        }
        let only = opt_str(args, "attachmentId");
        let mut blocks = Vec::new();
        if only.is_none() {
            let images = design_images(self.db, &doc);
            if let Some((rect, mut markup)) = crop_area(&doc, &c, &page_id, &images) {
                markup.extend(c.markup.iter().cloned());
                result["crop"] = json!({ "pageId": page_id, "rect": rect });
                match sheet_render::capture::capture_region(doc, &page_id, rect, &markup, &images) {
                    Ok(image) => blocks.push(json!({
                        "type": "image", "mimeType": image.format.mime(), "data": crate::base64_encode(&image.bytes)
                    })),
                    Err(error) => result["imageError"] = json!(error.to_string()),
                }
            } else {
                result["imageError"] = json!("No drawn area remains for this comment.");
            }
        }
        self.with_pictures(design, &[c], result, blocks, only)
    }

    /// Preserve the JSON record as the first block. The optional canvas crop comes
    /// first, then the reference pictures in message order, each with its own label.
    fn with_pictures(
        &self, design: &str, threads: &[Comment], record: Value, mut blocks: Vec<Value>, only: Option<&str>,
    ) -> Out {
        let mut sent = 0;
        let mut bytes = 0;
        'threads: for thread in threads {
            for message in &thread.messages {
                for pic in &message.attachments {
                    if only.is_some_and(|id| id != pic.id) { continue; }
                    // A large batch must not turn a short poll into an unbounded response.
                    if sent >= 4 || bytes >= 8 * 1024 * 1024 {
                        blocks.push(json!({ "type": "text", "text": "More pictures are listed in messages[].attachments. Call getCommentContext with the threadId and attachmentId for any remaining picture." }));
                        break 'threads;
                    }
                    let png = self.db.comment_image(design, &thread.id, &pic.id, ImageSize::Full)?;
                    bytes += png.len();
                    sent += 1;
                    blocks.push(json!({ "type": "text", "text": json!({
                        "threadId": thread.id, "messageId": message.id, "attachment": pic
                    }).to_string() }));
                    blocks.push(json!({ "type": "image", "mimeType": "image/png", "data": crate::base64_encode(&png) }));
                }
            }
        }
        if only.is_some() && sent == 0 {
            return Err(ToolError("That picture is not attached to this thread. Check messages[].attachments.".into()));
        }
        if blocks.is_empty() { return Ok(record); }
        blocks.insert(0, json!({ "type": "text", "text": record.to_string() }));
        Ok(json!({ (CONTENT_KEY): blocks }))
    }
}
