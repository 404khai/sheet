//! Selectors: parsing, specificity and matching against the styled tree.
//!
//! Dynamic pseudo-classes match the state supplied by the caller. `:root`, `html` and `body` mean
//! the document scope, as the TS renderer rewrites them to `:scope`.

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Default)]
pub struct Specificity(pub u32, pub u32, pub u32);

#[derive(Clone, Debug, PartialEq)]
pub enum AttrOp {
    Exists,
    Equals(String),
    Includes(String),
    DashMatch(String),
    Prefix(String),
    Suffix(String),
    Substring(String),
}

impl AttrOp {
    fn matches(&self, v: &str, insensitive: bool) -> bool {
        let lowered;
        let v = if insensitive {
            lowered = v.to_ascii_lowercase();
            lowered.as_str()
        } else {
            v
        };
        match self {
            Self::Exists => true,
            Self::Equals(x) => v == x,
            Self::Includes(x) => v.split_ascii_whitespace().any(|w| w == x),
            Self::DashMatch(x) => v == x || v.starts_with(&format!("{x}-")),
            Self::Prefix(x) => !x.is_empty() && v.starts_with(x.as_str()),
            Self::Suffix(x) => !x.is_empty() && v.ends_with(x.as_str()),
            Self::Substring(x) => !x.is_empty() && v.contains(x.as_str()),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Pseudo {
    Scope,
    FirstChild,
    LastChild,
    OnlyChild,
    FirstOfType,
    LastOfType,
    OnlyOfType,
    NthOfType { a: i32, b: i32, from_end: bool },
    Empty,
    NthChild { a: i32, b: i32, from_end: bool, of: Option<Vec<Selector>> },
    Not(Vec<Selector>),
    Is(Vec<Selector>),
    Where(Vec<Selector>),
    /// `:hover`: the hovered element and its ancestors, when the cascade names one.
    Hover,
    Active,
    Focus,
    FocusVisible,
    FocusWithin,
    Checked,
    Never,
    /// `:has()`, which never matches here either.
    Has,
    /// `::before` and the like: a box the document has no node for, so it matches none.
    Element,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Compound {
    pub tag: Option<String>,
    pub id: Option<String>,
    pub classes: Vec<String>,
    /// `(name, op, case_insensitive)`: the `i` flag makes the value compare ASCII case-insensitively.
    pub attrs: Vec<(String, AttrOp, bool)>,
    pub pseudos: Vec<Pseudo>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Combinator {
    Descendant,
    Child,
    Adjacent,
    Sibling,
}

/// A complex selector, stored right to left: `parts[0]` is the subject.
#[derive(Clone, Debug, PartialEq)]
pub struct Selector {
    pub parts: Vec<(Compound, Option<Combinator>)>,
    pub specificity: Specificity,
}

impl Selector {
    fn draws_pseudo_element(&self) -> bool {
        self.parts[0].0.pseudos.contains(&Pseudo::Element)
    }

    /// Can pointer or keyboard input change the match? Structural pseudo
    /// classes (including :root) alone don't require testing Play states.
    pub fn uses_input(&self) -> bool {
        self.parts.iter().any(|(compound, _)| compound.pseudos.iter().any(|pseudo| match pseudo {
            Pseudo::Hover | Pseudo::Active | Pseudo::Focus | Pseudo::FocusVisible
            | Pseudo::FocusWithin | Pseudo::Checked => true,
            Pseudo::Not(list) | Pseudo::Is(list) | Pseudo::Where(list)
            | Pseudo::NthChild { of: Some(list), .. } => list.iter().any(Self::uses_input),
            _ => false,
        }))
    }

    /// Whether matching can change when a sibling outside the subtree is omitted.
    pub(crate) fn uses_siblings(&self) -> bool {
        self.parts.iter().any(|(compound, link)| {
            matches!(link, Some(Combinator::Adjacent | Combinator::Sibling)) || compound.uses_siblings()
        })
    }

    /// Whether a part of this selector that depends on siblings could match `e`.
    pub(crate) fn reads_siblings_of(&self, e: &sheet_model::ElementNode) -> bool {
        self.parts.iter().any(|(compound, link)| {
            (matches!(link, Some(Combinator::Adjacent | Combinator::Sibling)) || compound.uses_siblings())
                && compound.could_match(e)
                || compound.lists().any(|list| list.iter().any(|s| s.reads_siblings_of(e)))
        })
    }

    /// Whether input inside one frame can restyle others through what holds them all:
    /// `page`, or the document's scope. Only `:hover`, `:active` and `:focus-within`
    /// match the ancestors of what is pointed at or focused.
    pub(crate) fn input_reaches_page(&self, page: Option<&sheet_model::ElementNode>) -> bool {
        self.input_reaches(page, true)
    }

    /// `subject`: whether what surrounds this selector lets its subject be the page.
    /// `.button:is(:hover)` does not, while the ancestors in `.button:is(:hover p)` are free.
    fn input_reaches(&self, page: Option<&sheet_model::ElementNode>, subject: bool) -> bool {
        self.parts.iter().enumerate().any(|(i, (compound, _))| {
            let bare = compound.tag.as_deref().is_none_or(|tag| tag == "*")
                && compound.id.is_none() && compound.classes.is_empty() && compound.attrs.is_empty();
            let could = (i > 0 || subject) && (bare || page.is_some_and(|page| compound.could_match(page)));
            could && compound.takes_path_input()
                || compound.lists().any(|list| list.iter().any(|s| s.input_reaches(page, could)))
        })
    }
}

impl Selector {
    /// Whether `e` can decide how an element beside it matches. `input`: only through
    /// the pointer or the keyboard.
    pub(crate) fn reaches_siblings_of(&self, e: &sheet_model::ElementNode, input: bool) -> bool {
        let nested = |pseudo: &Pseudo| match pseudo {
            Pseudo::Not(list) | Pseudo::Is(list) | Pseudo::Where(list) => list.iter().any(|s| s.reaches_siblings_of(e, input)),
            Pseudo::NthChild { of: Some(list), .. } => !input || list.iter().any(Self::uses_input),
            _ => false,
        };
        let takes_input = |parts: &[(Compound, Option<Combinator>)]| {
            Selector { parts: parts.to_vec(), specificity: self.specificity }.uses_input()
        };
        self.parts.iter().any(|(compound, _)| compound.pseudos.iter().any(nested))
            || self.parts.windows(2).enumerate().any(|(i, pair)| {
                matches!(pair[0].1, Some(Combinator::Adjacent | Combinator::Sibling)) && pair[1].0.could_match(e)
                    && (!input || takes_input(&self.parts[i + 1..]))
            })
    }
}

impl Compound {
    /// The selector lists inside `:is()`, `:where()`, `:not()` and `:nth-child(… of …)`.
    fn lists(&self) -> impl Iterator<Item = &Vec<Selector>> {
        self.pseudos.iter().filter_map(|pseudo| match pseudo {
            Pseudo::Not(list) | Pseudo::Is(list) | Pseudo::Where(list)
            | Pseudo::NthChild { of: Some(list), .. } => Some(list),
            _ => None,
        })
    }

    fn takes_path_input(&self) -> bool {
        self.pseudos.iter().any(|p| matches!(p, Pseudo::Hover | Pseudo::Active | Pseudo::FocusWithin))
            || self.lists().flatten().flat_map(|s| &s.parts).any(|(compound, _)| compound.takes_path_input())
    }

    fn uses_siblings(&self) -> bool {
        self.pseudos.iter().any(|pseudo| match pseudo {
            Pseudo::FirstChild | Pseudo::LastChild | Pseudo::OnlyChild
            | Pseudo::FirstOfType | Pseudo::LastOfType | Pseudo::OnlyOfType | Pseudo::NthOfType { .. }
            | Pseudo::NthChild { .. } => true,
            Pseudo::Not(list) | Pseudo::Is(list) | Pseudo::Where(list) => list.iter().any(Selector::uses_siblings),
            _ => false,
        })
    }

    /// Whether the tag, id, classes and attribute names allow a match.
    fn could_match(&self, e: &sheet_model::ElementNode) -> bool {
        self.tag.as_deref().is_none_or(|tag| tag == "*" || tag.eq_ignore_ascii_case(&e.tag))
            && self.id.as_ref().is_none_or(|id| e.attributes.get("id") == Some(id))
            && self.classes.iter().all(|class| {
                e.attributes.get("class").is_some_and(|c| c.split_ascii_whitespace().any(|x| x == class))
            })
            && self.attrs.iter().all(|(name, ..)| e.attributes.contains_key(name.as_str()))
    }
}

/// What matching needs from the styled tree.
pub trait Element: Copy {
    fn tag(&self) -> &str;
    fn id(&self) -> Option<&str>;
    fn has_class(&self, class: &str) -> bool;
    fn attr(&self, name: &str) -> Option<&str>;
    fn parent(&self) -> Option<Self>;
    fn prev_sibling(&self) -> Option<Self>;
    fn next_sibling(&self) -> Option<Self>;
    /// 1-based position among element siblings from the start, if precomputed.
    fn sibling_index(&self) -> Option<i32> {
        None
    }
    /// 1-based position among element siblings from the end, if precomputed.
    fn sibling_index_from_end(&self) -> Option<i32> {
        None
    }
    /// Whether this element is the first sibling with its tag (ASCII case-insensitive), if precomputed.
    fn is_first_of_type(&self) -> Option<bool> {
        None
    }
    /// Whether this element is the last sibling with its tag (ASCII case-insensitive), if precomputed.
    fn is_last_of_type(&self) -> Option<bool> {
        None
    }
    fn is_scope(&self) -> bool;
    fn has_children(&self) -> bool;
    /// Called after the static part matches, before a false state can
    /// short-circuit the other input requirements in the same compound.
    fn observe_inputs(&self, _pseudos: &[Pseudo]) {}
    /// Whether the pointer is over this element (or a descendant). A still canvas has none.
    fn hovered(&self) -> bool { false }
    fn active(&self) -> bool { false }
    fn focused(&self) -> bool { false }
    fn focus_visible(&self) -> bool { false }
    fn focus_within(&self) -> bool { false }
    fn checked(&self) -> bool {
        match self.tag() {
            "input" => matches!(self.attr("type"), Some("checkbox" | "radio")) && self.attr("checked").is_some(),
            "option" => self.attr("selected").is_some(),
            _ => false,
        }
    }
}

/// Every selector in a list, or `None` when one is invalid or draws a pseudo-element.
pub fn parse_list(s: &str) -> Option<Vec<Selector>> {
    parse_arms(s).filter(|list| !list.iter().any(Selector::draws_pseudo_element))
}

/// The selectors in a list that can match a layer. `*, ::before` keeps `*`, as browsers do; an
/// invalid selector still drops the whole list. `None` when nothing is left.
pub fn parse_element_list(s: &str) -> Option<Vec<Selector>> {
    let mut list = parse_arms(s)?;
    list.retain(|selector| !selector.draws_pseudo_element());
    if list.is_empty() { None } else { Some(list) }
}

/// Each level of `:not(:is(…))` parses inside the one before, so deeper input could run out of stack.
const MAX_NESTING: usize = 64;

fn nesting(s: &str) -> usize {
    let (mut depth, mut deepest) = (0usize, 0);
    for b in s.bytes() {
        match b {
            b'(' => depth += 1,
            b')' => depth = depth.saturating_sub(1),
            _ => {}
        }
        deepest = deepest.max(depth);
    }
    deepest
}

fn parse_arms(s: &str) -> Option<Vec<Selector>> {
    if nesting(s) > MAX_NESTING { return None; }
    let mut out = Vec::new();
    for part in crate::tokens::split_top(s, ',') {
        out.push(parse_complex(part)?);
    }
    if out.is_empty() { None } else { Some(out) }
}

struct Cursor<'a> {
    s: &'a [u8],
    src: &'a str,
    i: usize,
}

impl<'a> Cursor<'a> {
    fn peek(&self) -> Option<u8> {
        self.s.get(self.i).copied()
    }
    fn ident(&mut self) -> Option<String> {
        let start = self.i;
        let mut name = String::new();
        while let Some(c) = self.src.get(self.i..)?.chars().next() {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' || !c.is_ascii() {
                self.i += c.len_utf8();
                name.push(c);
            } else if c == '\\' {
                let Some(c) = self.escape() else {
                    self.i = start;
                    return None;
                };
                name.push(c);
            } else {
                break;
            }
        }
        if name.is_empty() { None } else { Some(name) }
    }
    /// The character an escape stands for: `\:` is `:`, and `\32 ` is `2`.
    fn escape(&mut self) -> Option<char> {
        self.i += 1;
        let rest = self.src.get(self.i..)?;
        let digits = rest.bytes().take(6).take_while(u8::is_ascii_hexdigit).count();
        if digits == 0 {
            let c = rest.chars().next().filter(|c| *c != '\n')?;
            self.i += c.len_utf8();
            return Some(c);
        }
        self.i += digits;
        // One space after the digits only ends the escape.
        if self.src.get(self.i..).is_some_and(|rest| rest.starts_with("\r\n")) { self.i += 1; }
        if self.peek().is_some_and(|c| c.is_ascii_whitespace()) { self.i += 1; }
        let code = u32::from_str_radix(&rest[..digits], 16).ok()?;
        Some(char::from_u32(code).filter(|c| *c != '\0').unwrap_or(char::REPLACEMENT_CHARACTER))
    }
    fn skip_ws(&mut self) -> bool {
        let start = self.i;
        while self.peek().is_some_and(|c| c.is_ascii_whitespace()) {
            self.i += 1;
        }
        self.i > start
    }
    /// Text up to the matching `)`, consuming it.
    fn parens(&mut self) -> Option<&'a str> {
        let start = self.i;
        let mut depth = 1;
        while let Some(c) = self.peek() {
            self.i += 1;
            match c {
                b'\\' => self.i += 1,
                b'(' => depth += 1,
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(&self.src[start..self.i - 1]);
                    }
                }
                _ => {}
            }
        }
        None
    }
}

