//! The box tree Taffy lays out. It stands in for Taffy's own `TaffyTree`, which makes every
//! `calc()` 0 and can keep a stale size after a change. Here `calc()`, `min()`, `max()` and
//! `clamp()` resolve against the box Taffy measures percentages by, and a change clears every box
//! around it.

use sheet_css::length::Length;
use taffy::prelude::*;
use taffy::style::BoxSizing;
use taffy::{
    BlockContext, Cache, CacheTree, CompactLength, DetailedGridInfo, DetailedLayoutInfo, Layout, LayoutBlockContainer, LayoutContainingBlock,
    LayoutFlexboxContainer, LayoutGridContainer, LayoutInput, LayoutOutput, LayoutPartialTree, MaybeResolve, RequestedAxis, ResolveOrZero, RoundTree,
    RunMode, TraversePartialTree, TraverseTree,
};

/// The lengths Taffy's styles name by handle, because only the box they resolve against orders
/// or sums them.
#[derive(Default)]
pub struct Lengths(Vec<Entry>);

struct Entry {
    length: Length,
    /// Margins and insets go below zero. Sizes, padding and gaps stop there.
    signed: bool,
    /// The width of a box that has one without any content: its points hold where CSS counts a
    /// `width` with a percentage as `auto`.
    natural: bool,
}

impl Lengths {
    /// Taffy keeps a handle in a pointer it never follows: any address that isn't null and
    /// leaves the low three bits clear.
    pub fn handle(&mut self, length: Length, signed: bool) -> *const () {
        self.push(Entry { length, signed, natural: false })
    }

    /// The width of a box that is as wide as `length` when nothing says otherwise.
    pub fn natural_width(&mut self, length: Length) -> Dimension {
        length.fixed().map_or_else(|| Dimension::calc(self.push(Entry { length, signed: false, natural: true })), Dimension::length)
    }

    fn push(&mut self, entry: Entry) -> *const () {
        self.0.push(entry);
        std::ptr::without_provenance(self.0.len() << 3)
    }

    fn entry(&self, handle: *const ()) -> Option<&Entry> {
        (handle.addr() >> 3).checked_sub(1).and_then(|i| self.0.get(i))
    }

    fn resolve(&self, handle: *const (), basis: f32) -> f32 {
        let Some(entry) = self.entry(handle) else { return 0.0 };
        let length = entry.length.resolve(basis).unwrap_or(0.0);
        if entry.signed { length } else { length.max(0.0) }
    }

    /// `None` when `style` has no points beside a percentage to lose.
    fn before_width(&mut self, style: &Style) -> Option<Box<BeforeWidth>> {
        let at_zero = |raw: CompactLength| raw.is_plain_calc().then(|| self.resolve(raw.calc_value(), 0.0));
        let padding = style.padding.map(|side| at_zero(side.into_raw()).map_or(side, LengthPercentage::length));
        let margin = style.margin.map(|side| at_zero(side.into_raw()).map_or(side, LengthPercentageAuto::length));
        let min = style.min_size.width;
        let min = at_zero(min.into_raw()).map_or(min, LengthPercentageAuto::length);
        let width = style.size.width;
        let raw = width.into_raw();
        let natural = raw.is_plain_calc() && self.entry(raw.calc_value()).is_some_and(|entry| entry.natural);
        let width = at_zero(raw).filter(|_| natural).map_or(width, Dimension::length);
        let widens = padding != style.padding || min != style.min_size.width || width != style.size.width;
        if !widens && margin == style.margin {
            return None;
        }
        let mut in_grid = style.clone();
        if widens && style.box_sizing == BoxSizing::ContentBox {
            let mut wait = |raw: CompactLength| (raw.tag() == CompactLength::LENGTH_TAG).then(|| self.handle(Length::px(raw.value()), false));
            if let Some(width) = wait(style.size.width.into_raw()) {
                in_grid.size.width = Dimension::calc(width);
            }
            if let Some(max) = wait(style.max_size.width.into_raw()) {
                in_grid.max_size.width = LengthPercentageAuto::calc(max);
            }
        }
        let size = Size { width, height: style.size.height };
        let at_zero = Style { padding, margin, size, min_size: Size { width: min, height: style.min_size.height }, ..style.clone() };
        Some(Box::new(BeforeWidth { at_zero, in_grid }))
    }
}

