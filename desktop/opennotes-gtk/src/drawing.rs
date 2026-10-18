//! A simple sketch pad, like the Android one: the drawing is stored as a PNG attachment on a
//! white "paper" background, so every client can display it without a vector format.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{cairo, gdk, glib};

/// Same ink colors and pen widths as the Android app.
const INK_COLORS: [(f64, f64, f64); 6] = [
    (
        0x1C as f64 / 255.0,
        0x1B as f64 / 255.0,
        0x1F as f64 / 255.0,
    ),
    (
        0x1E as f64 / 255.0,
        0x66 as f64 / 255.0,
        0xF5 as f64 / 255.0,
    ),
    (
        0xD2 as f64 / 255.0,
        0x0F as f64 / 255.0,
        0x39 as f64 / 255.0,
    ),
    (
        0x40 as f64 / 255.0,
        0xA0 as f64 / 255.0,
        0x2B as f64 / 255.0,
    ),
    (
        0xDF as f64 / 255.0,
        0x8E as f64 / 255.0,
        0x1D as f64 / 255.0,
    ),
    (
        0x88 as f64 / 255.0,
        0x39 as f64 / 255.0,
        0xEF as f64 / 255.0,
    ),
];
const WIDTHS: [(f64, &str); 3] = [(3.0, "Fine"), (6.0, "Pen"), (14.0, "Marker")];
const CANVAS: (i32, i32) = (900, 600);
/// Margin kept around the drawn content when cropping.
const MARGIN: f64 = 32.0;

#[derive(Clone)]
struct Stroke {
    points: Vec<(f64, f64)>,
    color: (f64, f64, f64),
    width: f64,
}

#[derive(Default)]
struct State {
    strokes: Vec<Stroke>,
    color: usize,
    width: usize,
}

fn draw_stroke(cr: &cairo::Context, stroke: &Stroke) {
    let Some(&(x0, y0)) = stroke.points.first() else {
        return;
    };
    cr.set_source_rgb(stroke.color.0, stroke.color.1, stroke.color.2);
    cr.set_line_width(stroke.width);
    cr.set_line_cap(cairo::LineCap::Round);
    cr.set_line_join(cairo::LineJoin::Round);
    cr.move_to(x0, y0);
    if stroke.points.len() == 1 {
        cr.line_to(x0 + 0.1, y0);
    }
    // Quadratic smoothing through midpoints (as on Android).
    let mut current = (x0, y0);
    for pair in stroke.points.windows(2) {
        let (prev, p) = (pair[0], pair[1]);
        let mid = ((prev.0 + p.0) / 2.0, (prev.1 + p.1) / 2.0);
        // Cairo has cubic curves only: convert the quadratic segment.
        let c1 = (
            current.0 + 2.0 / 3.0 * (prev.0 - current.0),
            current.1 + 2.0 / 3.0 * (prev.1 - current.1),
        );
        let c2 = (
            mid.0 + 2.0 / 3.0 * (prev.0 - mid.0),
            mid.1 + 2.0 / 3.0 * (prev.1 - mid.1),
        );
        cr.curve_to(c1.0, c1.1, c2.0, c2.1, mid.0, mid.1);
        current = mid;
    }
    if let Some(&(xl, yl)) = stroke.points.last() {
        cr.line_to(xl, yl);
    }
    let _ = cr.stroke();
}

