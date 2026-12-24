//! The interface language. Catalogs live in `i18n/app/<locale>.json`, keyed by the English text;
//! the build script embeds them, and `tr!` fails the build when a string is not in `en.json`.
//!
//! Only what Sheet draws is translated. Names saved in a design, transaction labels, logs and
//! requests copied for agents stay in English.

use std::fmt::Display;
use std::sync::LazyLock;

use rune::labels::Label;
use rune_i18n::{I18n, Key};

mod generated {
    include!(concat!(env!("OUT_DIR"), "/i18n.rs"));
}

pub static I18N: I18n = I18n::new(&generated::CATALOG);
pub const KEYS: &[&str] = generated::KEYS;

/// `tr!("Close")` is the message as `&'static str`; `tr!("Close {{0}}", name)` fills its
/// placeholders, numbered in order, into a `String`.
macro_rules! tr {
    ($key:literal) => {{
        const KEY: rune_i18n::Key = rune_i18n::Key::named($crate::i18n::KEYS, $key);
        $crate::i18n::get(KEY)
    }};
    ($key:literal, $($arg:expr),+ $(,)?) => {{
        const KEY: rune_i18n::Key = rune_i18n::Key::named($crate::i18n::KEYS, $key);
        $crate::i18n::fill(KEY, &[$(&$arg),+])
    }};
}

macro_rules! notice {
    ($key:literal $(, $arg:expr)* $(,)?) => {{
        const KEY: rune_i18n::Key = rune_i18n::Key::named($crate::i18n::KEYS, $key);
        $crate::i18n::Message::Template(KEY, vec![$($arg.to_string()),*])
    }};
}

#[derive(Debug)]
pub enum Message {
    Plain(String),
    Template(Key, Vec<String>),
}

impl From<String> for Message {
    fn from(text: String) -> Self { Self::Plain(text) }
}

impl Message {
    pub fn english(&self) -> String {
        match self {
            Self::Plain(s) => s.clone(),
            Self::Template(key, args) => render(I18N.text_in(0, *key), args),
        }
    }

    pub fn shown(&self) -> String {
        match self {
            Self::Plain(s) => message(s),
            Self::Template(key, args) => render(get(*key), args),
        }
    }
}

fn render(template: &str, args: &[String]) -> String {
    let named: Vec<_> = SLOTS.into_iter().zip(args.iter().map(|arg| arg as &dyn Display)).collect();
    rune_i18n::render(template, &named)
}

/// A language Settings offers, by its catalog.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Language {
    #[default]
    English,
    Korean,
    Japanese,
    Chinese,
}

impl Language {
    pub const ALL: [Self; 4] = [Self::English, Self::Korean, Self::Japanese, Self::Chinese];

    /// The catalog's id and BCP 47 tag.
    pub fn id(self) -> &'static str {
        match self {
            Self::English => "en",
            Self::Korean => "ko",
            Self::Japanese => "ja",
            Self::Chinese => "zh-Hans",
        }
    }

    /// The language's name in itself, so it can be found from any other.
    pub fn name(self) -> &'static str {
        match self {
            Self::English => "English",
            Self::Korean => "한국어",
            Self::Japanese => "日本語",
            Self::Chinese => "简体中文",
        }
    }

    pub fn parse(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|l| l.id() == id)
    }

    /// Makes this the language of everything drawn from now on, Rune's own menus included.
    pub fn apply(self) {
        set(I18N.find_locale(self.id()).unwrap_or(0));
        #[cfg(not(test))]
        {
            rune::labels::set_locale(self.id());
            rune::labels::set_labels(name);
            rune::text::set_language(Some(self.id()));
        }
    }
}

/// Rune's words for text field menus, the menu bar and window buttons.
#[cfg_attr(test, allow(dead_code))]
fn name(label: Label<'_>) -> Option<String> {
    let name = match label {
        Label::About(app) => return Some(tr!("About {{0}}", app)),
        Label::Hide(app) => return Some(tr!("Hide {{0}}", app)),
        Label::Quit(app) => return Some(tr!("Quit {{0}}", app)),
        Label::Menu(menu) => return lookup(menu).map(str::to_owned),
        Label::Cut => tr!("Cut"),
        Label::Copy => tr!("Copy"),
        Label::Paste => tr!("Paste"),
        Label::SelectAll => tr!("Select All"),
        Label::Undo => tr!("Undo"),
        Label::Redo => tr!("Redo"),
        Label::LearnSpelling => tr!("Learn Spelling"),
        Label::NoGuesses => tr!("No Guesses Found"),
        Label::Spellcheck | Label::CheckSpellingWhileTyping => tr!("Check Spelling While Typing"),
        Label::SpellcheckLanguages => tr!("Languages"),
        Label::SpellingAndGrammar => tr!("Spelling and Grammar"),
        Label::Substitutions => tr!("Substitutions"),
        Label::SmartQuotes => tr!("Smart Quotes"),
        Label::SmartDashes => tr!("Smart Dashes"),
        Label::TextReplacement => tr!("Text Replacement"),
        Label::StartDictation => tr!("Start Dictation…"),
        Label::EmojiAndSymbols => tr!("Emoji & Symbols"),
        Label::Minimize => tr!("Minimize"),
        Label::Maximize => tr!("Maximize"),
        Label::Restore => tr!("Restore"),
        Label::Zoom => tr!("Zoom"),
        Label::Close => tr!("Close"),
        Label::BringAllToFront => tr!("Bring All to Front"),
        Label::Services => tr!("Services"),
        Label::HideOthers => tr!("Hide Others"),
        Label::ShowAll => tr!("Show All"),
        Label::OpenLink => tr!("Open Link"),
        Label::CopyLink => tr!("Copy Link"),
        _ => return None,
    };
    Some(name.to_owned())
}

