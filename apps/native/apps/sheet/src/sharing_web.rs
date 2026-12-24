//! Links are made on the owner's desktop. A page edits through one, so it has none to give out.

use rune::El;

use crate::editor::Editor;
use crate::theme::{Accent, Theme};

#[derive(Default)]
pub struct Sharing;

impl Sharing {
    pub fn live(&self) -> bool { false }

    pub fn dismiss(&mut self) -> bool { false }

    pub fn show(_: &Editor) {}

    pub fn poll(_: &mut Editor, _: &sheet_db::Db, _: &mut rune::Tx, _: Accent, _: bool) -> bool { false }
}

pub use crate::web::button;

pub fn panel(_: &Theme, _: &Editor, _: f32, _: f32, _: f32, _: f32) -> Option<El> {
    None
}