fn parse_complex(s: &str) -> Option<Selector> {
    let mut c = Cursor { s: s.as_bytes(), src: s, i: 0 };
    let mut parts: Vec<(Compound, Option<Combinator>)> = Vec::new();
    let mut pending: Option<Combinator> = None;
    c.skip_ws();
    loop {
        let compound = parse_compound(&mut c)?;
        parts.push((compound, pending.take()));
        let ws = c.skip_ws();
        match c.peek() {
            None => break,
            Some(b'>') => {
                c.i += 1;
                pending = Some(Combinator::Child);
            }
            Some(b'+') => {
                c.i += 1;
                pending = Some(Combinator::Adjacent);
            }
            Some(b'~') => {
                c.i += 1;
                pending = Some(Combinator::Sibling);
            }
            Some(_) if ws => pending = Some(Combinator::Descendant),
            Some(_) => return None,
        }
        c.skip_ws();
    }
    // Only the subject can be a pseudo-element.
    if parts.iter().rev().skip(1).any(|(compound, _)| compound.pseudos.contains(&Pseudo::Element)) {
        return None;
    }
    // Store right to left: each compound carries the combinator linking it to the one on its left.
    let mut rtl = Vec::with_capacity(parts.len());
    let n = parts.len();
    for i in (0..n).rev() {
        let comb = if i > 0 { parts[i].1 } else { None };
        rtl.push((parts[i].0.clone(), comb));
    }
    let specificity = rtl.iter().fold(Specificity::default(), |acc, (comp, _)| add(acc, compound_specificity(comp)));
    Some(Selector { parts: rtl, specificity })
}

