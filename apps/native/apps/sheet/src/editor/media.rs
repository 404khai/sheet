use super::{Db, Editor, Node, NodeId, Operation, PageId, Transaction, fmt_px, px};
use sheet_css::style::Overflow;
use sheet_model::frames::{DeviceFrame, FRAME_GAP};

impl Editor {
    fn media_bounds(&self, index: usize) -> [f32; 4] {
        let b = &self.layout.boxes[index];
        let node = &self.styled.nodes[b.styled];
        let style = &node.style;
        let [x, y, w, h] = b.rect;
        let outset = node
            .node_id()
            .and_then(|id| self.doc.nodes.get(id))
            .and_then(DeviceFrame::of)
            .map_or(0., |d| (d.outset * d.scale(w.into(), h.into())) as f32);
        let mut bounds = [x - outset, y - outset, w + 2. * outset, h + 2. * outset];
        if style.overflow_x == Overflow::Visible && style.overflow_y == Overflow::Visible {
            for &child in &b.children {
                bounds = union(bounds, self.media_bounds(child));
            }
        }
        if b.anonymous || style.transforms.is_empty() {
            bounds
        } else {
            sheet_render::paint::BoxTransform::new(b.rect, style).bounds(bounds)
        }
    }

    pub(super) fn media_spot(&self, width: f64, height: f64) -> Result<(PageId, f64, f64), String> {
        let parent = self.page.clone();
        let index = parent.as_ref().and_then(|id| self.layout.by_node.get(id)).copied().unwrap_or(0);
        let page = &self.layout.boxes[index];
        let occupied = page.children.iter().map(|&i| self.media_bounds(i)).filter(|r| r[2] > 0. && r[3] > 0.).reduce(union);
        let bounded = parent.as_deref().filter(|_| self.doc.is_bounded_page(&parent));
        let (x, y) = if let Some([x, y, w, h]) = occupied {
            let right = f64::from(x + w - page.rect[0]);
            let top = f64::from(y - page.rect[1]);
            let next = (right + FRAME_GAP, top);
            if let Some(id) = bounded {
                let below = top + f64::from(h) + FRAME_GAP;
                let candidates = [(next.0, top.max(0.)), (next.0, 0.), (0., below), (0., 0.)];
                candidates
                    .into_iter()
                    .filter(|&(l, t)| {
                        l >= next.0 || t >= below || l + width + FRAME_GAP <= f64::from(x - page.rect[0]) || t + height + FRAME_GAP <= top
                    })
                    .find_map(|(l, t)| self.doc.bounded_frame_spot(id, width, height, Some(l), Some(t)).ok())
                    .ok_or("There isn’t room beside the design. Make space or add an open page.")?
            } else {
                next
            }
        } else if let Some(id) = bounded {
            self.doc.bounded_frame_spot(id, width, height, None, None)?
        } else {
            self.doc.free_frame_spot(parent.as_deref())
        };
        Ok((parent, x, y))
    }

    pub(super) fn insert_icon_nodes(&mut self, db: &Db, name: &str, mut nodes: Vec<Node>) -> bool {
        let Some(Node::Element(root)) = nodes.first_mut() else { return false };
        let dimension = |k: &str| f64::from(px(root.styles.get(k)).unwrap_or(24.));
        let (parent, x, y) = match self.media_spot(dimension("width"), dimension("height")) {
            Ok(spot) => spot,
            Err(message) => {
                self.status = Some(message);
                return false;
            }
        };
        root.order = self.doc.next_order(parent.as_deref());
        root.parent_id = parent;
        root.styles.insert("position".into(), "absolute".into());
        root.styles.insert("left".into(), fmt_px(x as f32));
        root.styles.insert("top".into(), fmt_px(y as f32));
        let id = root.id.clone();
        let ops = nodes.into_iter().map(|node| Operation::NodeInsert { node }).collect();
        self.transact(db, Transaction::new(format!("Insert {name} icon"), ops));
        self.select_media(id)
    }

    pub(super) fn select_media(&mut self, id: NodeId) -> bool {
        if !self.doc.nodes.contains_key(&id) {
            return false;
        }
        let rect = self.displayed_rect(&id);
        self.select(Some(id));
        if let Some(rect) = rect {
            self.reveal_insert(rect);
        }
        true
    }
}

