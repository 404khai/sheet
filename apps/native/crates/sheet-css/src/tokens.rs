//! Splitting CSS values: top-level commas and whitespace, with parentheses and quotes respected.

fn top_level(s: &str) -> impl Iterator<Item = (usize, char)> + '_ {
    let mut depth = 0usize;
    let mut quote = None;
    let mut escaped = false;
    s.char_indices().filter(move |&(_, c)| {
        if std::mem::take(&mut escaped) {
            return false;
        }
        if c == '\\' {
            escaped = true;
            return false;
        }
        if let Some(q) = quote {
            if c == q {
                quote = None;
            }
            return false;
        }
        match c {
            '"' | '\'' => quote = Some(c),
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            _ => return depth == 0,
        }
        false
    })
}

/// Splits at the first unescaped separator outside parentheses and quotes.
pub fn split_once_top(s: &str, sep: char) -> Option<(&str, &str)> {
    let (i, _) = top_level(s).find(|&(_, c)| c == sep)?;
    Some((&s[..i], &s[i + sep.len_utf8()..]))
}

fn split_at_boundaries(s: &str, boundary: impl Fn(char) -> bool) -> impl Iterator<Item = &str> {
    let mut start = 0;
    top_level(s).filter(move |&(_, c)| boundary(c)).chain(std::iter::once((s.len(), '\0'))).map(move |(i, c)| {
        let part = &s[start..i];
        start = i + c.len_utf8();
        part
    })
}

/// Splits `s` on `sep` outside parentheses and quotes.
pub fn split_top(s: &str, sep: char) -> Vec<&str> {
    split_at_boundaries(s, move |c| c == sep).map(str::trim).collect()
}

/// Splits on whitespace outside parentheses and quotes.
pub fn split_ws(s: &str) -> Vec<&str> {
    split_at_boundaries(s, char::is_whitespace).filter(|p| !p.is_empty()).collect()
}

/// One to four values for the four sides or corners, filled in as `margin` fills them.
pub(crate) fn four<T: Clone>(v: &[T]) -> Option<[T; 4]> {
    let at = match v.len() {
        1 => [0, 0, 0, 0],
        2 => [0, 1, 0, 1],
        3 => [0, 1, 2, 1],
        4 => [0, 1, 2, 3],
        _ => return None,
    };
    Some(at.map(|i| v[i].clone()))
}

/// The horizontal and vertical radius of each corner in `10px 20px / 5px`, from the top left
/// clockwise. Without a slash both are the same.
pub(crate) fn corner_radii(v: &str) -> Option<[[&str; 2]; 4]> {
    let sides = split_top(v, '/').into_iter().map(|part| four(&split_ws(part))).collect::<Option<Vec<_>>>()?;
    match sides[..] {
        [r] => Some(r.map(|r| [r; 2])),
        [x, y] => Some(std::array::from_fn(|i| [x[i], y[i]])),
        _ => None,
    }
}

/// `name(args)` → `(name, args)`, lowercased name.
pub fn function(s: &str) -> Option<(String, &str)> {
    let s = s.trim();
    let open = s.find('(')?;
    if !s.ends_with(')') {
        return None;
    }
    let name = s[..open].trim();
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return None;
    }
    Some((name.to_ascii_lowercase(), &s[open + 1..s.len() - 1]))
}