fn add(a: Specificity, b: Specificity) -> Specificity {
    Specificity(a.0 + b.0, a.1 + b.1, a.2 + b.2)
}

fn compound_specificity(c: &Compound) -> Specificity {
    let mut s = Specificity(
        u32::from(c.id.is_some()),
        (c.classes.len() + c.attrs.len()) as u32,
        u32::from(c.tag.as_deref().is_some_and(|t| t != "*")),
    );
    for p in &c.pseudos {
        s = add(s, match p {
            Pseudo::Where(_) => Specificity::default(),
            Pseudo::Not(list) | Pseudo::Is(list) => list.iter().map(|x| x.specificity).max().unwrap_or_default(),
            Pseudo::NthChild { of: Some(list), .. } => add(Specificity(0, 1, 0), list.iter().map(|x| x.specificity).max().unwrap_or_default()),
            _ => Specificity(0, 1, 0),
        });
    }
    s
}

fn parse_compound(c: &mut Cursor<'_>) -> Option<Compound> {
    let mut out = Compound::default();
    let mut element: Option<String> = None;
    let start = c.i;
    if c.peek() == Some(b'*') {
        c.i += 1;
        out.tag = Some("*".into());
    } else if let Some(tag) = c.ident() {
        let tag = tag.to_ascii_lowercase();
        if tag == "html" || tag == "body" {
            out.pseudos.push(Pseudo::Scope);
        } else {
            out.tag = Some(tag);
        }
    }
    loop {
        match c.peek() {
            Some(b'#' | b'.' | b'[') if element.is_some() => return None,
            Some(b'#') => {
                c.i += 1;
                out.id = Some(c.ident()?);
            }
            Some(b'.') => {
                c.i += 1;
                out.classes.push(c.ident()?);
            }
            Some(b'[') => {
                c.i += 1;
                out.attrs.push(parse_attr(c)?);
            }
            Some(b':') => {
                c.i += 1;
                let double = c.peek() == Some(b':');
                if double {
                    c.i += 1;
                }
                let name = c.ident()?.to_ascii_lowercase();
                let arg = if c.peek() == Some(b'(') {
                    c.i += 1;
                    Some(c.parens()?)
                } else {
                    None
                };
                out.pseudos.push(if double || LEGACY_PSEUDO_ELEMENTS.contains(&name.as_str()) {
                    if !is_pseudo_element(&name, arg) || element.is_some_and(|last| !element_may_follow(&last, &name)) { return None; }
                    element = Some(name);
                    Pseudo::Element
                } else {
                    let pseudo = parse_pseudo(&name, arg)?;
                    if element.as_deref().is_some_and(|last| !state_may_follow(last, &pseudo)) { return None; }
                    pseudo
                });
            }
            _ => break,
        }
    }
    if c.i == start { None } else { Some(out) }
}