/// How a style reads while the width it takes percentages of is still being worked out from
/// content. CSS then counts the percentages in its padding, margins and `min-width` as 0. Taffy,
/// which resolves nothing without a width, would leave out the points beside them too.
struct BeforeWidth {
    /// Those points, without the percentages.
    at_zero: Style,
    /// For a grid, which reads an item's style once and resolves it both before and after it
    /// knows the column. A content box's width in points waits for the column as its padding
    /// does, so that the grid measures the box instead of adding up the part it can resolve.
    in_grid: Style,
}

/// Sizes the content of a childless box from the dimensions already known, the room there is and
/// the size of the box around it, as far as that is known.
type Measure<'a, C> = dyn FnMut(Option<&C>, Size<Option<f32>>, Size<AvailableSpace>, Size<Option<f32>>) -> Size<f32> + 'a;

struct Node<C> {
    parent: Option<NodeId>,
    style: Style,
    before_width: Option<Box<BeforeWidth>>,
    /// Whether a child in its flow has a [`BeforeWidth`].
    mixed: bool,
    /// Whether the padding of this box, or in its text, has a percentage of the width around it.
    relative: bool,
    /// Whether the pass under way knows the width this box's percentages are of.
    placed: bool,
    /// Whether it knows this box's own width, which its children's percentages are of.
    sized: bool,
    /// The width inside this flex box, where the pass under way knows it.
    inner_width: Option<f32>,
    /// The resolved `[column_gap, row_gap]` used by layout against this box's definite inner size.
    gap: [f32; 2],
    children: Vec<NodeId>,
    context: Option<C>,
    cache: Option<Box<Cache>>,
    unrounded: Layout,
    rounded: Layout,
    /// The absolute boxes this one contains, wherever they sit below it.
    hoisted: Vec<NodeId>,
    detail: DetailedLayoutInfo,
}

pub struct Tree<C> {
    nodes: Vec<Node<C>>,
    pub lengths: Lengths,
}

impl<C> Tree<C> {
    pub fn with_capacity(capacity: usize) -> Self {
        Tree { nodes: Vec::with_capacity(capacity), lengths: Lengths::default() }
    }

    pub fn add(&mut self, style: Style, context: Option<C>, children: Vec<NodeId>) -> NodeId {
        let id = NodeId::from(self.nodes.len());
        let mut mixed = false;
        for &child in &children {
            let child = &mut self.nodes[usize::from(child)];
            child.parent = Some(id);
            mixed |= child.before_width.is_some() && !child.style.position.is_out_of_flow();
        }
        self.nodes.push(Node {
            parent: None,
            before_width: self.lengths.before_width(&style),
            mixed,
            relative: [style.padding.left, style.padding.right].into_iter().any(|side| side.into_raw().uses_percentage()),
            placed: true,
            sized: true,
            inner_width: None,
            gap: [0.0; 2],
            style,
            children,
            context,
            cache: None,
            unrounded: Layout::new(),
            rounded: Layout::new(),
            hoisted: Vec::new(),
            detail: DetailedLayoutInfo::None,
        });
        id
    }

    /// Says that how wide the content of `id` is has a percentage of the width around it in it.
    pub fn takes_percentages(&mut self, id: NodeId) {
        self.nodes[usize::from(id)].relative = true;
    }

    pub fn children(&self, id: NodeId) -> &[NodeId] {
        &self.nodes[usize::from(id)].children
    }

    /// How big the box around `id` is inside its border and padding.
    pub fn around(&self, id: NodeId) -> Option<Size<f32>> {
        let outer = &self.nodes[usize::from(self.nodes[usize::from(id)].parent?)].unrounded;
        Some(Size {
            width: outer.size.width - (outer.padding + outer.border).horizontal_axis_sum(),
            height: outer.size.height - (outer.padding + outer.border).vertical_axis_sum(),
        })
    }

    pub fn context(&self, id: NodeId) -> Option<&C> {
        self.nodes[usize::from(id)].context.as_ref()
    }

    /// Takes `id` out of its parent. The next [`compute`](Self::compute) lays the rest out again.
    pub fn detach(&mut self, id: NodeId) {
        if let Some(parent) = self.nodes[usize::from(id)].parent.take() {
            self.nodes[usize::from(parent)].children.retain(|&child| child != id);
            self.changed(parent);
        }
    }

