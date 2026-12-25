//! Where a parsed function, usage or parameter sits in its module.

use std::collections::BTreeMap;
use std::ops::Range;

use crate::Value;

pub(super) const MAX_SOURCE: usize = 1024 * 1024;

/// Half-open byte ranges in the unmodified UTF-8 module. Each attribute spans
/// its own name and value; `children` is absent only for a self-closing tag.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Usage {
    pub range: Range<usize>,
    pub effect_helper: Option<String>,
    pub attrs: BTreeMap<String, Range<usize>>,
    /// An attribute present in `attrs` but missing here is not a scalar literal.
    pub literals: BTreeMap<String, Value>,
    pub insert_at: usize,
    pub children: Option<Range<usize>>,
    pub style_insert: Option<usize>,
    pub style_values: BTreeMap<String, StyleValue>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StyleValue {
    pub range: Range<usize>,
    pub shorthand: bool,
}

impl Usage {
    pub fn open_tag(&self) -> Range<usize> {
        self.range.start..self.children.as_ref().map_or(self.range.end, |c| c.start)
    }
}

/// Byte ranges of the destructuring pattern and its inline type, including
/// their braces but not the separating colon.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Parameters {
    pub pattern: Range<usize>,
    pub annotation: Option<Range<usize>>,
}

pub enum VariantParameter {
    Empty(usize),
    New(Parameters),
    Extend(usize),
    Untyped,
}