/// Pseudo-elements that may be written with one colon.
const LEGACY_PSEUDO_ELEMENTS: [&str; 4] = ["before", "after", "first-line", "first-letter"];

/// Whether browsers accept `::name` or `::name(arg)`. One they don't makes the whole list invalid,
/// except that any `-webkit-` name is accepted.
fn is_pseudo_element(name: &str, arg: Option<&str>) -> bool {
    let is_ident_start = |c: char| c.is_ascii_alphabetic() || c == '_' || !c.is_ascii();
    let ident = |s: &str| {
        let mut chars = s.chars();
        let starts = match chars.next() {
            Some('-') => chars.next().is_some_and(|c| c == '-' || is_ident_start(c)),
            Some(c) => is_ident_start(c),
            None => false,
        };
        starts && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_') || !c.is_ascii())
    };
    match (name, arg) {
        ("part", Some(names)) => !names.trim().is_empty() && mask_escapes(names).is_some_and(|names| names.split_whitespace().all(ident)),
        ("highlight", Some(name)) => mask_escapes(name).is_some_and(|name| ident(name.trim())),
        ("slotted", Some(inner)) => parse_list(inner).is_some_and(|list| list.len() == 1 && list[0].parts.len() == 1),
        ("cue", Some(inner)) => parse_list(inner).is_some(),
        (_, Some(_)) => false,
        (name, None) => LEGACY_PSEUDO_ELEMENTS.contains(&name) || name.starts_with("-webkit-") || matches!(
            name,
            "backdrop" | "cue" | "details-content" | "file-selector-button" | "grammar-error" | "marker"
                | "placeholder" | "selection" | "spelling-error" | "target-text"
        ),
    }
}

