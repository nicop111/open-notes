//! Cropping an image (FORMAT.md, "Cropping images"): the image fitted into the view with four
//! corner handles. As a rectangle, dragging a corner keeps the shape upright; in perspective,
//! every corner moves freely, like a scan app's page outline. Corners are in pixels of the
//! upright image.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk::gdk;
use gtk::prelude::*;
use opennotes_app::opennotes_core::imaging::{self, Corners};

/// Margin around the image, so handles at its edges stay reachable.
const MARGIN: f64 = 32.0;
/// Handles react within this distance (screen pixels).
const GRAB: f64 = 28.0;

pub struct CropView {
    pub widget: gtk::Overlay,
    area: gtk::DrawingArea,
    /// The image's upright size; corners are in its pixels.
    natural: (f64, f64),
    corners: RefCell<[[f64; 2]; 4]>,
    rectangle: Cell<bool>,
}

impl CropView {
    /// `texture` shows the image (possibly scaled down) whose upright size is `natural`.
    pub fn new(texture: &gdk::Texture, natural: (i32, i32), corners: Option<Corners>) -> Rc<Self> {
        let natural = (natural.0.max(1) as f64, natural.1.max(1) as f64);
        let corners =
            corners.unwrap_or_else(|| imaging::full_corners(natural.0 as u32, natural.1 as u32));
        let picture = gtk::Picture::builder()
            .paintable(texture)
            .can_shrink(true)
            .content_fit(gtk::ContentFit::Contain)
            .margin_top(MARGIN as i32)
            .margin_bottom(MARGIN as i32)
            .margin_start(MARGIN as i32)
            .margin_end(MARGIN as i32)
            .build();
        let area = gtk::DrawingArea::builder()
            .hexpand(true)
            .vexpand(true)
            .build();
        let widget = gtk::Overlay::builder().child(&picture).build();
        widget.add_overlay(&area);
        let view = Rc::new(Self {
            widget,
            area: area.clone(),
            natural,
            corners: RefCell::new(corners.map(|[x, y]| [x as f64, y as f64])),
            rectangle: Cell::new(imaging::is_rectangle(&corners)),
        });

        let this = Rc::downgrade(&view);
        area.set_draw_func(move |_, cr, width, height| {
            if let Some(this) = this.upgrade() {
                this.draw(cr, width as f64, height as f64);
            }
        });
        let drag = gtk::GestureDrag::new();
        let grabbed = Rc::new(Cell::new(None::<(usize, [f64; 2])>));
        let (this, grab) = (Rc::downgrade(&view), grabbed.clone());
        drag.connect_drag_begin(move |gesture, x, y| {
            let Some(this) = this.upgrade() else { return };
            match this.nearest_corner(x, y) {
                Some(i) => {
                    grab.set(Some((i, [x, y])));
                    gesture.set_state(gtk::EventSequenceState::Claimed);
                }
                None => {
                    grab.set(None);
                    gesture.set_state(gtk::EventSequenceState::Denied);
                }
            }
        });
        let (this, grab) = (Rc::downgrade(&view), grabbed);
        drag.connect_drag_update(move |_, dx, dy| {
            if let (Some(this), Some((i, [x, y]))) = (this.upgrade(), grab.get()) {
                this.move_corner(i, this.to_image(x + dx, y + dy));
            }
        });
        area.add_controller(drag);
        let motion = gtk::EventControllerMotion::new();
        let this = Rc::downgrade(&view);
        motion.connect_motion(move |controller, x, y| {
            if let Some(this) = this.upgrade() {
                let cursor = this.nearest_corner(x, y).map(|_| "grab");
                if let Some(widget) = controller.widget() {
                    widget.set_cursor_from_name(cursor);
                }
            }
        });
        area.add_controller(motion);
        view
    }

    /// The corners as stored (rounded); `None` if they don't make a usable crop.
    pub fn corners(&self) -> Option<Corners> {
        let corners = self
            .corners
            .borrow()
            .map(|[x, y]| [x.round() as i64, y.round() as i64]);
        imaging::valid_corners(&corners).then_some(corners)
    }

    pub fn is_rectangle(&self) -> bool {
        self.rectangle.get()
    }

