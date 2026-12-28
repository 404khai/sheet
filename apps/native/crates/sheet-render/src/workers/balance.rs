//! Estimate independent frames in source order. The worker pool can steal
//! batches, but sorting frames by size would change the merged paint order.

use std::ops::Range;

use sheet_layout::Layout;
use sheet_model::{Document, Index};

/// Count a shallow sample of the tree. Following wrappers matters when a
/// whole board is a single group. Cap the probes per root so preparing
/// parallel work never requires a second traversal of a deep design.
fn estimate(index: &Index, id: &str, probes: usize) -> usize {
    let children = index.children(id);
    let n = children.len();
    if n == 0 || probes == 1 { return 1 + n; }
    let samples = n.min(4).min(probes - 1);
    let budget = (probes - 1) / samples;
    let sum: usize = (0..samples).map(|i| estimate(index, &children[i * n / samples], budget)).sum();
    1 + sum.saturating_mul(n).div_ceil(samples).min(u16::MAX as usize)
}

fn costs(values: impl Iterator<Item = usize>) -> Option<Vec<u16>> {
    let values: Vec<_> = values.map(|n| n.min(u16::MAX as usize) as u16).collect();
    values.windows(2).any(|pair| pair[0] != pair[1]).then_some(values)
}

pub(super) fn layers(doc: &Document, roots: &[String]) -> Option<Vec<u16>> {
    // A flat canvas can have hundreds of thousands of uniform roots.
    if doc.nodes.len() <= roots.len() { return None; }
    let index = doc.index();
    costs(roots.iter().map(|root| estimate(&index, root, 9)))
}

pub(super) fn boxes(layout: &Layout, roots: &[usize]) -> Option<Vec<u16>> {
    // Layout emits boxes in preorder. Each top-level subtree ends at
    // the next root, including its anonymous text and grouping boxes.
    if layout.boxes.len() <= roots.len() + 1 { return None; }
    let ends = roots.iter().copied().skip(1).chain([layout.boxes.len()]);
    costs(roots.iter().zip(ends).map(|(&start, end)| end.saturating_sub(start).max(1)))
}

pub(super) fn batches(costs: &[u16], jobs: usize) -> Vec<Range<usize>> {
    let budget = costs.iter().map(|&v| usize::from(v)).sum::<usize>().div_ceil(jobs);
    let mut batches = Vec::with_capacity(jobs);
    let (mut start, mut used) = (0, 0);
    for (i, &cost) in costs.iter().enumerate() {
        let cost = usize::from(cost);
        if i > start && used + cost > budget {
            batches.push(start..i);
            start = i;
            used = 0;
        }
        used += cost;
    }
    if start < costs.len() { batches.push(start..costs.len()); }
    batches
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adjacent_large_boards_are_stealable_without_reordering() {
        let mut weights = [1u16; 192];
        weights[32..40].fill(2000);
        for width in [1, 2, 4, 8, 12] {
            let chunks = batches(&weights, width * 4);
            assert!(chunks.iter().all(|range| !range.is_empty()));
            assert!(chunks.iter().cloned().flatten().eq(0..weights.len()));
            let budget = weights.iter().map(|&w| usize::from(w)).sum::<usize>().div_ceil(width * 4);
            for range in chunks {
                let cost = weights[range.clone()].iter().map(|&w| usize::from(w)).sum::<usize>();
                assert!(cost <= budget || range.len() == 1);
            }
        }
        assert!(costs([1; 100].into_iter()).is_none());
    }
}
