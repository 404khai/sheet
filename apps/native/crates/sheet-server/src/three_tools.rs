//! Import an agent's scene as one undoable layer or update it in place.
use crate::tools::{Call, Out, ToolError, opt_str, str_arg};
use serde_json::{Value, json};
use sheet_model::{
    ElementNode, Namespace, Node, Operation, Props, Transaction,
    ops::NodePatch,
    three::{ATTRIBUTE, Scene},
};

impl Call<'_> {
    pub(crate) fn insert_three(&self, args: &Value) -> Out {
        let code = str_arg(args, "code")?;
        let (parent, page, replace) = (opt_str(args, "parentId"), opt_str(args, "pageId"), opt_str(args, "replaceId"));
        let dim = |k: &str| match args.get(k) {
            Some(v) => v
                .as_f64()
                .filter(|n| *n > 0. && *n <= 8192.)
                .map(Some)
                .ok_or_else(|| ToolError(format!("Choose a {k} above zero and at most 8192."))),
            None => Ok(None),
        };
        let (width, height) = (dim("width")?, dim("height")?);
        let name = opt_str(args, "name");
        let (left, top) = (args["left"].as_f64(), args["top"].as_f64());
        self.edit(args, ("insertThree", code, parent, page, replace, width, height, name, left, top), |doc| {
            if page.is_some_and(|id| !doc.is_page_node(id))
                || parent.is_some_and(|id| !doc.accepts_children(id) || doc.element(id).is_none())
            {
                return Err("Choose a page or a parent that can hold layers.".into());
            }
            if let Some(id) = replace
                && doc.element(id).is_none_or(|e| !e.attributes.contains_key(ATTRIBUTE))
            {
                return Err("Pass the replaceId of an existing Three.js layer.".into());
            }
            let mut styles = Props::new();
            for (key, value, default) in [("width", width, 640.), ("height", height, 480.)] {
                if let Some(n) = value.or(replace.is_none().then_some(default)) {
                    styles.insert(key.into(), format!("{n}px"));
                }
            }
            let home = parent.or(page).map(str::to_owned);
            let free = replace.is_none() && home.as_deref().is_none_or(|id| doc.is_page_node(id));
            if free || left.is_some() || top.is_some() {
                let (x, y) = match home.as_deref() {
                    Some(id) if free && doc.is_bounded_page(&home) => {
                        doc.bounded_frame_spot(id, width.unwrap_or(640.), height.unwrap_or(480.), left, top)?
                    }
                    _ if free => doc.free_frame_spot(home.as_deref()),
                    _ => (0., 0.),
                };
                styles.insert("position".into(), "absolute".into());
                for (key, coordinate, default) in [("left", left, x), ("top", top, y)] {
                    if let Some(n) = coordinate.or(replace.is_none().then_some(default)) {
                        styles.insert(key.into(), format!("{n}px"));
                    }
                }
            }
            let pixels = |key: &str| {
                let value = doc.element(replace?)?.styles.get(key)?.strip_suffix("px")?;
                value.parse::<f64>().ok().filter(|n| n.is_finite() && *n > 0.)
            };
            let aspect = width.or_else(|| pixels("width")).unwrap_or(640.) / height.or_else(|| pixels("height")).unwrap_or(480.);
            let data = sheet_kits::engine::three(code, aspect)?;
            let scene = Scene::parse(&data)?;
            let mut attributes = Props::new();
            attributes.insert(ATTRIBUTE.into(), serde_json::to_string(&scene)?);
            if let Some(label) = name.or(replace.is_none().then_some("Three.js")) {
                attributes.insert(sheet_model::NAME_ATTRIBUTE.into(), label.into());
                attributes.insert("aria-label".into(), label.into());
            }
            let id = replace.map(str::to_owned).unwrap_or_else(|| sheet_model::new_id("element"));
            let op = if replace.is_some() {
                let patch = |props: Props| props.into_iter().map(|(k, v)| (k.to_string(), Some(v))).collect();
                let patch_styles = |props: Props| props.into_iter().map(|(k, v)| (k, Some(v))).collect();
                Operation::NodePatch {
                    id: id.clone(),
                    patch: NodePatch::Element { tag: None, attributes: patch(attributes), styles: patch_styles(styles) },
                }
            } else {
                Operation::NodeInsert {
                    node: Node::Element(ElementNode {
                        id: id.clone(),
                        order: doc.next_order(home.as_deref()),
                        parent_id: home,
                        namespace: Namespace::Html,
                        tag: "div".into(),
                        attributes,
                        styles,
                    }),
                }
            };
            let label = if replace.is_some() { "Update Three.js scene" } else { "Insert Three.js scene" };
            Ok((Transaction::new(label, vec![op]), json!({"nodeId":id,"objects":scene.objects.len()})))
        })
    }
}