    /// Forgets the sizes of `id` and the boxes around it, whose content changed. Every box up to
    /// the root is cleared, where `TaffyTree` stops at the first with nothing to forget. That one
    /// may say nothing of the rest: Taffy doesn't keep every size it measures, such as that of a
    /// box whose margins collapse with its content's.
    pub fn changed(&mut self, id: NodeId) {
        let mut next = Some(id);
        while let Some(id) = next {
            let node = &mut self.nodes[usize::from(id)];
            if let Some(cache) = &mut node.cache { cache.clear(); }
            next = node.parent;
        }
    }

    pub fn rounded(&self, id: NodeId) -> &Layout {
        &self.nodes[usize::from(id)].rounded
    }

    pub fn unrounded(&self, id: NodeId) -> &Layout {
        &self.nodes[usize::from(id)].unrounded
    }

    pub fn gap(&self, id: NodeId) -> [f32; 2] {
        self.nodes[usize::from(id)].gap
    }

    /// Lays out `root` in `space`.
    pub fn compute<'t>(&'t mut self, root: NodeId, space: Size<AvailableSpace>, measure: &'t mut Measure<'t, C>) {
        let mut pass = Pass { tree: self, measure };
        taffy::compute_root_layout(&mut pass, root, space);
        taffy::round_layout(&mut pass, root);
    }
}

struct Pass<'t, C> {
    tree: &'t mut Tree<C>,
    measure: &'t mut Measure<'t, C>,
}

impl<C> Pass<'_, C> {
    fn node(&self, id: NodeId) -> &Node<C> {
        &self.tree.nodes[usize::from(id)]
    }

    fn node_mut(&mut self, id: NodeId) -> &mut Node<C> {
        &mut self.tree.nodes[usize::from(id)]
    }

    /// The style of a box as it lays itself out.
    fn own_style(&self, id: NodeId) -> &Style {
        self.node(id).own_style()
    }

    /// The style of a flex item or a block as its parent lays it out.
    fn item_style(&self, id: NodeId) -> &Style {
        let node = self.node(id);
        match &node.before_width {
            Some(before) if node.parent.is_some_and(|parent| !self.node(parent).sized) => &before.at_zero,
            _ => &node.style,
        }
    }
}

impl<C> Node<C> {
    fn own_style(&self) -> &Style {
        match &self.before_width {
            Some(before) if !self.placed => &before.at_zero,
            _ => &self.style,
        }
    }
}