    /// Switches between a plain (upright rectangle) and a perspective crop. Going back to a
    /// rectangle takes the bounding box of the outline.
    pub fn set_rectangle(&self, rectangle: bool) {
        self.rectangle.set(rectangle);
        if rectangle {
            let c = *self.corners.borrow();
            let (left, right) = (c[0][0].min(c[3][0]), c[1][0].max(c[2][0]));
            let (top, bottom) = (c[0][1].min(c[1][1]), c[2][1].max(c[3][1]));
            *self.corners.borrow_mut() =
                [[left, top], [right, top], [right, bottom], [left, bottom]];
            self.area.queue_draw();
        }
    }

    /// Back to the whole image.
    pub fn reset(&self) {
        *self.corners.borrow_mut() = [
            [0.0, 0.0],
            [self.natural.0, 0.0],
            [self.natural.0, self.natural.1],
            [0.0, self.natural.1],
        ];
        self.area.queue_draw();
    }

    /// Scale and offset of the image inside the area (as the picture draws it).
    fn geometry(&self) -> (f64, f64, f64) {
        let (w, h) = (self.area.width() as f64, self.area.height() as f64);
        let (bw, bh) = ((w - 2.0 * MARGIN).max(1.0), (h - 2.0 * MARGIN).max(1.0));
        let scale = (bw / self.natural.0).min(bh / self.natural.1);
        let left = MARGIN + (bw - self.natural.0 * scale) / 2.0;
        let top = MARGIN + (bh - self.natural.1 * scale) / 2.0;
        (scale, left, top)
    }

    fn to_screen(&self, [x, y]: [f64; 2]) -> [f64; 2] {
        let (scale, left, top) = self.geometry();
        [left + x * scale, top + y * scale]
    }

    fn to_image(&self, x: f64, y: f64) -> [f64; 2] {
        let (scale, left, top) = self.geometry();
        [
            ((x - left) / scale).clamp(0.0, self.natural.0),
            ((y - top) / scale).clamp(0.0, self.natural.1),
        ]
    }

    fn nearest_corner(&self, x: f64, y: f64) -> Option<usize> {
        let corners = *self.corners.borrow();
        (0..4)
            .map(|i| {
                let [cx, cy] = self.to_screen(corners[i]);
                (i, (cx - x).hypot(cy - y))
            })
            .filter(|(_, d)| *d <= GRAB)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, _)| i)
    }

    fn move_corner(&self, i: usize, [x, y]: [f64; 2]) {
        let mut corners = *self.corners.borrow();
        corners[i] = [x, y];
        if self.rectangle.get() {
            // The neighbours share an edge with the moved corner: TL-TR and BL-BR are rows,
            // TL-BL and TR-BR columns.
            let (row, column) = match i {
                0 => (1, 3),
                1 => (0, 2),
                2 => (3, 1),
                _ => (2, 0),
            };
            corners[row][1] = y;
            corners[column][0] = x;
        }
        let rounded = corners.map(|[x, y]| [x.round() as i64, y.round() as i64]);
        if imaging::valid_corners(&rounded) {
            *self.corners.borrow_mut() = corners;
            self.area.queue_draw();
        }
    }

    fn draw(&self, cr: &gtk::cairo::Context, width: f64, height: f64) {
        let points = self.corners.borrow().map(|c| self.to_screen(c));
        // Dim what is cut away.
        cr.set_fill_rule(gtk::cairo::FillRule::EvenOdd);
        cr.rectangle(0.0, 0.0, width, height);
        cr.move_to(points[0][0], points[0][1]);
        for p in &points[1..] {
            cr.line_to(p[0], p[1]);
        }
        cr.close_path();
        cr.set_source_rgba(0.0, 0.0, 0.0, 0.55);
        let _ = cr.fill();
        let accent = gdk::RGBA::parse(crate::palette::primary(true)).unwrap_or(gdk::RGBA::WHITE);
        cr.set_line_width(2.0);
        cr.move_to(points[0][0], points[0][1]);
        for p in &points[1..] {
            cr.line_to(p[0], p[1]);
        }
        cr.close_path();
        cr.set_source_rgba(
            accent.red() as f64,
            accent.green() as f64,
            accent.blue() as f64,
            1.0,
        );
        let _ = cr.stroke();
        for [x, y] in points {
            cr.arc(x, y, 9.0, 0.0, std::f64::consts::TAU);
            cr.set_source_rgba(1.0, 1.0, 1.0, 1.0);
            let _ = cr.fill_preserve();
            cr.set_source_rgba(
                accent.red() as f64,
                accent.green() as f64,
                accent.blue() as f64,
                1.0,
            );
            cr.set_line_width(3.0);
            let _ = cr.stroke();
        }
    }
}
