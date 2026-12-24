//! Variable modes in the editor: the Variables panel shows and edits one mode at a time
//! (`dark` overrides some default values in a `[data-theme="dark"]` rule), and a frame shows
//! a mode when its `data-theme` attribute names it.

use std::collections::BTreeMap;

use sheet_db::Db;
use sheet_model::ops::NodePatch;
use sheet_model::variables::{MODE_ATTRIBUTE, VariableError, valid_name};
use sheet_model::{Document, Operation, Transaction};

use crate::editor::Editor;

impl Editor {
    /// The operations that set (`Some`) or remove (`None`) `name` in the panel's mode, planned
    /// against `doc`: the default value when no mode is picked, else that mode's override.
    pub fn plan_variable(&self, doc: &Document, name: &str, value: Option<String>) -> Result<Vec<Operation>, VariableError> {
        let changes = BTreeMap::from([(name.to_owned(), value)]);
        match &self.var_mode {
            Some(mode) => doc.mode_variable_ops(mode, &changes),
            None => doc.variable_ops(&changes),
        }
    }

    /// `name`'s value in the panel's mode: the mode's override, else the default.
    pub fn variable_value(&self, name: &str) -> Option<String> {
        self.var_mode.as_deref().and_then(|m| self.doc.mode_variables(m).remove(name)).or_else(|| self.doc.variables().remove(name))
    }

    /// Removes the panel mode's override of `name`, so the default shows through again.
    pub fn reset_variable(&mut self, db: &Db, name: &str) {
        let Some(mode) = self.var_mode.clone() else { return };
        let planned = self.doc.mode_variable_ops(&mode, &BTreeMap::from([(name.to_owned(), None)]));
        match planned {
            Ok(ops) if !ops.is_empty() => self.transact(db, Transaction::new(format!("Reset --{name} in {mode}"), ops)),
            Ok(_) => {}
            Err(e) => self.status = Some(e.to_string()),
        }
    }

    /// Opens a mode from the new-mode field. It exists once its first value is set.
    pub fn commit_mode(&mut self) {
        let Some(field) = self.mode_edit.take() else { return };
        let name = field.text.trim().to_ascii_lowercase().replace(' ', "-");
        if name.is_empty() {
            return;
        }
        if !valid_name(&name) {
            self.status = Some(format!("\"{name}\" is not a mode name: use letters, digits, - or _, starting with a letter."));
            return;
        }
        self.var_mode = Some(name);
    }

    /// Removes the panel's mode and every value it overrides, as one undo step.
    pub fn delete_mode(&mut self, db: &Db) {
        let Some(mode) = self.var_mode.take() else { return };
        match self.doc.delete_mode_ops(&mode) {
            Ok(ops) => self.transact(db, Transaction::new(format!("Delete mode {mode}"), ops)),
            // A mode with no values yet only lived in the panel.
            Err(VariableError::MissingMode { .. }) => {}
            Err(e) => self.status = Some(e.to_string()),
        }
    }

    /// The mode the selected element shows its contents in, if it names one.
    pub fn selection_mode(&self) -> Option<String> {
        let id = self.selected.as_deref()?;
        self.doc.element(id)?.attributes.get(MODE_ATTRIBUTE).cloned()
    }

    /// Shows the selected element (and everything in it) in the panel's mode; the default mode
    /// clears the attribute.
    pub fn apply_mode_to_selection(&mut self, db: &Db) {
        let Some(id) = self.selected.clone() else { return };
        if self.doc.element(&id).is_none() || self.selection_mode() == self.var_mode {
            return;
        }
        let attributes = BTreeMap::from([(MODE_ATTRIBUTE.to_owned(), self.var_mode.clone())]);
        let label = match &self.var_mode {
            Some(m) => tr!("Show in {{0}}", m),
            None => tr!("Show in default mode").to_owned(),
        };
        self.transact(db, Transaction::new(label, vec![Operation::NodePatch { id, patch: NodePatch::Element { tag: None, attributes, styles: BTreeMap::new() } }]));
    }
}