impl<C> Pass<'_, C> {
    fn lay_out(&mut self, id: NodeId, mut inputs: LayoutInput, block: Option<&mut BlockContext<'_>>) -> LayoutOutput {
        if inputs.run_mode == RunMode::PerformHiddenLayout {
            // Rounding never reaches an absolute box inside a hidden one.
            self.node_mut(id).rounded = Layout::with_order(0);
            return taffy::compute_hidden_layout(self, id);
        }
        // Taffy asks the items of a row how wide they are without the width of the row, even when it
        // knows that. Only those with a percentage of it need it: sizes are kept per width.
        let node = self.node(id);
        if node.relative && inputs.parent_size.width.is_none() {
            inputs.parent_size.width = node.parent.and_then(|row| self.node(row).inner_width);
        }
        taffy::compute_cached_layout(self, id, inputs, |pass, id, mut inputs| {
            // How tall the content is depends on how wide this box is, and in one pass Taffy would
            // work both out from the same margins and padding. So the width comes first, from their
            // points alone, and the rest from what their percentages are of it. A box that has to
            // keep its proportions takes its content's height as it is.
            let node = pass.node(id);
            if node.mixed && inputs.known_dimensions.width.is_none() && inputs.axis != RequestedAxis::Horizontal && node.style.aspect_ratio.is_none() {
                let across = LayoutInput { run_mode: RunMode::ComputeSize, axis: RequestedAxis::Horizontal, ..inputs };
                inputs.known_dimensions.width = Some(pass.lay_out(id, across, None).size.width);
                inputs.known_dimensions_are_definite.width = true;
            }
            let node = pass.node_mut(id);
            node.placed = inputs.parent_size.width.is_some();
            node.sized = inputs.known_dimensions.width.is_some();
            let style = pass.node(id).own_style();
            let points = |handle, basis| pass.resolve_calc_value(handle, basis);
            let padding = style.padding.resolve_or_zero(inputs.parent_size.width, points);
            let border = style.border.resolve_or_zero(inputs.parent_size.width, points);
            let inset = Size { width: padding.horizontal_axis_sum() + border.horizontal_axis_sum(), height: padding.vertical_axis_sum() + border.vertical_axis_sum() };
            let inner_width = inputs.known_dimensions.width.filter(|_| style.display == Display::Flex).map(|width| (width - inset.width).max(0.0));
            // For flex containers, Taffy resolves cross-axis percentage gaps once against the
            // container's definite inner cross size (or 0 when auto), whereas flex main-axis and
            // grid gaps resolve against the container's final content box.
            let flex_cross_basis = if inputs.run_mode == RunMode::PerformLayout && style.display == Display::Flex {
                let adjust = if style.box_sizing == BoxSizing::ContentBox { inset } else { Size::ZERO };
                let apply_ratio = |size: Size<Option<f32>>| match style.aspect_ratio {
                    Some(r) => match (size.width, size.height) {
                        (Some(w), None) => Size { width: Some(w), height: Some(w / r) },
                        (None, Some(h)) => Size { width: Some(h * r), height: Some(h) },
                        _ => size,
                    },
                    None => size,
                };
                let add = |s: Size<Option<f32>>| Size { width: s.width.map(|v| v + adjust.width), height: s.height.map(|v| v + adjust.height) };
                let min_s = add(apply_ratio(style.min_size.maybe_resolve(inputs.parent_size, points)));
                let max_s = add(apply_ratio(style.max_size.maybe_resolve(inputs.parent_size, points)));
                let own = if inputs.sizing_mode == taffy::SizingMode::InherentSize {
                    let s = add(apply_ratio(style.size.maybe_resolve(inputs.parent_size, points)));
                    Size {
                        width: s.width.map(|v| max_s.width.map_or(v, |m| v.min(m))).map(|v| min_s.width.map_or(v, |m| v.max(m))),
                        height: s.height.map(|v| max_s.height.map_or(v, |m| v.min(m))).map(|v| min_s.height.map_or(v, |m| v.max(m))),
                    }
                } else {
                    Size::NONE
                };
                let pinned = |min: Option<f32>, max: Option<f32>| match (min, max) { (Some(a), Some(b)) if b <= a => Some(a), _ => None };
                let row = matches!(style.flex_direction, FlexDirection::Row | FlexDirection::RowReverse);
                let cross = if row {
                    inputs.known_dimensions.height.or(pinned(min_s.height, max_s.height).or(own.height).map(|v| v.max(inset.height)))
                        .map_or(0.0, |h| h - inset.height)
                } else {
                    inputs.known_dimensions.width.or(pinned(min_s.width, max_s.width).or(own.width).map(|v| v.max(inset.width)))
                        .map_or(0.0, |w| w - inset.width)
                };
                Some((row, cross))
            } else {
                None
            };
            let node = pass.node_mut(id);
            node.inner_width = inner_width;
            let mut output = match (node.style.display, node.children.is_empty()) {
                (Display::None, _) => taffy::compute_hidden_layout(pass, id),
                (_, true) => {
                    let Pass { tree, measure } = &mut *pass;
                    let node = &tree.nodes[usize::from(id)];
                    taffy::compute_leaf_layout(inputs, node.own_style(), |handle, basis| tree.lengths.resolve(handle, basis), |known, space| measure(node.context.as_ref(), known, space, inputs.parent_size))
                }
                (Display::Block, _) => taffy::compute_block_layout(pass, id, inputs, block),
                (Display::FlowRoot, _) => taffy::compute_block_layout(pass, id, inputs, None),
                (Display::Flex, _) => taffy::compute_flexbox_layout(pass, id, inputs),
                (Display::Grid, _) => taffy::compute_grid_layout(pass, id, inputs),
            };
            // Only a full pass places the absolute boxes this one contains. A measuring pass
            // would leave positions behind that a cached full pass never corrects.
            if inputs.run_mode == RunMode::PerformLayout {
                let final_w = (output.size.width - inset.width).max(0.0);
                let final_h = (output.size.height - inset.height).max(0.0);
                let gap = {
                    let style = pass.node(id).own_style();
                    let points = |handle, basis| pass.resolve_calc_value(handle, basis);
                    match (style.display, flex_cross_basis) {
                        (Display::Flex, Some((true, cross_h))) => [
                            style.gap.width.resolve_or_zero(Some(final_w), points).max(0.0),
                            style.gap.height.resolve_or_zero(Some(cross_h), points).max(0.0),
                        ],
                        (Display::Flex, Some((false, cross_w))) => [
                            style.gap.width.resolve_or_zero(Some(cross_w), points).max(0.0),
                            style.gap.height.resolve_or_zero(Some(final_h), points).max(0.0),
                        ],
                        (Display::Grid, _) => [
                            style.gap.width.resolve_or_zero(Some(final_w), points).max(0.0),
                            style.gap.height.resolve_or_zero(Some(final_h), points).max(0.0),
                        ],
                        _ => [0.0, 0.0],
                    }
                };
                pass.node_mut(id).gap = gap;
                taffy::compute_oof_layout(pass, id, &mut output);
            }
            output
        })
    }
}