/// `s` with `_` in place of each CSS escape, such as `\31 `, since an escape can stand anywhere in a name.
fn mask_escapes(s: &str) -> Option<String> {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        let first = chars.next().filter(|c| !matches!(c, '\n' | '\r' | '\x0c'))?;
        if first.is_ascii_hexdigit() {
            // Up to six digits, then one space that ends the escape.
            for _ in 0..5 {
                if chars.next_if(char::is_ascii_hexdigit).is_none() { break; }
            }
            chars.next_if(char::is_ascii_whitespace);
        }
        out.push('_');
    }
    Some(out)
}

/// Whether `::last::next` is valid, as Chrome reads it.
fn element_may_follow(last: &str, next: &str) -> bool {
    match last {
        "before" | "after" => next == "marker",
        "part" | "details-content" => !matches!(next, "part" | "slotted"),
        "slotted" => matches!(next, "before" | "after" | "marker" | "backdrop" | "placeholder" | "file-selector-button" | "details-content"),
        _ => false,
    }
}

/// Whether a state such as `:hover` may follow `::last`, as Chrome reads it.
fn state_may_follow(last: &str, state: &Pseudo) -> bool {
    let whole_element = matches!(last, "part" | "details-content");
    (whole_element || matches!(last, "cue" | "file-selector-button") || last.starts_with("-webkit-")) && is_state(state, whole_element)
}

