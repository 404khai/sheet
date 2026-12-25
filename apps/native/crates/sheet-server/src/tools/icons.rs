use serde_json::{Value, json};
use sheet_icons::{Library, Options, Variant};
use sheet_model::{Document, Operation, Transaction, frames::{FrameSpec, frame_node}};
use sheet_render::{CaptureOptions, ImageFormat, Images};

use super::{CONTENT_KEY, Call, Out, ToolError, icon_variant, load, str_arg};

pub(super) fn libraries() -> Value {
    Value::Array(Library::ALL.into_iter().map(|library| {
        json!({
            "library": library.id(), "name": library.label(), "count": sheet_icons::count(library),
            "variants": library.variants().iter().map(|v| v.id()).collect::<Vec<_>>(),
            "defaultVariant": Variant::Regular.id(), "supportsStrokeWidth": library.stroke().is_some(),
        })
    }).collect())
}

fn choice(args: &Value) -> Result<(Library, &str, Variant), ToolError> {
    let library = Library::parse(str_arg(args, "library")?)
        .ok_or_else(|| ToolError(format!("Choose {}. Use listIconLibraries for available variants.", Library::choices())))?;
    Ok((library, str_arg(args, "name")?, icon_variant(args)?.unwrap_or_default()))
}

pub(super) fn preview(args: &Value) -> Out {
    let icons = args["icons"].as_array().filter(|items| (1..=12).contains(&items.len()))
        .ok_or("Pass 1 to 12 icon choices from searchIcons.")?;
    let size = match args.get("size") {
        Some(n) => n.as_u64().filter(|s| (12..=64).contains(s)).ok_or("Use a preview size from 12 to 64 px.")? as f64,
        None => 24.0,
    };
    let cell = size + 24.0;
    let width = cell * icons.len() as f64;
    let frame = frame_node(FrameSpec { parent: None, order: 0., name: "Icons", left: 0., top: 0., width, height: cell });
    let root = frame.id().to_owned();
    let mut ops = vec![Operation::NodeInsert { node: frame }];
    let mut legend = Vec::new();
    for (i, item) in icons.iter().enumerate() {
        let (library, name, variant) = choice(item)?;
        let opts = Options {
            parent: Some(root.clone()), size: Some(size), order: i as f64,
            at: Some((12. + cell * i as f64, 12.)), variant, ..Default::default()
        };
        let nodes = sheet_icons::nodes(library, name, &opts).ok_or_else(|| ToolError(sheet_icons::unavailable(library, name, variant)))?;
        let (_, canonical) = sheet_icons::info(nodes.first()).ok_or("No drawing found. Try searchIcons.")?;
        legend.push(json!({"library":library.id(), "name":canonical, "variant":variant.id()}));
        ops.extend(nodes.into_iter().map(|node| Operation::NodeInsert { node }));
    }
    let doc = Document::empty("icons", "Icons", 0.).apply(&Transaction::new("Preview icons", ops))?.document;
    let image = sheet_render::capture(doc.into(), &CaptureOptions {
        root: Some(&root), width: width as f32, pixel_ratio: 2., format: ImageFormat::Png, images: &Images::default(),
    })?;
    Ok(json!({ CONTENT_KEY: [
        {"type":"image", "mimeType":"image/png", "data":crate::base64_encode(&image.bytes)},
        {"type":"text", "text":json!({"leftToRight":legend,"size":size}).to_string()}
    ] }))
}

impl Call<'_> {
    pub(super) fn replace_icon(&self, args: &Value) -> Out {
        let design = str_arg(args, "designId")?;
        let id = str_arg(args, "nodeId")?;
        let (library, name, variant) = choice(args)?;
        if args["confirmed"] != true {
            return Err(ToolError("Confirm the icon replacement first, then pass confirmed:true. Nothing was changed.".into()));
        }
        let (doc, revision) = load(self.db, design)?;
        if args["expectedRevision"].as_i64() != Some(revision) {
            return Err(ToolError("Read the icon again and pass its current expectedRevision. Nothing was changed.".into()));
        }
        let ops = sheet_icons::replace_operations(&doc, id, library, name, variant).map_err(ToolError)?;
        if ops.is_empty() {
            return Ok(json!({"applied":false,"nodeId":id,"revision":revision,"changedNodeIds":[]}));
        }
        let (revision, changed) = self.apply_ops(design, revision, "Replace icon", ops)?;
        Ok(json!({"applied":true,"nodeId":id,"revision":revision,"changedNodeIds":changed}))
    }
}
