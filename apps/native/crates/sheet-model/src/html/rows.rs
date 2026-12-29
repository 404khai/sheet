//! Expand a repeated HTML row before the importer assigns IDs and sibling order.
//! Cells fill existing text and attribute values. They never become markup.

use super::{ExpansionBudget, IconResolver, Raw, decode, expand_icon};

const MAX_ROWS: usize = 128;
const COLUMNS: usize = 16;
const LAYER_BYTES: usize = 1024;
// In the parser's raw text, a literal '&' occupies five bytes until Builder decodes it.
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
        let buffer_limit = if key.is_none() { RAW_TEXT_BYTES } else { LAYER_BYTES };
        if source.len() > buffer_limit { return Err(SIZE.into()); }
        // Literal text in the template still contains HTML entities. Attribute
        // values, including the row cells, have already been decoded.
        let literal_len = |s: &str| if key.is_none() && s.contains('&') { decode(s).len() } else { s.len() };
        let mut bytes = 0;
        let mut out = String::new();
        while let Some((prefix, rest)) = source.split_once('{') {
            let (index, suffix) = rest.split_once('}').ok_or(FORMAT)?;
            let index = index.parse::<usize>().map_err(|_| FORMAT)?;
            let field = *self.fields.get(index).ok_or(FORMAT)?;
            bytes += literal_len(prefix) + field.len();
            if bytes > LAYER_BYTES { return Err(SIZE.into()); }
            self.used |= 1 << index;
            out.push_str(prefix);
            match key {
                None if field.contains('&') => out.push_str(&field.replace('&', "&amp;")),
                Some("style") if !field.parse::<f64>().is_ok_and(f64::is_finite) =>
                    return Err("Use numbers in style placeholders, with units in the template. Nothing was imported.".into()),
                _ => out.push_str(field),
            }
            if out.len() > buffer_limit { return Err(SIZE.into()); }
            source = suffix;
        }
        if bytes + literal_len(source) > LAYER_BYTES || out.len() + source.len() > buffer_limit { return Err(SIZE.into()); }
        out.push_str(source);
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