fn is_state(pseudo: &Pseudo, form_states: bool) -> bool {
    match pseudo {
        Pseudo::Hover | Pseudo::Active | Pseudo::Focus | Pseudo::FocusVisible | Pseudo::FocusWithin => true,
        Pseudo::Checked | Pseudo::Never => form_states,
        Pseudo::Not(list) | Pseudo::Is(list) | Pseudo::Where(list) => list.iter().all(|selector| {
            let c = &selector.parts[0].0;
            selector.parts.len() == 1 && c.tag.is_none() && c.id.is_none() && c.classes.is_empty() && c.attrs.is_empty()
                && c.pseudos.iter().all(|p| is_state(p, form_states))
        }),
        _ => false,
    }
}

fn parse_attr(c: &mut Cursor<'_>) -> Option<(String, AttrOp, bool)> {
    c.skip_ws();
    let name = c.ident()?.to_ascii_lowercase();
    c.skip_ws();
    let op = match c.peek()? {
        b']' => {
            c.i += 1;
            return Some((name, AttrOp::Exists, false));
        }
        b'=' => {
            c.i += 1;
            '='
        }
        x @ (b'~' | b'|' | b'^' | b'$' | b'*') => {
            c.i += 2;
            x as char
        }
        _ => return None,
    };
    c.skip_ws();
    let value = match c.peek()? {
        q @ (b'"' | b'\'') => {
            c.i += 1;
            let start = c.i;
            while let Some(x) = c.peek().filter(|x| *x != q) {
                if matches!(x, b'\n' | b'\r' | b'\x0c') && c.s[c.i - 1] != b'\\' { return None; }
                c.i += 1;
            }
            let v = c.src.get(start..c.i)?.to_owned();
            c.i += 1;
            v
        }
        _ => c.ident()?,
    };
    c.skip_ws();
    let insensitive = match c.peek()? {
        x if x.eq_ignore_ascii_case(&b'i') => {
            c.i += 1;
            true
        }
        x if x.eq_ignore_ascii_case(&b's') => {
            c.i += 1;
            false
        }
        _ => false,
    };
    c.skip_ws();
    if c.peek()? != b']' {
        return None;
    }
    c.i += 1;
    let value = if insensitive { value.to_ascii_lowercase() } else { value };
    Some((name, match op {
        '=' => AttrOp::Equals(value),
        '~' => AttrOp::Includes(value),
        '|' => AttrOp::DashMatch(value),
        '^' => AttrOp::Prefix(value),
        '$' => AttrOp::Suffix(value),
        _ => AttrOp::Substring(value),
    }, insensitive))
}

fn parse_anb(anb: &str) -> Option<(i32, i32)> {
    let t = anb.trim();
    match t {
        "odd" => return Some((2, 1)),
        "even" => return Some((2, 0)),
        _ => {}
    }
    let unsigned_int = |s: &str| -> Option<i32> {
        (!s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())).then(|| s.parse().ok())?
    };
    let signed_int = |s: &str| -> Option<i32> {
        let (neg, digits) = if let Some(rest) = s.strip_prefix('+') {
            (false, rest)
        } else if let Some(rest) = s.strip_prefix('-') {
            (true, rest)
        } else {
            (false, s)
        };
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        if neg { format!("-{digits}").parse().ok() } else { digits.parse().ok() }
    };
    if let Some(n) = t.find('n') {
        let a = match &t[..n] {
            "" | "+" => 1,
            "-" => -1,
            x => signed_int(x)?,
        };
        let tail = t[n + 1..].trim_start();
        let b = if tail.is_empty() {
            0
        } else if let Some(rest) = tail.strip_prefix('+') {
            unsigned_int(rest.trim_start())?
        } else if let Some(rest) = tail.strip_prefix('-') {
            let digits = rest.trim_start();
            if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            format!("-{digits}").parse().ok()?
        } else {
            return None;
        };
        Some((a, b))
    } else {
        Some((0, signed_int(t)?))
    }
}

fn parse_nth(arg: &str) -> Option<(i32, i32, Option<Vec<Selector>>)> {
    let lower = arg.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let split = (1..lower.len().saturating_sub(2)).find(|&i| {
        bytes[i..].starts_with(b"of") && bytes[i - 1].is_ascii_whitespace() && bytes[i + 2].is_ascii_whitespace()
    });
    let (anb, of) = match split {
        Some(i) => (&lower[..i], Some(parse_list(&arg[i + 2..])?)),
        None => (lower.as_str(), None),
    };
    let (a, b) = parse_anb(anb)?;
    Some((a, b, of))
}

