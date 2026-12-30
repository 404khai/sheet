//! CSS for Sheet documents: values, selectors, the cascade and computed styles.
//!
//! The canvas draws what a browser would draw for the same HTML and CSS. This crate answers
//! the first half of that, which style each box ends up with; `sheet-layout` answers where
//! the boxes go.

#![forbid(unsafe_code)]

pub mod cascade;
pub mod color;
pub mod container;
pub mod effects;
pub mod length;
pub mod paint;
pub mod rules;
pub mod selector;
pub mod shorthand;
pub mod style;
pub mod tokens;

pub use cascade::{Env, Source, Styled, StyledTree};
pub use color::Rgba;
pub use container::{Container, ContainerSizes};
pub use length::Length;
pub use style::ComputedStyle;

#[cfg(test)]
mod tests;