impl<C> TraversePartialTree for Pass<'_, C> {
    type ChildIter<'a>
        = std::iter::Copied<std::slice::Iter<'a, NodeId>>
    where
        Self: 'a;

    fn child_ids(&self, id: NodeId) -> Self::ChildIter<'_> {
        self.node(id).children.iter().copied()
    }

    fn child_count(&self, id: NodeId) -> usize {
        self.node(id).children.len()
    }

    fn get_child_id(&self, id: NodeId, index: usize) -> NodeId {
        self.node(id).children[index]
    }
}

impl<C> TraverseTree for Pass<'_, C> {}

impl<C> LayoutPartialTree for Pass<'_, C> {
    type CoreContainerStyle<'a>
        = &'a Style
    where
        Self: 'a;
    type CustomIdent = String;

    fn get_core_container_style(&self, id: NodeId) -> &Style {
        self.own_style(id)
    }

    fn resolve_calc_value(&self, handle: *const (), basis: f32) -> f32 {
        self.tree.lengths.resolve(handle, basis)
    }

    fn set_unrounded_layout(&mut self, id: NodeId, layout: &Layout) {
        self.node_mut(id).unrounded = *layout;
    }

    fn compute_child_layout(&mut self, id: NodeId, inputs: LayoutInput) -> LayoutOutput {
        self.lay_out(id, inputs, None)
    }
}

impl<C> LayoutContainingBlock for Pass<'_, C> {
    type OofItemStyle<'a>
        = &'a Style
    where
        Self: 'a;

    fn get_oof_item_style(&self, id: NodeId) -> &Style {
        &self.node(id).style
    }

    fn clear_hoisted_children(&mut self, id: NodeId) {
        self.node_mut(id).hoisted.clear();
    }

    fn add_hoisted_children(&mut self, id: NodeId, hoisted: &[NodeId]) {
        self.node_mut(id).hoisted.extend_from_slice(hoisted);
    }

    fn get_detailed_layout_info(&self, id: NodeId) -> &DetailedLayoutInfo {
        &self.node(id).detail
    }
}

impl<C> CacheTree for Pass<'_, C> {
    fn cache_get(&mut self, id: NodeId, input: &LayoutInput) -> Option<LayoutOutput> {
        self.node_mut(id).cache.as_mut()?.get(input)
    }

    fn cache_store(&mut self, id: NodeId, input: &LayoutInput, output: LayoutOutput) {
        let node = self.node_mut(id);
        // Absolute leaves without text or replaced content have no children
        // to measure. A full Taffy cache per rectangle can cost hundreds of
        // MiB on a flat page. Keep it for text, flow and container layout.
        if node.context.is_none() && node.children.is_empty() && node.style.position.is_out_of_flow() { return; }
        node.cache.get_or_insert_with(Default::default).store(input, output);
    }

    fn cache_clear(&mut self, id: NodeId) {
        if let Some(cache) = &mut self.node_mut(id).cache { cache.clear(); }
    }
}

impl<C> LayoutBlockContainer for Pass<'_, C> {
    type BlockContainerStyle<'a>
        = &'a Style
    where
        Self: 'a;
    type BlockItemStyle<'a>
        = &'a Style
    where
        Self: 'a;

    fn get_block_container_style(&self, id: NodeId) -> &Style {
        self.own_style(id)
    }

    fn get_block_child_style(&self, id: NodeId) -> &Style {
        self.item_style(id)
    }

    fn compute_block_child_layout(&mut self, id: NodeId, inputs: LayoutInput, block: Option<&mut BlockContext<'_>>) -> LayoutOutput {
        self.lay_out(id, inputs, block)
    }
}

