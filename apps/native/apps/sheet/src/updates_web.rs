//! A page is always the build the owner's desktop serves, so it has nothing to update.

use rune::Tx;

use crate::App;
use crate::update_toast::Phase;

/// Never made in a browser.
pub enum Updates {}

impl Updates {
    pub fn set_automatic(&mut self, _: bool) {
        match *self {}
    }

    pub fn set_focused(&mut self, _: bool) {
        match *self {}
    }

    pub fn check(&mut self) {
        match *self {}
    }

    pub fn accept(&mut self, _: &str) {
        match *self {}
    }

    pub fn staged(&self) -> bool {
        match *self {}
    }

    pub fn poll(&mut self, _: &mut Tx) {
        match *self {}
    }

    pub fn phase(&self) -> Option<Phase> {
        match *self {}
    }

    pub fn dismiss(&mut self) -> Option<Phase> {
        match *self {}
    }
}

impl App {
    pub fn restart_to_update(&mut self, _: &mut Tx) {}
}