fn parse_pseudo(name: &str, arg: Option<&str>) -> Option<Pseudo> {
    Some(match (name, arg) {
        ("root" | "scope", None) => Pseudo::Scope,
        ("first-child", None) => Pseudo::FirstChild,
        ("last-child", None) => Pseudo::LastChild,
        ("only-child", None) => Pseudo::OnlyChild,
        ("first-of-type", None) => Pseudo::FirstOfType,
        ("last-of-type", None) => Pseudo::LastOfType,
        ("only-of-type", None) => Pseudo::OnlyOfType,
        ("nth-of-type", Some(a)) => {
            let (a, b, of) = parse_nth(a)?;
            if of.is_some() { return None; }
            Pseudo::NthOfType { a, b, from_end: false }
        }
        ("nth-last-of-type", Some(a)) => {
            let (a, b, of) = parse_nth(a)?;
            if of.is_some() { return None; }
            Pseudo::NthOfType { a, b, from_end: true }
        }
        ("empty", None) => Pseudo::Empty,
        ("nth-child", Some(a)) => {
            let (a, b, of) = parse_nth(a)?;
            Pseudo::NthChild { a, b, from_end: false, of }
        }
        ("nth-last-child", Some(a)) => {
            let (a, b, of) = parse_nth(a)?;
            Pseudo::NthChild { a, b, from_end: true, of }
        }
        ("not", Some(a)) => Pseudo::Not(parse_list(a)?),
        ("is" | "matches", Some(a)) => Pseudo::Is(parse_list(a)?),
        ("where", Some(a)) => Pseudo::Where(parse_list(a)?),
        // Dynamic and form states: false in a still document.
        ("visited" | "target" | "disabled" | "invalid" | "placeholder-shown", None) => Pseudo::Never,
        ("has", Some(_)) => Pseudo::Has,
        ("hover", None) => Pseudo::Hover,
        ("active", None) => Pseudo::Active,
        ("focus", None) => Pseudo::Focus,
        ("focus-visible", None) => Pseudo::FocusVisible,
        ("focus-within", None) => Pseudo::FocusWithin,
        ("checked", None) => Pseudo::Checked,
        ("link" | "any-link", None) => Pseudo::Is(parse_list("a[href]")?),
        // An empty list matches everything (see `pseudo_matches`).
        ("enabled" | "valid", None) => Pseudo::Where(Vec::new()),
        _ => return None,
    })
}

fn nth_matches(a: i32, b: i32, pos: i32) -> bool {
    let (a, b, pos) = (i64::from(a), i64::from(b), i64::from(pos));
    if a == 0 {
        return pos == b;
    }
    let n = pos - b;
    n % a == 0 && n / a >= 0
}

fn compound_matches<E: Element>(c: &Compound, e: E, budget: &mut usize) -> bool {
    if e.is_scope() {
        // Only `:root`-style compounds (and `*`) reach the scope.
        let scope_ok = c.pseudos.iter().any(|p| matches!(p, Pseudo::Scope)) || c.tag.as_deref() == Some("*");
        if !scope_ok || c.id.is_some() || !c.classes.is_empty() || !c.attrs.is_empty() {
            return false;
        }
        e.observe_inputs(&c.pseudos);
        return c.pseudos.iter().all(|p| pseudo_matches(p, e, budget));
    }
    if let Some(tag) = &c.tag
        && tag != "*"
        && !tag.eq_ignore_ascii_case(e.tag())
    {
        return false;
    }
    if let Some(id) = &c.id
        && e.id() != Some(id.as_str())
    {
        return false;
    }
    if !c.classes.iter().all(|cl| e.has_class(cl)) {
        return false;
    }
    for (name, op, insensitive) in &c.attrs {
        let Some(v) = e.attr(name) else { return false };
        if !op.matches(v, *insensitive) {
            return false;
        }
    }
    e.observe_inputs(&c.pseudos);
    c.pseudos.iter().all(|p| pseudo_matches(p, e, budget))
}

pub(crate) const MAX_MATCH_STEPS: usize = 16_384;