/// Renders the strokes, cropped to the content plus a margin, as PNG bytes.
fn render(strokes: &[Stroke]) -> Option<(Vec<u8>, i32, i32)> {
    let points: Vec<(f64, f64)> = strokes
        .iter()
        .flat_map(|s| s.points.iter().copied())
        .collect();
    if points.is_empty() {
        return None;
    }
    let max_width = strokes.iter().map(|s| s.width).fold(0.0, f64::max);
    let min = |f: fn(&(f64, f64)) -> f64| points.iter().map(f).fold(f64::MAX, f64::min);
    let max = |f: fn(&(f64, f64)) -> f64| points.iter().map(f).fold(f64::MIN, f64::max);
    let left = (min(|p| p.0) - MARGIN - max_width).max(0.0);
    let top = (min(|p| p.1) - MARGIN - max_width).max(0.0);
    let right = (max(|p| p.0) + MARGIN + max_width).min(CANVAS.0 as f64);
    let bottom = (max(|p| p.1) + MARGIN + max_width).min(CANVAS.1 as f64);
    let (width, height) = (
        ((right - left) as i32).max(1),
        ((bottom - top) as i32).max(1),
    );

    let mut surface = cairo::ImageSurface::create(cairo::Format::ARgb32, width, height).ok()?;
    {
        let cr = cairo::Context::new(&surface).ok()?;
        cr.set_source_rgb(1.0, 1.0, 1.0);
        cr.paint().ok()?;
        cr.translate(-left, -top);
        for stroke in strokes {
            draw_stroke(&cr, stroke);
        }
    }
    surface.flush();
    let stride = surface.stride() as usize;
    let data = surface.data().ok()?.to_vec();
    // Cairo's ARGB32 is native endian, i.e. BGRA bytes on little endian machines.
    let format = if cfg!(target_endian = "little") {
        gdk::MemoryFormat::B8g8r8a8Premultiplied
    } else {
        gdk::MemoryFormat::A8r8g8b8Premultiplied
    };
    let texture = gdk::MemoryTexture::new(
        width,
        height,
        format,
        &glib::Bytes::from_owned(data),
        stride,
    );
    Some((texture.save_to_png_bytes().to_vec(), width, height))
}

