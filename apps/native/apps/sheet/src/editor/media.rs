use super::{Db, Editor, Node, NodeId, Operation, PageId, Transaction, fmt_px, px};
use sheet_css::style::Overflow;
use sheet_model::frames::{DeviceFrame, FRAME_GAP};
use sheet_render::paint::BoxTransform;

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
        if b.anonymous || style.transforms().is_empty() {
            bounds
        } else {
            BoxTransform::new(b.rect, style).bounds(bounds)
        }
    }

    pub(super) fn media_rect(&self, id: &str) -> Option<[f32; 4]> {
        self.layout.by_node.get(id).map(|&i| self.media_bounds(i))
    }

    pub(crate) fn media_spot(&self, width: f64, height: f64) -> Result<(PageId, f64, f64), String> {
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

    fn icon_spot(&self, root: &sheet_model::ElementNode) -> Result<(f32, f32), String> {
        let [dx, dy, w, h] = if self.doc.stylesheets.is_empty()
            && root.styles.keys().all(|k| matches!(k.as_str(), "width" | "height" | "position" | "left" | "top"))
            && let (Some(w), Some(h)) = (px(root.styles.get("width")), px(root.styles.get("height")))
        {
            [0., 0., w, h]
        } else {
            let tx = Transaction::new("Measure icon", vec![Operation::NodeInsert { node: Node::Element(root.clone()) }]);
            let preview = self.doc.apply(&tx).map_err(|e| e.to_string())?;
            let (styled, layout) = sheet_render::lay_out(&preview.document, &self.page, &self.images);
            let i = layout.by_node.get(&root.id).ok_or("The SVG is hidden. Check its display style before inserting it.")?;
            let b = &layout.boxes[*i];
            let [x, y, w, h] = BoxTransform::new(b.rect, &styled.nodes[b.styled].style).bounds(b.rect);
            let page = self.page.as_ref().and_then(|id| layout.by_node.get(id)).copied().unwrap_or(0);
            let [left, top, ..] = layout.boxes[page].rect;
            [x - left, y - top, w, h]
        };
        let (_, x, y) = self.media_spot(w.into(), h.into())?;
        Ok((x as f32 - dx, y as f32 - dy))
    }

    pub(super) fn insert_icon_nodes(&mut self, db: &Db, name: &str, mut nodes: Vec<Node>) -> bool {
        let Some(Node::Element(root)) = nodes.first_mut() else { return false };
        root.order = self.doc.next_order(self.page.as_deref());
        root.parent_id = self.page.clone();
        root.styles.insert("position".into(), "absolute".into());
        root.styles.insert("left".into(), "0px".into());
        root.styles.insert("top".into(), "0px".into());
        let (x, y) = match self.icon_spot(root) {
            Ok(spot) => spot,
            Err(message) => {
                self.status = Some(message);
                return false;
            }
        };
        root.styles.insert("left".into(), fmt_px(x));
        root.styles.insert("top".into(), fmt_px(y));
        let id = root.id.clone();
        let ops = nodes.into_iter().map(|node| Operation::NodeInsert { node }).collect();
        self.transact(db, Transaction::new(format!("Insert {name} icon"), ops));
        self.select_media(id)
    }

    pub(crate) fn select_media(&mut self, id: NodeId) -> bool {
        if !self.doc.nodes.contains_key(&id) {
            return false;
        }
        let rect = self.media_rect(&id);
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
        let files = files.map(rune::FileHandle::from_path);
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
    fn svg_clipboard_preserves_css_dimensions_and_places_the_artwork_outside_the_frame() {
        let mut app = App::init_at(":memory:".into(), true);
        app.create();
        app.with_editor(|ed, db| ed.add_frame(db, 280., 160., "Selected"));
        let board = rune::clipboard::memory();
        board.set_text("<svg style='width:100px;height:60px'><rect width='100' height='60'/></svg>");
        let mut rt = rune::Runtime::new(app, crate::view, (1280., 800.), rune::Env::default());
        rt.use_clipboard(&board);
        rt.frame(0.);
        rt.update(|s, tx| s.paste_layers(tx));
        rt.frame(0.016);
        rt.frame(0.016);
        let ed = rt.state.editor().expect("open");
        assert_eq!(selected(ed), [408., 80., 100., 60.]);
        let svg = ed.doc.element(ed.selected.as_deref().expect("selected")).expect("svg");
        assert_eq!(svg.tag, "svg");
        assert_ne!(svg.attributes.get("viewBox").map(String::as_str), Some("0 0 24 24"));
    }

    #[test]
    fn svg_placement_compensates_for_the_incoming_transform_and_copies_it() {
        let mut app = App::init_at(":memory:".into(), true);
        app.create();
        app.with_editor(|ed, db| {
            ed.add_rect(db, [80., 80., 120., 80.]);
            let svg = "<svg viewBox='0 0 24 24' style='transform:translateX(-100px)'/>";
            assert!(ed.insert_svg(db, svg, "Shifted"));
            let id = ed.selected.clone().expect("shifted");
            assert_eq!(ed.media_bounds(ed.layout.by_node[&id]), [248., 80., 24., 24.]);
            assert_eq!(ed.doc.element(&id).expect("svg").styles["transform"], "translateX(-100px)");
            ed.insert_icon_copy(db, &id);
            let copy = ed.selected.as_ref().expect("copy");
            assert_eq!(ed.media_bounds(ed.layout.by_node[copy]), [320., 80., 24., 24.]);
        });
    }

    #[test]
    fn svg_bounded_page_checks_the_transformed_size_before_saving() {
        use sheet_model::frames::{PageSpec, page_node};
        let mut app = App::init_at(":memory:".into(), true);
        app.create();
        app.with_editor(|ed, db| {
            let node = page_node(PageSpec { name: "Small", order: 1., width: 160., height: 160., background: None, open: false });
            let page = node.id().to_owned();
            ed.transact(db, Transaction::new("Page", vec![Operation::NodeInsert { node }]));
            ed.set_page(Some(page));
            let revision = ed.revision();
            assert!(!ed.insert_svg(db, "<svg viewBox='0 0 90 30' style='transform:scale(2)'/>", "Too wide"));
            assert_eq!(ed.revision(), revision);
            assert!(ed.insert_svg(db, "<svg viewBox='0 0 64 30' style='transform:scale(2)'/>", "Fits"));
            let id = ed.selected.as_ref().expect("scaled");
            assert_eq!(ed.media_bounds(ed.layout.by_node[id]), [0., 0., 128., 60.]);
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
