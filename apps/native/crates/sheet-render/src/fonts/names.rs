//! What [`super::bundled`] reads from the bundled files, for a page that has none of them.

use super::Family;

type Axis = (&'static str, f32, f32);

/// Family, weights and variable axes. Every bundled face is upright.
const FAMILIES: &[(&str, &[u16], &[Axis])] = &[
    ("Allo Variable", &[400], &[("ROND", 0.0, 100.0), ("opsz", 9.0, 32.0), ("wght", 100.0, 900.0)]),
    ("Archivo SemiBold", &[600], &[("wght", 100.0, 900.0)]),
    ("DM Sans 9pt", &[400], &[("wght", 100.0, 1000.0)]),
    ("Fira Code Light", &[300], &[("wght", 300.0, 700.0)]),
    ("Geist", &[400], &[("wght", 100.0, 900.0)]),
    ("Geist Mono", &[400], &[("wght", 100.0, 900.0)]),
    ("IBM Plex Mono", &[400, 500, 700], &[]),
    ("IBM Plex Sans", &[400], &[("wdth", 75.0, 100.0), ("wght", 100.0, 700.0)]),
    ("Inter", &[400], &[("wght", 100.0, 900.0)]),
    ("JetBrains Mono", &[400], &[("wght", 400.0, 800.0)]),
    ("Lora", &[400], &[("wght", 400.0, 700.0)]),
    ("Manrope ExtraLight", &[200], &[("wght", 200.0, 800.0)]),
    ("Outfit Thin", &[100], &[("wght", 100.0, 900.0)]),
    ("Paper Mono", &[400], &[("wght", 100.0, 800.0)]),
    ("Playfair Display", &[400], &[("wght", 400.0, 900.0)]),
    ("Roboto Mono", &[400], &[("wght", 100.0, 700.0)]),
    ("Space Grotesk Light", &[300], &[("wght", 300.0, 700.0)]),
    ("Space Mono", &[400, 700], &[]),
    ("Spline Sans Mono", &[400], &[("wght", 300.0, 700.0)]),
];

pub(super) fn families() -> Vec<Family> {
    FAMILIES.iter().map(|(name, weights, axes)| Family {
        name: (*name).into(), bundled: true, weights: weights.to_vec(), styles: vec!["normal"],
        axes: axes.iter().map(|(tag, min, max)| ((*tag).to_owned(), [*min, *max])).collect(),
    }).collect()
}

#[cfg(test)]
#[test]
fn the_names_match_the_bundled_files() {
    let read = |families: &[Family]| families.iter().map(|f| {
        let axes: Vec<_> = f.axes.iter().map(|(tag, [min, max])| (tag.clone(), *min, *max)).collect();
        (f.name.clone(), f.weights.clone(), f.styles.clone(), axes)
    }).collect::<Vec<_>>();
    assert_eq!(read(&families()), read(super::bundled()));
}