impl<C> LayoutFlexboxContainer for Pass<'_, C> {
    type FlexboxContainerStyle<'a>
        = &'a Style
    where
        Self: 'a;
    type FlexboxItemStyle<'a>
        = &'a Style
    where
        Self: 'a;

    fn get_flexbox_container_style(&self, id: NodeId) -> &Style {
        self.own_style(id)
    }

    fn get_flexbox_child_style(&self, id: NodeId) -> &Style {
        self.item_style(id)
    }
}

impl<C> LayoutGridContainer for Pass<'_, C> {
    type GridContainerStyle<'a>
        = &'a Style
    where
        Self: 'a;
    type GridItemStyle<'a>
        = &'a Style
    where
        Self: 'a;

    fn get_grid_container_style(&self, id: NodeId) -> &Style {
        self.own_style(id)
    }

    fn get_grid_child_style(&self, id: NodeId) -> &Style {
        let node = self.node(id);
        node.before_width.as_ref().map_or(&node.style, |before| &before.in_grid)
    }

    fn set_detailed_grid_info(&mut self, id: NodeId, info: DetailedGridInfo) {
        self.node_mut(id).detail = DetailedLayoutInfo::Grid(Box::new(info));
    }
}

impl<C> RoundTree for Pass<'_, C> {
    fn get_unrounded_layout(&self, id: NodeId) -> Layout {
        self.node(id).unrounded
    }

    fn set_final_layout(&mut self, id: NodeId, layout: &Layout) {
        self.node_mut(id).rounded = *layout;
    }

    fn is_out_of_flow(&self, id: NodeId) -> bool {
        let style = &self.node(id).style;
        style.position.is_out_of_flow() && style.display != Display::None
    }

    fn hoisted_child_count(&self, id: NodeId) -> usize {
        self.node(id).hoisted.len()
    }

    fn get_hoisted_child_id(&self, id: NodeId, index: usize) -> NodeId {
        self.node(id).hoisted[index]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn absolute_leaves_track_their_container_without_a_cache_per_rectangle() {
        let mut tree = Tree::<()>::with_capacity(1025);
        let rectangles: Vec<_> = (0..1024).map(|_| tree.add(Style {
            position: Position::Absolute,
            size: Size { width: Dimension::percent(0.5), height: Dimension::length(30.) },
            ..Style::default()
        }, None, Vec::new())).collect();
        let last = rectangles[1023];
        let root = tree.add(Style {
            display: Display::Block,
            size: Size { width: Dimension::length(800.), height: Dimension::length(600.) },
            ..Style::default()
        }, None, rectangles);
        for width in [800., 480.] {
            tree.nodes[usize::from(root)].style.size.width = Dimension::length(width);
            tree.changed(last);
            tree.compute(root, Size::MAX_CONTENT, &mut |_, _, _, _| Size::ZERO);
            assert_eq!(tree.rounded(last).size.width, width / 2.);
            assert_eq!(tree.nodes.iter().filter(|n| n.cache.is_some()).count(), 1);
        }
    }

    #[test]
    fn a_change_reaches_the_root_past_a_box_with_nothing_to_forget() {
        let mut tree = Tree::with_capacity(4);
        let text = tree.add(Style::default(), Some(()), Vec::new());
        let middle = tree.add(Style::default(), None, vec![text]);
        let outer = tree.add(Style::default(), None, vec![middle]);
        let root = tree.add(Style::default(), None, vec![outer]);
        let laid_out = |tree: &mut Tree<()>, height: f32| {
            tree.compute(root, Size::MAX_CONTENT, &mut |_, _, _, _| Size { width: 5.0, height });
            tree.rounded(root).size.height
        };
        assert_eq!(laid_out(&mut tree, 10.0), 10.0);
        assert_eq!(laid_out(&mut tree, 20.0), 10.0, "nothing says the text changed");
        tree.nodes[usize::from(middle)].cache = None;
        tree.changed(text);
        assert_eq!(laid_out(&mut tree, 20.0), 20.0);
    }
}
