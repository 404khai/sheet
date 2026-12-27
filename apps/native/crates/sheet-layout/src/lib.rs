//! CSS layout for Sheet documents, on Taffy: block, flex, grid, absolute positioning,
//! `calc()`, and an inline formatting context that turns runs of text and inline elements
//! into styled paragraphs.

#![forbid(unsafe_code)]

mod build;
mod style_map;
pub mod text;
mod tree;

pub use build::{Content, Host, LaidBox, Layout, layout};
pub use text::{TextBase, TextRun, TextSpan};

#[cfg(test)]
mod tests;