#[cfg(not(test))]
fn set(locale: usize) {
    I18N.set_locale(locale);
}

#[cfg(not(test))]
pub fn current() -> usize {
    I18N.locale()
}

// Tests run side by side in one process, so each thread there has its own language.
#[cfg(test)]
thread_local!(static LOCALE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) });

#[cfg(test)]
fn set(locale: usize) {
    LOCALE.set(locale);
}

#[cfg(test)]
pub fn current() -> usize {
    LOCALE.get()
}

pub fn get(key: Key) -> &'static str {
    I18N.text_in(current(), key)
}

const SLOTS: [&str; 10] = ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9"];

pub fn fill(key: Key, args: &[&dyn Display]) -> String {
    let named: Vec<(&str, &dyn Display)> = SLOTS.into_iter().zip(args.iter().copied()).collect();
    rune_i18n::render(get(key), &named)
}

/// `s` in the current language when the catalog has it, for names kept in tables.
pub fn text(s: &'static str) -> &'static str {
    lookup(s).unwrap_or(s)
}

fn lookup(s: &str) -> Option<&'static str> {
    rune_i18n::find(KEYS, s).map(|_| get(Key::named(KEYS, s)))
}

/// Keys with placeholders and their fixed parts, those with the most fixed text first.
static TEMPLATES: LazyLock<Vec<(&'static str, Vec<&'static str>)>> = LazyLock::new(|| {
    let mut all: Vec<_> = KEYS.iter().filter(|k| k.contains("{{"))
        .map(|&k| (k, k.split("{{").enumerate().map(|(i, p)| if i == 0 { p } else { p.split_once("}}").map_or("", |(_, rest)| rest) }).collect::<Vec<_>>()))
        .filter(|(_, fixed)| fixed.iter().flat_map(|p| p.chars()).filter(|c| c.is_alphabetic()).count() > 5)
        .collect();
    all.sort_by_key(|(_, fixed)| std::cmp::Reverse(fixed.iter().map(|p| p.len()).sum::<usize>()));
    all
});

const NESTED: &[(&str, usize)] = &[
    ("Could not delete this design ({{0}}). Refresh your library and try again.", 0),
    ("Could not open this design ({{0}}). Your current tab is unchanged.", 0),
    ("Could not preview the code ({{0}}). The design is unchanged.", 0),
    ("Could not preview the image ({{0}}).", 0),
    ("Files not synced. {{0}}", 0),
    ("Project folders are not syncing ({{0}}). Reopen Sheet to try again.", 0),
    ("That design could not be opened ({{0}}). This one is unchanged.", 0),
    ("The export could not be made ({{0}}). The design is unchanged.", 0),
    ("The layer could not be exported: {{0}} The design is unchanged.", 0),
    ("The pasted {{0}} was not added: {{1}}", 1),
    ("The preview server is unavailable. {{0}}", 0),
    ("Your designs could not be listed: {{0}}. Nothing was changed. Reopen Sheet to try again.", 0),
    ("{{0}} See the import report in Export.", 0),
    ("{{0}} The text was kept as typed.", 0),
    ("{{0}} Use File → Review Component Links to connect libraries.", 0),
];

enum Match<'a> {
    No,
    Unclear,
    Args(Vec<&'a str>),
}

/// What the placeholders between `fixed` hold in `s`, if `s` was made from that template.
fn matched<'a>(s: &'a str, fixed: &[&str]) -> Match<'a> {
    let [first, middle @ .., last] = fixed else { return Match::No };
    let Some(inner) = s.strip_prefix(first).and_then(|s| s.strip_suffix(last)) else { return Match::No };
    let mut args = Vec::with_capacity(middle.len() + 1);
    let mut left = inner;
    for part in middle {
        let Some((arg, after)) = left.split_once(part) else { return Match::No };
        args.push(arg);
        left = after;
    }
    args.push(left);
    let mut left = inner;
    for (part, arg) in middle.iter().zip(&args[1..]).rev() {
        match left.rsplit_once(part) {
            Some((before, after)) if after == *arg => left = before,
            _ => return Match::Unclear,
        }
    }
    Match::Args(args)
}

/// A status or error message in the current language. Messages are kept in English, because the
/// tone of a notice is read from their wording and some come from other crates, and are
/// translated where they are drawn. One the catalog lacks is shown as it is, and so is one whose
/// names and paths can't be told from its wording.
pub fn message(s: &str) -> String {
    translate(s, 0)
}

fn translate(s: &str, depth: u8) -> String {
    if current() == 0 || depth >= 8 {
        return s.to_owned();
    }
    if let Some(found) = lookup(s) {
        return found.to_owned();
    }
    for (key, fixed) in TEMPLATES.iter() {
        let args = match matched(s, fixed) {
            Match::No => continue,
            Match::Unclear => break,
            Match::Args(args) => args,
        };
        let args: Vec<String> = args.into_iter().enumerate()
            .map(|(i, a)| if NESTED.contains(&(*key, i)) { translate(a, depth + 1) } else { a.to_owned() })
            .collect();
        return render(get(Key::named(KEYS, key)), &args);
    }
    s.to_owned()
}

#[cfg(test)]
mod tests;