/// Shows the sketch pad; `on_save` receives the PNG bytes and size.
pub fn open(
    parent: &impl IsA<gtk::Widget>,
    on_save: impl Fn(Vec<u8>, i32, i32) + 'static,
) -> adw::Dialog {
    let state = Rc::new(RefCell::new(State {
        width: 1,
        ..Default::default()
    }));

    let area = gtk::DrawingArea::builder()
        .content_width(CANVAS.0)
        .content_height(CANVAS.1)
        .halign(gtk::Align::Center)
        .valign(gtk::Align::Center)
        .css_classes(["drawing-paper"])
        .build();
    area.set_cursor_from_name(Some("crosshair"));
    {
        let state = state.clone();
        area.set_draw_func(move |_, cr, _, _| {
            cr.set_source_rgb(1.0, 1.0, 1.0);
            let _ = cr.paint();
            for stroke in &state.borrow().strokes {
                draw_stroke(cr, stroke);
            }
        });
    }
    let drag = gtk::GestureDrag::new();
    {
        let (state, area_ref) = (state.clone(), area.downgrade());
        drag.connect_drag_begin(move |_, x, y| {
            let mut s = state.borrow_mut();
            let (color, width) = (INK_COLORS[s.color], WIDTHS[s.width].0);
            s.strokes.push(Stroke {
                points: vec![(x, y)],
                color,
                width,
            });
            drop(s);
            if let Some(a) = area_ref.upgrade() {
                a.queue_draw();
            }
        });
    }
    {
        let (state, area_ref) = (state.clone(), area.downgrade());
        drag.connect_drag_update(move |gesture, dx, dy| {
            let Some((x, y)) = gesture.start_point() else {
                return;
            };
            if let Some(stroke) = state.borrow_mut().strokes.last_mut() {
                stroke.points.push((x + dx, y + dy));
            }
            if let Some(a) = area_ref.upgrade() {
                a.queue_draw();
            }
        });
    }
    area.add_controller(drag);

    let dialog = adw::Dialog::builder()
        .title("Drawing")
        .content_width(CANVAS.0 + 48)
        .content_height(CANVAS.1 + 160)
        .build();
    let header = adw::HeaderBar::new();
    let insert = gtk::Button::builder()
        .label("_Insert")
        .use_underline(true)
        .css_classes(["suggested-action"])
        .build();
    header.pack_end(&insert);
    let undo = gtk::Button::builder()
        .icon_name("edit-undo-symbolic")
        .tooltip_text("Undo Stroke")
        .build();
    let clear = gtk::Button::builder()
        .icon_name("user-trash-symbolic")
        .tooltip_text("Clear")
        .build();
    header.pack_start(&undo);
    header.pack_start(&clear);

    // Ink colors and pen widths.
    let tools = gtk::Box::builder()
        .spacing(6)
        .halign(gtk::Align::Center)
        .margin_top(6)
        .margin_bottom(6)
        .build();
    let mut first_color: Option<gtk::ToggleButton> = None;
    for (i, (r, g, b)) in INK_COLORS.iter().enumerate() {
        let swatch = gtk::DrawingArea::builder()
            .content_width(18)
            .content_height(18)
            .build();
        let (r, g, b) = (*r, *g, *b);
        swatch.set_draw_func(move |_, cr, w, h| {
            cr.arc(
                w as f64 / 2.0,
                h as f64 / 2.0,
                w.min(h) as f64 / 2.0,
                0.0,
                std::f64::consts::TAU,
            );
            cr.set_source_rgb(r, g, b);
            let _ = cr.fill();
        });
        let button = gtk::ToggleButton::builder()
            .child(&swatch)
            .css_classes(["flat", "circular"])
            .active(i == 0)
            .build();
        if let Some(first) = &first_color {
            button.set_group(Some(first));
        } else {
            first_color = Some(button.clone());
        }
        let state = state.clone();
        button.connect_toggled(move |b| {
            if b.is_active() {
                state.borrow_mut().color = i;
            }
        });
        tools.append(&button);
    }
    tools.append(&gtk::Separator::new(gtk::Orientation::Vertical));
    let mut first_width: Option<gtk::ToggleButton> = None;
    for (i, (_, label)) in WIDTHS.iter().enumerate() {
        let button = gtk::ToggleButton::builder()
            .label(*label)
            .css_classes(["flat"])
            .active(i == 1)
            .build();
        if let Some(first) = &first_width {
            button.set_group(Some(first));
        } else {
            first_width = Some(button.clone());
        }
        let state = state.clone();
        button.connect_toggled(move |b| {
            if b.is_active() {
                state.borrow_mut().width = i;
            }
        });
        tools.append(&button);
    }

    let view = adw::ToolbarView::new();
    view.add_top_bar(&header);
    view.set_content(Some(
        &gtk::ScrolledWindow::builder()
            .child(&area)
            .vexpand(true)
            .build(),
    ));
    view.add_bottom_bar(&tools);
    dialog.set_child(Some(&view));

    {
        let (state, area_ref) = (state.clone(), area.downgrade());
        undo.connect_clicked(move |_| {
            state.borrow_mut().strokes.pop();
            if let Some(a) = area_ref.upgrade() {
                a.queue_draw();
            }
        });
    }
    {
        let (state, area_ref) = (state.clone(), area.downgrade());
        clear.connect_clicked(move |_| {
            state.borrow_mut().strokes.clear();
            if let Some(a) = area_ref.upgrade() {
                a.queue_draw();
            }
        });
    }
    {
        let (state, dialog_ref) = (state.clone(), dialog.downgrade());
        insert.connect_clicked(move |_| {
            if let Some((png, w, h)) = render(&state.borrow().strokes) {
                on_save(png, w, h);
            }
            if let Some(d) = dialog_ref.upgrade() {
                d.close();
            }
        });
    }
    dialog.present(Some(parent));
    dialog
}

/// A rendered sample drawing (a red wave and a blue line), for tests.
#[doc(hidden)]
pub fn test_png() -> Vec<u8> {
    let wave = (0..60)
        .map(|i| {
            (
                100.0 + i as f64 * 8.0,
                200.0 + (i as f64 / 5.0).sin() * 40.0,
            )
        })
        .collect();
    let strokes = [
        Stroke {
            points: wave,
            color: INK_COLORS[2],
            width: 6.0,
        },
        Stroke {
            points: vec![(120.0, 300.0), (560.0, 320.0)],
            color: INK_COLORS[1],
            width: 14.0,
        },
    ];
    render(&strokes).expect("rendered").0
}
