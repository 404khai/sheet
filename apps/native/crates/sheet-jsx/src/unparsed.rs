//! The browser build has no TSX parser, so every read of a module is refused.

use std::collections::BTreeMap;
use std::ops::Range;

use crate::{Definition, Parameters, Usage, VariantParameter};

fn refused<T>() -> Result<T, String> {
    Err("Open this design in the Sheet app to read its TSX".into())
}

pub fn parse(_: &str, _: &str) -> Result<Definition, String> {
    refused()
}

pub fn locals(_: &str, _: &str) -> Result<BTreeMap<String, String>, String> {
    refused()
}

pub fn parameters(_: &str, _: &str) -> Result<Parameters, String> {
    refused()
}

pub fn variant_parameter(_: &str, _: &str, _: &str, _: bool) -> Result<VariantParameter, String> {
    refused()
}

pub fn function_range(_: &str, _: &str) -> Result<Range<usize>, String> {
    refused()
}

pub fn single_component_name(_: &str) -> Result<String, String> {
    refused()
}

pub fn usage(_: &str, _: &str, _: &str, _: Option<&str>) -> Result<Usage, String> {
    refused()
}
