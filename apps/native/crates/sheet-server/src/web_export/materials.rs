//! Browser output has no Rune lens. Bake the current appearance into the
//! projected copy only. Authored HTML, CSS and the stored document stay intact.

use sheet_css::{Env, StyledTree};
use sheet_model::{Document, Node, Override, material::PROPERTY};

/// Convert the computed style so variables, "none" and local tint overrides
/// have the same meaning as on the resting canvas.
pub(crate) fn for_browser(doc: &mut Document) -> bool {
    if !doc.stylesheets.values().any(|s| s.rules.values().any(|r| r.declarations.contains_key(PROPERTY)))
        && !doc.nodes.values().any(|n| n.as_element().is_some_and(|e| e.styles.contains_key(PROPERTY)))
    {
        return false;
    }
    let mut roots = doc.roots.clone();
    for component in doc.components.values() {
        roots.extend(component.template_root_ids.iter().filter(|id| doc.nodes.contains_key(id)).cloned());
    }
    let styled = StyledTree::build(doc, &roots, Env { viewport: sheet_render::page_box(doc, &None) });
    for sheet in doc.stylesheets.values_mut() {
        for rule in sheet.rules.values_mut() {
            rule.declarations.remove(PROPERTY);
        }
    }
    for (id, node) in doc.nodes.iter_mut() {
        let Node::Element(e) = node else { continue };
        e.styles.remove(PROPERTY);
        let Some(at) = styled.by_id.get(id) else { continue };
        let s = &styled.nodes[*at].style;
        let Some(fx) = &s.effects else { continue };
        let Some(material) = fx.material else { continue };
        if let Some(tint) = s.box_color() {
            e.styles.insert("background-color".into(), tint.to_hex());
        }
        let filter = fx.backdrop_css();
        e.styles.insert("-webkit-backdrop-filter".into(), filter.clone());
        e.styles.insert("backdrop-filter".into(), filter);
        if material.kind.glass() && fx.shadows.is_empty() {
            e.styles.insert("box-shadow".into(), "inset 0 1px 0 #ffffff80,inset 0 -1px 3px #00000021".into());
        }
    }
    // Component writers apply these separately over the exported template.
    for instance in doc.instances.values_mut() {
        for (id, value) in &mut instance.overrides {
            let (Override::Attributes { properties, .. } | Override::CustomProperties { properties }) = value else { continue };
            if properties.remove(PROPERTY).is_some() && let Some(e) = doc.nodes.get(id).and_then(Node::as_element) {
                for key in ["background-color", "backdrop-filter", "-webkit-backdrop-filter", "box-shadow"] {
                    properties.insert(key.into(), e.styles.get(key).cloned());
                }
            }
        }
    }
    true
}
