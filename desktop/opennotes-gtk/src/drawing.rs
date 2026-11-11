//! A simple sketch pad, like the Android one: the drawing is stored as a PNG attachment on a
//! white "paper" background, so every client can display it without a vector format. The same
//! pad draws on an image (FORMAT.md, "Drawing on images"): the strokes are baked into a copy of
//! the image at its full size.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gtk::gdk_pixbuf::Pixbuf;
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

/// Renders the strokes (drawn on the image shown `scale` times its size) onto the upright
/// image at its full size: JPEG (quality 90) if `jpeg`, PNG otherwise. Returns the bytes.
fn render_on_image(image: &Pixbuf, scale: f64, strokes: &[Stroke], jpeg: bool) -> Option<Vec<u8>> {
    let (width, height) = (image.width(), image.height());
    let mut surface = cairo::ImageSurface::create(cairo::Format::ARgb32, width, height).ok()?;
    {
        let cr = cairo::Context::new(&surface).ok()?;
        cr.set_source_pixbuf(image, 0.0, 0.0);
        cr.paint().ok()?;
        cr.scale(1.0 / scale, 1.0 / scale);
        for stroke in strokes {
            draw_stroke(&cr, stroke);
        }
    }
    surface.flush();
    let stride = surface.stride() as usize;
    let data = surface.data().ok()?.to_vec();
    if !jpeg {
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
        return Some(texture.save_to_png_bytes().to_vec());
    }
    // A JPEG is opaque: the premultiplied channels are the colors.
    let mut rgb = Vec::with_capacity((width * height * 3) as usize);
    for row in data.chunks(stride).take(height as usize) {
        for px in row[..width as usize * 4].as_chunks::<4>().0 {
            let p = u32::from_ne_bytes(*px);
            rgb.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, p as u8]);
        }
    }
    Pixbuf::from_bytes(
        &glib::Bytes::from_owned(rgb),
        gtk::gdk_pixbuf::Colorspace::Rgb,
        false,
        8,
        width,
        height,
        width * 3,
    )
    .save_to_bufferv("jpeg", &[("quality", "90")])
    .ok()
}

/// Shows the sketch pad; `on_save` receives the PNG bytes and size.
pub fn open(
    parent: &impl IsA<gtk::Widget>,
    on_save: impl Fn(Vec<u8>, i32, i32) + 'static,
) -> adw::Dialog {
    open_pad(parent, None, Box::new(on_save))
}

/// Shows the sketch pad over `image` (upright, full size). `on_save` receives the image with
/// the drawing baked in (JPEG if `jpeg`, else PNG) and its size, which is the image's.
pub fn open_on_image(
    parent: &impl IsA<gtk::Widget>,
    image: Pixbuf,
    jpeg: bool,
    on_save: impl Fn(Vec<u8>, i32, i32) + 'static,
) -> adw::Dialog {
    open_pad(parent, Some((image, jpeg)), Box::new(on_save))
}

type OnSave = Box<dyn Fn(Vec<u8>, i32, i32)>;

fn open_pad(
    parent: &impl IsA<gtk::Widget>,
    background: Option<(Pixbuf, bool)>,
    on_save: OnSave,
) -> adw::Dialog {
    let state = Rc::new(RefCell::new(State {
        width: 1,
        ..Default::default()
    }));
    // The image fits the canvas; strokes are in canvas coordinates.
    let shown = background.as_ref().map(|(image, _)| {
        let (w, h) = (image.width() as f64, image.height() as f64);
        let scale = (CANVAS.0 as f64 / w).min(CANVAS.1 as f64 / h).min(1.0);
        let (sw, sh) = (
            ((w * scale).round() as i32).max(1),
            ((h * scale).round() as i32).max(1),
        );
        let preview = image
            .scale_simple(sw, sh, gtk::gdk_pixbuf::InterpType::Bilinear)
            .unwrap_or_else(|| image.clone());
        (preview, scale)
    });
    let (canvas_w, canvas_h) = shown
        .as_ref()
        .map_or(CANVAS, |(p, _)| (p.width(), p.height()));

    let area = gtk::DrawingArea::builder()
        .content_width(canvas_w)
        .content_height(canvas_h)
        .halign(gtk::Align::Center)
        .valign(gtk::Align::Center)
        .css_classes(["drawing-paper"])
        .build();
    area.set_cursor_from_name(Some("crosshair"));
    {
        let state = state.clone();
        let preview = shown.as_ref().map(|(p, _)| p.clone());
        area.set_draw_func(move |_, cr, _, _| {
            match &preview {
                Some(image) => cr.set_source_pixbuf(image, 0.0, 0.0),
                None => cr.set_source_rgb(1.0, 1.0, 1.0),
            }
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
        .title(if background.is_some() {
            "Draw on Image"
        } else {
            "Drawing"
        })
        .content_width(CANVAS.0 + 48)
        .content_height(CANVAS.1 + 160)
        .build();
    let header = adw::HeaderBar::new();
    let insert = gtk::Button::builder()
        .label(if background.is_some() {
            "_Save"
        } else {
            "_Insert"
        })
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
            let strokes = &state.borrow().strokes;
            match (&background, &shown) {
                // Nothing drawn: the image stays as it is.
                (Some(_), _) if strokes.is_empty() => {}
                (Some((image, jpeg)), Some((_, scale))) => {
                    if let Some(bytes) = render_on_image(image, *scale, strokes, *jpeg) {
                        on_save(bytes, image.width(), image.height());
                    }
                }
                _ => {
                    if let Some((png, w, h)) = render(strokes) {
                        on_save(png, w, h);
                    }
                }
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

/// A sample drawing (a red circle and a blue arrow) baked into `image`, for tests.
#[doc(hidden)]
pub fn test_render_on_image(image: &Pixbuf, jpeg: bool) -> Vec<u8> {
    let scale = (CANVAS.0 as f64 / image.width() as f64)
        .min(CANVAS.1 as f64 / image.height() as f64)
        .min(1.0);
    let circle = (0..=48)
        .map(|i| {
            let a = i as f64 / 48.0 * std::f64::consts::TAU;
            (300.0 + a.cos() * 120.0, 250.0 + a.sin() * 90.0)
        })
        .collect();
    let strokes = [
        Stroke {
            points: circle,
            color: INK_COLORS[2],
            width: 6.0,
        },
        Stroke {
            points: vec![
                (600.0, 480.0),
                (440.0, 320.0),
                (440.0, 380.0),
                (440.0, 320.0),
                (500.0, 320.0),
            ],
            color: INK_COLORS[1],
            width: 6.0,
        },
    ];
    render_on_image(image, scale, &strokes, jpeg).expect("rendered")
}