fn position<E: Element>(e: E, from_end: bool, same_type: bool) -> i32 {
    let mut n = 1;
    let mut cur = if from_end { e.next_sibling() } else { e.prev_sibling() };
    while let Some(s) = cur {
        if !same_type || s.tag().eq_ignore_ascii_case(e.tag()) {
            n += 1;
        }
        cur = if from_end { s.next_sibling() } else { s.prev_sibling() };
    }
    n
}

fn pseudo_matches<E: Element>(p: &Pseudo, e: E, budget: &mut usize) -> bool {
    if *budget == 0 {
        return false;
    }
    match p {
        Pseudo::Scope => e.is_scope(),
        Pseudo::FirstChild => e.prev_sibling().is_none(),
        Pseudo::LastChild => e.next_sibling().is_none(),
        Pseudo::OnlyChild => e.prev_sibling().is_none() && e.next_sibling().is_none(),
        Pseudo::FirstOfType => e.is_first_of_type().unwrap_or_else(|| position(e, false, true) == 1),
        Pseudo::LastOfType => e.is_last_of_type().unwrap_or_else(|| position(e, true, true) == 1),
        Pseudo::OnlyOfType => position(e, false, true) == 1 && position(e, true, true) == 1,
        Pseudo::NthOfType { a, b, from_end } => nth_matches(*a, *b, position(e, *from_end, true)),
        Pseudo::Empty => !e.has_children(),
        Pseudo::NthChild { a, b, from_end, of: None } => {
            let pos = if *from_end {
                e.sibling_index_from_end()
            } else {
                e.sibling_index()
            }
            .unwrap_or_else(|| position(e, *from_end, false));
            nth_matches(*a, *b, pos)
        }
        Pseudo::NthChild { a, b, from_end, of: Some(list) } => {
            if !list.iter().any(|sel| match_from(&sel.parts, 0, e, budget)) {
                return false;
            }
            let mut n = 1;
            let mut cur = if *from_end { e.next_sibling() } else { e.prev_sibling() };
            while let Some(s) = cur {
                if *budget == 0 {
                    return false;
                }
                *budget -= 1;
                if list.iter().any(|sel| match_from(&sel.parts, 0, s, budget)) {
                    n += 1;
                }
                cur = if *from_end { s.next_sibling() } else { s.prev_sibling() };
            }
            nth_matches(*a, *b, n)
        }
        Pseudo::Not(list) => !list.iter().any(|s| match_from(&s.parts, 0, e, budget)),
        Pseudo::Is(list) | Pseudo::Where(list) => list.is_empty() || list.iter().any(|s| match_from(&s.parts, 0, e, budget)),
        Pseudo::Hover => e.hovered(),
        Pseudo::Active => e.active(),
        Pseudo::Focus => e.focused(),
        Pseudo::FocusVisible => e.focus_visible(),
        Pseudo::FocusWithin => e.focus_within(),
        Pseudo::Checked => e.checked(),
        Pseudo::Never | Pseudo::Has | Pseudo::Element => false,
    }
}

pub fn matches<E: Element>(sel: &Selector, e: E) -> bool {
    let mut budget = MAX_MATCH_STEPS;
    matches_with_budget(sel, e, &mut budget)
}

pub(crate) fn matches_with_budget<E: Element>(sel: &Selector, e: E, budget: &mut usize) -> bool {
    match_from(&sel.parts, 0, e, budget)
}

fn match_from<E: Element>(parts: &[(Compound, Option<Combinator>)], i: usize, e: E, budget: &mut usize) -> bool {
    if *budget == 0 {
        return false;
    }
    *budget -= 1;
    let (compound, comb) = &parts[i];
    if !compound_matches(compound, e, budget) {
        return false;
    }
    let Some(comb) = comb else { return i + 1 == parts.len() };
    let next = i + 1;
    match comb {
        Combinator::Child => e.parent().is_some_and(|p| match_from(parts, next, p, budget)),
        Combinator::Descendant => {
            let mut cur = e.parent();
            while let Some(p) = cur {
                if *budget == 0 { return false; }
                if match_from(parts, next, p, budget) {
                    return true;
                }
                cur = p.parent();
            }
            false
        }
        Combinator::Adjacent => e.prev_sibling().is_some_and(|s| match_from(parts, next, s, budget)),
        Combinator::Sibling => {
            let mut cur = e.prev_sibling();
            while let Some(s) = cur {
                if *budget == 0 { return false; }
                if match_from(parts, next, s, budget) {
                    return true;
                }
                cur = s.prev_sibling();
            }
            false
        }
    }
}