pub(super) fn union([x, y, w, h]: [f32; 4], [a, b, c, d]: [f32; 4]) -> [f32; 4] {
    let left = x.min(a);
    let top = y.min(b);
    [left, top, (x + w).max(a + c) - left, (y + h).max(b + d) - top]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::App;
    use sheet_icons::Library;

    fn selected(ed: &Editor) -> [f32; 4] {
        let id = ed.selected.as_deref().expect("selection");
        assert_eq!(ed.doc.element(id).expect("artwork").parent_id, ed.page);
        ed.displayed_rect(id).expect("drawn")
    }

    #[test]
    fn artwork_uses_the_active_page_and_clears_the_rendered_design() {
        let mut app = App::init_at(":memory:".into(), true);
        app.create();
        app.with_editor(|ed, db| {
            ed.add_rect(db, [8000., -700., 400., 300.]);
            ed.add_page(db);
            ed.insert_icon(db, Library::Hugeicons, "Heart");
            assert_eq!(selected(ed), [80., 80., 24., 24.]);
            ed.select(None);
            assert!(ed.paste_html(db, "<div style='position:relative;width:50%;height:80px'><div style='position:absolute;left:960px;top:0px;width:200px;height:80px;transform:translateX(90px)'></div></div>"));
            let group = ed.selected.clone().expect("group");
            let svg = "<svg viewBox='0 0 144 40'><rect width='144' height='40'/></svg>";
            assert!(ed.insert_svg(db, svg, "Logo"));
            let id = ed.selected.clone().expect("logo");
            let [x, y, w, h] = selected(ed);
            assert!(x >= 1250. + FRAME_GAP as f32, "the transformed child extends beyond its group: {x}");
            assert_eq!((w, h), (144., 40.));
            ed.select(Some(group));
            ed.insert_icon_copy(db, &id);
            assert_eq!(selected(ed), [x + w + FRAME_GAP as f32, y, w, h]);
            ed.insert_icon(db, Library::Lucide, "Heart");
            assert_eq!(selected(ed), [x + 2. * (w + FRAME_GAP as f32), y, 24., 24.]);
        });
    }

    #[test]
    fn asset_tiles_clear_selected_frames_but_uploads_and_explicit_drops_keep_their_targets() {
        let dir = tempfile::tempdir().expect("sandbox");
        let files = [dir.path().join("one.png"), dir.path().join("two.png")];
        for path in &files {
            image::RgbaImage::from_pixel(20, 14, image::Rgba([80, 30, 190, 255])).save(path).expect("image");
        }
        let mut app = App::init_at(dir.path().join("test.db"), true);
        app.create();
        app.with_editor(|ed, db| {
            ed.add_frame(db, 360., 300., "Main");
            let frame = ed.selected.clone().expect("frame");
            let revision = ed.revision();
            ed.import_images(db, &files, None);
            assert_eq!(ed.revision(), revision);
            assert_eq!(ed.assets.len(), 2);
            let item = ed.assets[0].clone();
            ed.insert_asset(db, &item);
            assert_eq!(selected(ed), [488., 80., 240., 160.]);
            ed.set_camera([15., 25.], 2.);
            ed.import_images(db, &files, Some([155., 170.]));
            let dropped: Vec<_> = ed.index.children(&frame).iter().map(|id| ed.displayed_rect(id).expect("dropped")).collect();
            assert_eq!(dropped, [[145., 163., 20., 14.], [169., 187., 20., 14.]]);
            assert_eq!((ed.pan, ed.zoom), ([15., 25.], 2.));
            ed.drop_images(db, &files, None);
            assert_eq!(selected(ed), [844., 80., 20., 14.]);
        });
    }

    #[test]
    fn bounded_pages_wrap_then_refuse_clipped_artwork() {
        use sheet_model::frames::{PageSpec, page_node};
        let mut app = App::init_at(":memory:".into(), true);
        app.create();
        app.with_editor(|ed, db| {
            let node = page_node(PageSpec { name: "Small", order: 1., width: 160., height: 160., background: None, open: false });
            let page = node.id().to_owned();
            ed.transact(db, Transaction::new("Page", vec![Operation::NodeInsert { node }]));
            ed.set_page(Some(page));
            ed.add_frame(db, 160., 80., "Top");
            ed.insert_icon(db, Library::Lucide, "Heart");
            assert_eq!(selected(ed), [0., 128., 24., 24.]);
            let revision = ed.revision();
            assert!(!ed.insert_svg(db, "<svg viewBox='0 0 140 190'/>", "Oversized"));
            assert_eq!(ed.revision(), revision);
            assert!(ed.status.is_some());
        });
    }

    #[test]
    fn clipboard_svg_is_artwork_but_positioned_markup_keeps_its_coordinates() {
        let mut app = App::init_at(":memory:".into(), true);
        app.create();
        app.with_editor(|ed, db| ed.add_frame(db, 280., 160., "Selected"));
        let board = rune::clipboard::memory();
        let mut rt = rune::Runtime::new(app, crate::view, (1280., 800.), rune::Env::default());
        rt.use_clipboard(&board);
        rt.on_key = Some(crate::on_key);
        rt.frame(0.);
        let mut paste = |markup: &str| {
            board.set_text(markup);
            rt.key(rune::KeyEvent { key: rune::Key::Command('v'), mods: rune::Mods { cmd: true, ..Default::default() } });
            rt.frame(0.016);
            rt.frame(0.016);
            selected(rt.state.editor().expect("open"))
        };
        assert_eq!(paste("<svg viewBox='0 0 50 20'><circle cx='10' cy='10' r='10'/></svg>"), [408., 80., 50., 20.]);
        assert_eq!(paste("<svg style='position:absolute;left:43px;top:51px;width:12px;height:18px'></svg>"), [43., 51., 12., 18.]);
    }
}
