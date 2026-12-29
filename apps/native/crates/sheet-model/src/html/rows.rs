//! Expand a repeated HTML row before the importer assigns IDs and sibling order.
//! Cells fill existing text and attribute values. They never become markup.

use super::{ExpansionBudget, IconResolver, Raw, decode, expand_icon};

const MAX_ROWS: usize = 128;
const COLUMNS: usize = 16;
const LAYER_BYTES: usize = 1024;
// The longest escape written back to Raw::Text is five bytes per input byte.
const RAW_TEXT_BYTES: usize = LAYER_BYTES * "&amp;".len();

const FORMAT: &str = "Use data-sheet-repeat='rows:Tea|3;Coffee|4' with {0}, {1} in the row. Supply every field and use each one. Nothing was imported.";
const SIZE: &str = "Split the repeated rows or use ordinary HTML. Limit each group to 128 rows, each row to 16 fields and each layer to 1 KiB of text or attributes. Nothing was imported.";
const TEMPLATE: &str = "Use plain HTML rows with class, style, data-name, title, aria-label or sheet-icon. Leave out IDs and nested repeats. Nothing was imported.";

pub(super) fn expand(out: &mut Vec<Raw>, template: &Raw, data: &str, budget: &mut ExpansionBudget, icons: Option<IconResolver>) -> Result<(), String> {
    for (i, record) in data.split(';').enumerate() {
        if i >= MAX_ROWS || record.len() > COLUMNS * LAYER_BYTES { return Err(SIZE.into()); }
        let fields: Vec<_> = record.split('|').take(COLUMNS + 1).collect();
        if fields.len() > COLUMNS { return Err(SIZE.into()); }
        if record.trim().is_empty() { return Err(FORMAT.into()); }
        let mut row = Row { fields, used: 0 };
        let copy = row.layer(template, budget, icons)?;
        if row.used != (1 << row.fields.len()) - 1 { return Err(FORMAT.into()); }
        out.push(copy);
    }
    Ok(())
}

struct Row<'a> {
    fields: Vec<&'a str>,
    used: u32,
}

impl Row<'_> {
    fn fill(&mut self, mut source: &str, key: Option<&str>) -> Result<String, String> {
        if key.is_none() && source.len() > RAW_TEXT_BYTES {
            return Err("A repeated text template exceeds 5,120 bytes before decoding HTML entities. Shorten it or use ordinary HTML. Nothing was imported.".into());
        }
        if key.is_some() && source.len() > LAYER_BYTES { return Err(SIZE.into()); }
        let mut out = String::new();
        let mut remaining = LAYER_BYTES;
        // Charge decoded UTF-8 bytes before escaping for Builder's Raw::Text pass.
        let mut append = |value: &str, from_entity: bool| -> Result<(), String> {
            remaining = remaining.checked_sub(value.len()).ok_or(SIZE)?;
            if key.is_some() || (!from_entity && !value.contains('&')) {
                out.push_str(value);
            } else {
                for c in value.chars() {
                    match c {
                        '&' => out.push_str("&amp;"),
                        '\r' if from_entity => out.push_str("&#13;"),
                        '\n' if from_entity => out.push_str("&#10;"),
                        _ => out.push(c),
                    }
                }
            }
            Ok(())
        };
        loop {
            // Decode each literal separately so a cell cannot complete an entity
            // started by the template. Attributes and cells are already decoded.
            let (literal, rest) = match source.split_once('{') {
                Some((prefix, rest)) => (prefix, Some(rest)),
                None => (source, None),
            };
            if key.is_none() && literal.contains('&') {
                // In <pre>, Builder normalizes raw line endings before decoding
                // references. Keep encoded newlines distinct from source newlines.
                for line in literal.split_inclusive(['\r', '\n']) {
                    let body = line.trim_end_matches(['\r', '\n']);
                    append(&decode(body), true)?;
                    append(&line[body.len()..], false)?;
                }
            } else {
                append(literal, false)?;
            }
            let Some(rest) = rest else { break };
            let (index, suffix) = rest.split_once('}').ok_or(FORMAT)?;
            let index = index.parse::<usize>().map_err(|_| FORMAT)?;
            let field = *self.fields.get(index).ok_or(FORMAT)?;
            append(field, false)?;
            if key == Some("style") && !field.parse::<f64>().is_ok_and(f64::is_finite) {
                return Err("Use numbers in style placeholders, with units in the template. Nothing was imported.".into());
            }
            self.used |= 1 << index;
            source = suffix;
        }
        Ok(out)
    }

    fn layer(&mut self, template: &Raw, budget: &mut ExpansionBudget, icons: Option<IconResolver>) -> Result<Raw, String> {
        let (tag, attrs, children) = match template {
            Raw::Text(t) => {
                budget.text_fragments = budget.text_fragments.checked_sub(1)
                    .ok_or("Too many text fragments in repeated rows. Split the markup into smaller sections. Nothing was imported.")?;
                return Ok(Raw::Text(self.fill(t, None)?));
            }
            Raw::El { tag, attrs, children } => (tag, attrs, children),
        };
        if tag.len() > 64 || tag.bytes().any(|c| c.is_ascii_uppercase()) { return Err(TEMPLATE.into()); }
        let mut fields = Vec::new();
        let mut bytes = 0;
        for (key, value) in attrs {
            if !(matches!(key.as_str(), "class" | "style" | "data-name" | "title" | "aria-label")
                || tag == "sheet-icon" && matches!(key.as_str(), "name" | "size" | "library" | "variant" | "stroke-width"))
                || fields.iter().any(|(k, _)| k == key)
            {
                return Err(TEMPLATE.into());
            }
            let value = self.fill(value, Some(key))?;
            bytes += key.len() + value.len();
            if bytes > LAYER_BYTES { return Err(SIZE.into()); }
            fields.push((key.clone(), value));
        }
        let mut contents = Vec::new();
        for child in children {
            contents.push(self.layer(child, budget, icons)?);
        }
        if tag == "sheet-icon" && let Some(resolve) = icons {
            expand_icon(&mut fields, &mut contents, resolve, &mut budget.elements)?;
            return Ok(Raw::El { tag: "svg".into(), attrs: fields, children: contents });
        }
        budget.elements = budget.elements.checked_sub(1)
            .ok_or("Too many repeated layers. Split the markup into smaller sections. Nothing was imported.")?;
        Ok(Raw::El { tag: tag.clone(), attrs: fields, children: contents })
    }
}
