//! The note editor: a `GtkTextView` where every buffer line is one block of the note document.
//!
//! - Each line starts with a named mark `blk:<id>` (the block id). The paragraph style, indent
//!   and checked state of the block live in a table keyed by that id, so they survive on empty
//!   lines. Text tags (`p:<style>`, `ind:<n>`, `checked`) only render them.
//! - Inline formatting are tags `m:<mark>` or `m:<mark>=<value>` (links, mentions, highlight
//!   colors), converted to spans with UTF-16 offsets when saving.
//! - Formulas (`math` spans) are a child anchor holding a [`FormulaView`] with the LaTeX source;
//!   they turn back into source text plus a `math` span when saving.
//! - List markers (checkbox, bullet, number) are widgets in a child anchor at the start of the
//!   line; non-text blocks (attachments, dividers, tables, unknown blocks) are a line holding a
//!   single child anchor and keep their original block so nothing is lost.
//!
//! After every user action the buffer is normalized so these invariants hold again.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gdk, gio, glib, pango};

use crate::formula::{self, FormulaResponse, FormulaView};
use crate::images::{ImageLoader, ImageSize};
use crate::note_view::NoteView;
use opennotes_app::opennotes_core::records::Attachment;
use opennotes_app::opennotes_core::structure::{
    LineDisplay, ListMove, line_display, list_item_move, list_numbers, match_markdown_shortcut,
    number_label,
};
use opennotes_app::opennotes_core::{
    AttachmentBlock, Block, BlockStyle, DividerBlock, MAX_INDENT, Mark, NoteDocument, RichText,
    Span, TableBlock, TableRow, TextBlock, new_id,
};

const OBJECT: char = '\u{FFFC}';

/// Most undo steps kept per note.
const MAX_HISTORY: usize = 200;

#[derive(Clone)]
struct Snapshot {
    document: NoteDocument,
    cursor: i32,
}

#[derive(Default)]
struct History {
    past: Vec<Snapshot>,
    future: Vec<Snapshot>,
    /// The document as last recorded.
    current: Option<Snapshot>,
    /// The timer that records the next snapshot once editing pauses.
    pending: Option<glib::SourceId>,
}
const ATOMIC: [Mark; 2] = [Mark::Link, Mark::Mention];

/// Marks with their values, e.g. a link with its URL.
type MarkSet = Vec<(Mark, Option<String>)>;

/// What the editor needs from the rest of the app.
pub trait EditorHost {
    /// The plain bytes, MIME type and file name of an attachment.
    fn attachment(&self, id: &str) -> Option<(Vec<u8>, String, String)>;
    /// The record of an attachment (cheap: nothing is decrypted).
    fn attachment_record(&self, id: &str) -> Option<Attachment>;
    /// The shared image decoder and cache.
    fn images(&self) -> Option<Rc<ImageLoader>>;
    /// A note link (`opennotes://note/<id>`) or web link was activated.
    fn open_link(&self, url: &str);
    /// A (non-image) attachment card was clicked.
    fn open_attachment(&self, id: &str);
    /// Whether the attachment's bytes are on this device (with sync, files other than images
    /// are downloaded on demand).
    fn attachment_on_device(&self, _id: &str) -> bool {
        true
    }
    /// An image was clicked (or "Crop…" chosen): show `images[index]` full screen, optionally
    /// in crop mode; the viewer moves between all `images` of the note. A crop comes back
    /// through the image's callback as the new block.
    fn show_images(&self, images: Vec<ImageEntry>, index: usize, start_cropping: bool);
    /// "Draw on Image…" was chosen: the image with the drawing comes back through the entry's
    /// callback as the new block.
    fn draw_on_image(&self, image: ImageEntry);
}

#[derive(Clone)]
enum AnchorKind {
    /// List marker at the start of a text line.
    Marker(BlockStyle, gtk::Widget),
    /// A whole non-text block.
    Block(Block),
    /// An inline formula; the widget holds its source.
    Formula(FormulaView),
}

/// An image block for the viewer and the callback that takes it back changed (cropped).
pub type ImageEntry = (AttachmentBlock, Box<dyn Fn(AttachmentBlock)>);

/// An image block's picture; `natural` is the size of the upright image it shows.
struct NoteImage {
    anchor: gtk::TextChildAnchor,
    picture: gtk::Picture,
    natural: Cell<(i32, i32)>,
}

/// Paragraph level properties of a block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct LineMeta {
    style: BlockStyle,
    indent: i32,
    checked: bool,
    collapsed: bool,
}

impl LineMeta {
    fn body() -> LineMeta {
        LineMeta {
            style: BlockStyle::Body,
            indent: 0,
            checked: false,
            collapsed: false,
        }
    }

    fn with_style(style: BlockStyle, indent: i32) -> LineMeta {
        let indent = if style.is_list() || style == BlockStyle::Quote {
            indent.clamp(0, MAX_INDENT)
        } else {
            0
        };
        LineMeta {
            style,
            indent,
            checked: false,
            collapsed: false,
        }
    }
}

pub struct Editor {
    pub view: gtk::TextView,
    /// The editor with the note's dates above it, revealed by scrolling up at the top.
    pub widget: gtk::Box,
    scroller: gtk::ScrolledWindow,
    dates: gtk::Label,
    dates_revealer: gtk::Revealer,
    buffer: gtk::TextBuffer,
    anchors: RefCell<Vec<(gtk::TextChildAnchor, AnchorKind)>>,
    meta: RefCell<HashMap<String, LineMeta>>,
    version: Cell<i32>,
    busy: Cell<bool>,
    loading: Cell<bool>,
    inserting: Cell<bool>,
    pending_insert: RefCell<Option<(gtk::TextMark, i32, String, bool)>>,
    pending_unlist: RefCell<Option<gtk::TextMark>>,
    /// Marks toggled with an empty selection, used for the next typed text.
    pending_marks: RefCell<Option<MarkSet>>,
    on_change: RefCell<Option<Box<dyn Fn()>>>,
    on_state: RefCell<Option<Box<dyn Fn()>>>,
    /// Undo history of whole documents: GTK's text undo can't bring back embedded widgets
    /// (images, formulas, tables), so it stays off.
    history: RefCell<History>,
    /// The undo and redo buttons (`bind_undo_buttons`).
    undo_buttons: RefCell<Option<(gtk::Widget, gtk::Widget)>>,
    this: RefCell<std::rc::Weak<Editor>>,
    /// Images in the note with their pixel size, resized when the view width changes.
    images: RefCell<Vec<Rc<NoteImage>>>,
    /// Dividers in the note, kept as wide as the text column.
    dividers: RefCell<Vec<gtk::Separator>>,
    /// The widget of each table anchor (GTK only reports anchor widgets after layout).
    tables: RefCell<Vec<(gtk::TextChildAnchor, gtk::Box)>>,
    /// `rise:<px>` tags that lower formulas by their descent (text views put the bottom of
    /// embedded widgets on the baseline and ignore widget baselines).
    rise_tags: RefCell<HashMap<i32, gtk::TextTag>>,
    /// Text size factor (1.0, 1.25, 1.5); indents and list markers scale with it.
    zoom: Cell<f64>,
    /// Checking an item moves it to the end of its checklist (synced setting).
    sort_checked: Cell<bool>,
    /// The note's own choice (`sortChecked` of the document); `None` follows the setting.
    note_sort_checked: Cell<Option<bool>>,
    /// "Cleanup links": pasted addresses lose their tracking parameters (synced setting).
    clean_links: Cell<bool>,
    /// Find in note: the hits as character offsets and the current one.
    find: RefCell<(Vec<(i32, i32)>, usize)>,
    host: Rc<dyn EditorHost>,
    /// The slash menu (core `slash`) and the line it was dismissed on with Escape.
    slash: crate::slash_menu::SlashMenu,
    slash_dismissed: RefCell<Option<(i32, String)>>,
}

/// Horizontal geometry of the note text in pixels at zoom 1. A tag's left margin replaces the
/// view's (the page margin), it does not add to it.
const PAGE_MARGIN: f64 = 24.0;
const INDENT_STEP: f64 = 28.0;
/// Width reserved for a list marker; wrapped lines of list items start after it.
/// About 1.25 em, the proportions of the Android editor.
const MARKER_WIDTH: f64 = 22.0;

/// Code blocks: space between the box and the text inside it, and around the box.
const CODE_PADDING: i32 = 10;
const CODE_GAP: i32 = 4;
/// Space above and below a formula on its own line.
const FORMULA_LINE_GAP: i32 = 10;

/// Background of code (marks and code blocks), readable on light and dark backgrounds.
fn code_background() -> gdk::RGBA {
    gdk::RGBA::new(0.5, 0.5, 0.5, 0.18)
}

/// Zoom levels of the note text.
pub const ZOOM_LEVELS: [f64; 4] = [1.0, 1.25, 1.5, 1.75];
/// The standard text size ("Normal").
pub const DEFAULT_ZOOM: f64 = 1.25;

fn find_colors() -> (gdk::RGBA, gdk::RGBA, gdk::RGBA) {
    let dark = adw::StyleManager::default().is_dark();
    let parse = |hex: &str| gdk::RGBA::parse(hex).unwrap_or(gdk::RGBA::BLUE);
    (
        parse(crate::palette::primary_container(dark)),
        parse(crate::palette::primary(dark)),
        parse(crate::palette::on_primary(dark)),
    )
}

fn style_tag_name(style: BlockStyle) -> String {
    format!("p:{}", style.wire_name())
}

fn mark_tag_name(mark: Mark, value: Option<&str>) -> String {
    match value {
        Some(v) => format!("m:{}={}", mark.wire_name(), v),
        None => format!("m:{}", mark.wire_name()),
    }
}

fn parse_mark_tag(name: &str) -> Option<(Mark, Option<String>)> {
    let rest = name.strip_prefix("m:")?;
    let (wire, value) = match rest.split_once('=') {
        Some((w, v)) => (w, Some(v.to_owned())),
        None => (rest, None),
    };
    Some((Mark::from_wire_name(wire)?, value))
}

/// Links and mentions use the palette's primary color of the current light/dark scheme.
fn link_color() -> gdk::RGBA {
    let dark = adw::StyleManager::default().is_dark();
    gdk::RGBA::parse(crate::palette::primary(dark)).unwrap_or(gdk::RGBA::BLUE)
}

/// Markers that look the same can be kept when a list changes between kinds.
fn marker_class(style: BlockStyle) -> u8 {
    match style {
        BlockStyle::Checklist => 0,
        BlockStyle::Bullet => 1,
        BlockStyle::Dashed => 2,
        BlockStyle::Numbered => 3,
        _ => 4,
    }
}

impl Editor {
    pub fn new(host: Rc<dyn EditorHost>) -> Rc<Editor> {
        let buffer = gtk::TextBuffer::new(None);
        let note_view = NoteView::new(&buffer);
        let view: gtk::TextView = note_view.clone().upcast();
        view.set_wrap_mode(gtk::WrapMode::WordChar);
        view.set_left_margin(PAGE_MARGIN as i32);
        view.set_right_margin(PAGE_MARGIN as i32);
        view.set_top_margin(18);
        view.set_bottom_margin(48);
        view.set_pixels_below_lines(4);
        view.set_hexpand(true);
        view.set_vexpand(true);
        view.add_css_class("note-editor");
        let clamp = adw::ClampScrollable::builder()
            .maximum_size(820)
            .tightening_threshold(600)
            .child(&view)
            .build();
        // External (not Never): wide embedded widgets must not set a minimum window width; images
        // follow the available width instead (see `image_width`).
        let scroller = gtk::ScrolledWindow::builder()
            .child(&clamp)
            .hscrollbar_policy(gtk::PolicyType::External)
            .vexpand(true)
            .build();
        let dates = gtk::Label::builder()
            .css_classes(["dim-label", "note-dates", "numeric"])
            .margin_top(10)
            .margin_bottom(2)
            .build();
        let widget = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .build();
        let dates_revealer = gtk::Revealer::builder()
            .child(&dates)
            .transition_type(gtk::RevealerTransitionType::SlideDown)
            .build();
        widget.append(&dates_revealer);
        widget.append(&scroller);

        let editor = Rc::new(Editor {
            view,
            widget,
            scroller,
            dates,
            dates_revealer,
            buffer,
            anchors: RefCell::new(Vec::new()),
            meta: RefCell::new(HashMap::new()),
            version: Cell::new(1),
            busy: Cell::new(false),
            loading: Cell::new(false),
            inserting: Cell::new(false),
            pending_insert: RefCell::new(None),
            pending_unlist: RefCell::new(None),
            pending_marks: RefCell::new(None),
            on_change: RefCell::new(None),
            on_state: RefCell::new(None),
            tables: RefCell::new(Vec::new()),
            rise_tags: RefCell::new(HashMap::new()),
            history: RefCell::new(History::default()),
            undo_buttons: RefCell::new(None),
            this: RefCell::new(std::rc::Weak::new()),
            images: RefCell::new(Vec::new()),
            dividers: RefCell::new(Vec::new()),
            zoom: Cell::new(1.0),
            sort_checked: Cell::new(false),
            note_sort_checked: Cell::new(None),
            clean_links: Cell::new(true),
            find: RefCell::new((Vec::new(), 0)),
            host,
            slash: crate::slash_menu::SlashMenu::new(&note_view),
            slash_dismissed: RefCell::new(None),
        });
        *editor.this.borrow_mut() = Rc::downgrade(&editor);
        editor.buffer.set_enable_undo(false);
        editor.create_tags();
        editor.connect_signals();
        let this = Rc::downgrade(&editor);
        note_view.set_below_text(move |_, snapshot| {
            if let Some(this) = this.upgrade() {
                this.snapshot_code_blocks(snapshot);
            }
        });
        // Keep images within the view when it gets narrower or wider.
        let this = Rc::downgrade(&editor);
        editor
            .scroller
            .hadjustment()
            .connect_page_size_notify(move |_| {
                if let Some(this) = this.upgrade() {
                    for image in this.images.borrow().iter() {
                        this.size_image(image);
                    }
                    // The view gets its new width in the coming layout pass.
                    let this = Rc::downgrade(&this);
                    glib::idle_add_local_once(move || {
                        if let Some(this) = this.upgrade() {
                            this.size_dividers();
                        }
                    });
                }
            });
        // Recolor links when switching between light and dark or to another color theme.
        let buffer = editor.buffer.clone();
        crate::palette::connect_changed(move || {
            let (hit, current, on_current) = find_colors();
            if let Some(tag) = buffer.tag_table().lookup("find") {
                tag.set_background_rgba(Some(&hit));
                tag.set_underline_rgba(Some(&current));
            }
            if let Some(tag) = buffer.tag_table().lookup("find-current") {
                tag.set_background_rgba(Some(&current));
                tag.set_foreground_rgba(Some(&on_current));
            }
            buffer.tag_table().foreach(|tag| {
                if tag.name().is_some_and(|n| {
                    n.starts_with("m:link") || n.starts_with("m:mention") || n == "autolink"
                }) {
                    tag.set_foreground_rgba(Some(&link_color()));
                }
            });
        });
        editor
    }

    pub fn connect_changed(&self, f: impl Fn() + 'static) {
        *self.on_change.borrow_mut() = Some(Box::new(f));
    }

    pub fn is_editable(&self) -> bool {
        self.view.is_editable()
    }

    pub fn set_editable(&self, editable: bool) {
        self.view.set_editable(editable);
        for (_, kind) in self.anchors.borrow().iter() {
            match kind {
                AnchorKind::Marker(_, w) => w.set_sensitive(editable),
                // Read-only formulas stay visible but can't be clicked to edit.
                AnchorKind::Formula(view) => {
                    view.set_cursor_from_name(editable.then_some("pointer"))
                }
                AnchorKind::Block(_) => {}
            }
        }
        for (_, table) in self.tables.borrow().iter() {
            table.set_sensitive(editable);
        }
    }

    pub fn undo(self: &Rc<Self>) {
        if !self.view.is_editable() {
            return;
        }
        self.record();
        let snapshot = {
            let mut h = self.history.borrow_mut();
            let Some(previous) = h.past.pop() else { return };
            if let Some(current) = h.current.replace(previous.clone()) {
                h.future.push(current);
            }
            previous
        };
        self.restore(&snapshot);
    }

    pub fn redo(self: &Rc<Self>) {
        if !self.view.is_editable() {
            return;
        }
        self.record();
        let snapshot = {
            let mut h = self.history.borrow_mut();
            let Some(next) = h.future.pop() else { return };
            if let Some(current) = h.current.replace(next.clone()) {
                h.past.push(current);
            }
            next
        };
        self.restore(&snapshot);
    }

    /// Shows a snapshot from the history and reports it as a change (the window saves it).
    fn restore(self: &Rc<Self>, snapshot: &Snapshot) {
        let scroll = self.scroller.vadjustment().value();
        self.load(&snapshot.document);
        self.set_cursor_offset(snapshot.cursor);
        let adjustment = self.scroller.vadjustment();
        glib::idle_add_local_once(move || adjustment.set_value(scroll));
        self.update_undo_buttons();
        if let Some(f) = self.on_change.borrow().as_ref() {
            f();
        }
        self.notify_state();
    }

    /// Takes the document into the history if it changed since the last snapshot (after a
    /// pause in editing, and before undo/redo).
    fn record(&self) {
        if let Some(source) = self.history.borrow_mut().pending.take() {
            source.remove();
        }
        let document = self.document();
        let mut h = self.history.borrow_mut();
        if h.current.as_ref().is_some_and(|c| c.document == document) {
            return;
        }
        let snapshot = Snapshot {
            document,
            cursor: self.cursor_offset(),
        };
        if let Some(current) = h.current.replace(snapshot) {
            h.past.push(current);
            if h.past.len() > MAX_HISTORY {
                h.past.remove(0);
            }
        }
        h.future.clear();
        drop(h);
        self.update_undo_buttons();
    }

    /// A change happened: record it once editing pauses (like Android's 800 ms).
    fn schedule_record(&self) {
        let this = self.this.borrow().clone();
        let source =
            glib::timeout_add_local_once(std::time::Duration::from_millis(800), move || {
                if let Some(this) = this.upgrade() {
                    this.history.borrow_mut().pending = None;
                    this.record();
                }
            });
        if let Some(old) = self.history.borrow_mut().pending.replace(source) {
            old.remove();
        }
        self.update_undo_buttons();
    }

    /// Keeps the sensitivity of the undo/redo buttons in step with the history.
    pub fn bind_undo_buttons(&self, undo: &impl IsA<gtk::Widget>, redo: &impl IsA<gtk::Widget>) {
        *self.undo_buttons.borrow_mut() = Some((undo.clone().upcast(), redo.clone().upcast()));
        self.update_undo_buttons();
    }

    fn update_undo_buttons(&self) {
        let (can_undo, can_redo) = {
            let h = self.history.borrow();
            (
                !h.past.is_empty() || h.pending.is_some(),
                !h.future.is_empty(),
            )
        };
        if let Some((undo, redo)) = self.undo_buttons.borrow().as_ref() {
            undo.set_sensitive(can_undo);
            redo.set_sensitive(can_redo);
        }
    }

    /// Called when the paragraph style or the marks at the cursor may have changed.
    pub fn connect_state_changed(&self, f: impl Fn() + 'static) {
        *self.on_state.borrow_mut() = Some(Box::new(f));
    }

    fn notify_state(&self) {
        if let Some(f) = self.on_state.borrow().as_ref() {
            f();
        }
        self.update_slash_menu();
    }

    // region Slash menu

    /// Shows the slash menu while the cursor is at the end of a line that is `/` plus a query
    /// (core `slash::slash_query`), filtered by it; hides it otherwise.
    fn update_slash_menu(&self) {
        let Some((line, text, cursor)) = self.slash_line() else {
            *self.slash_dismissed.borrow_mut() = None;
            return self.slash.hide();
        };
        if self.slash_dismissed.borrow().as_ref() == Some(&(line, text.clone())) {
            return self.slash.hide();
        }
        let Some(query) = opennotes_app::opennotes_core::slash::slash_query(&text) else {
            return self.slash.hide();
        };
        let commands = opennotes_app::opennotes_core::slash::slash_commands(query);
        let location = self.view.iter_location(&cursor);
        let (x, y) = self.view.buffer_to_window_coords(
            gtk::TextWindowType::Widget,
            location.x(),
            location.y(),
        );
        self.slash
            .show(commands, gdk::Rectangle::new(x, y, 1, location.height()));
    }

    /// The cursor's line (number, text without list markers) and the cursor, when the cursor
    /// is at its end, nothing is selected and the note can be edited.
    fn slash_line(&self) -> Option<(i32, String, gtk::TextIter)> {
        if !self.view.is_editable() || self.buffer.has_selection() || !self.view.has_focus() {
            return None;
        }
        let cursor = self.buffer.iter_at_mark(&self.buffer.get_insert());
        if !cursor.ends_line() {
            return None;
        }
        let start = self.buffer.iter_at_line(cursor.line())?;
        // `text` leaves out embedded widgets (list markers, checkboxes).
        let text = self.buffer.text(&start, &cursor, false).to_string();
        text.starts_with('/')
            .then_some((cursor.line(), text, cursor))
    }

    /// Keys while the menu shows: Up/Down choose, Enter/Tab apply, Escape closes it for this
    /// line. `true` when the key was used.
    fn slash_key(self: &Rc<Self>, key: gdk::Key) -> bool {
        if !self.slash.is_visible() {
            return false;
        }
        match key {
            gdk::Key::Up => self.slash.step(-1),
            gdk::Key::Down => self.slash.step(1),
            gdk::Key::Return | gdk::Key::KP_Enter | gdk::Key::Tab => {
                if let Some(command) = self.slash.selected() {
                    self.apply_slash(command);
                }
            }
            gdk::Key::Escape => {
                *self.slash_dismissed.borrow_mut() = self.slash_line().map(|(l, t, _)| (l, t));
                self.slash.hide();
            }
            _ => return false,
        }
        true
    }

    /// Removes the typed `/query` and applies the command: a style for the line, or an insert
    /// (the divider here, the rest through the window's actions).
    fn apply_slash(self: &Rc<Self>, command: &opennotes_app::opennotes_core::slash::SlashCommand) {
        use opennotes_app::opennotes_core::slash::SlashAction;
        self.slash.hide();
        if let Some((line, _, cursor)) = self.slash_line().or_else(|| {
            // A click on the menu: the cursor is still on the line.
            let cursor = self.buffer.iter_at_mark(&self.buffer.get_insert());
            let start = self.buffer.iter_at_line(cursor.line())?;
            let text = self.buffer.text(&start, &cursor, false).to_string();
            text.starts_with('/')
                .then_some((cursor.line(), text, cursor))
        }) {
            // From the first character after any marker to the cursor.
            let mut start = self.buffer.iter_at_line(line).unwrap();
            while start.child_anchor().is_some() && start < cursor {
                start.forward_char();
            }
            let mut end = cursor;
            self.buffer.begin_user_action();
            self.buffer.delete(&mut start, &mut end);
            self.buffer.end_user_action();
        }
        self.view.grab_focus();
        match command.action {
            SlashAction::Style(style) => self.set_style(style),
            SlashAction::Insert => {
                let action = match command.id {
                    "divider" => {
                        return self
                            .insert_block(Block::Divider(DividerBlock { id: String::new() }));
                    }
                    "table" => "win.insert-table",
                    "image" => "win.insert-image",
                    "file" => "win.insert-file",
                    "drawing" => "win.draw",
                    "formula" => "win.formula",
                    "link" => "win.link",
                    _ => return,
                };
                let _ = self.view.activate_action(action, None);
            }
        }
    }

    // endregion

    /// The paragraph style at the cursor.
    pub fn current_style(&self) -> BlockStyle {
        self.line_meta(self.cursor_line()).style
    }

    /// Marks that apply at the cursor (pending toggles, or the whole selection, or the character
    /// before the cursor).
    pub fn active_marks(&self) -> Vec<Mark> {
        if let Some(pending) = self.pending_marks.borrow().as_ref() {
            return pending.iter().map(|(m, _)| *m).collect();
        }
        let marks = match self.buffer.selection_bounds() {
            Some((s, _)) => Self::marks_of(&s.tags()),
            None => {
                let mut before = self.buffer.iter_at_mark(&self.buffer.get_insert());
                if before.starts_line() || !before.backward_char() {
                    Vec::new()
                } else {
                    Self::marks_of(&before.tags())
                }
            }
        };
        marks.into_iter().map(|(m, _)| m).collect()
    }

    pub fn grab_focus(&self) {
        self.view.grab_focus();
    }

    /// Cursor position as a character offset (kept across reloads after sync).
    pub fn cursor_offset(&self) -> i32 {
        self.buffer.iter_at_mark(&self.buffer.get_insert()).offset()
    }

    pub fn set_cursor_offset(&self, offset: i32) {
        let iter = self.buffer.iter_at_offset(offset);
        self.buffer.place_cursor(&iter);
    }

    /// Gives an image its size request: its block's `width` share of the text column, or its
    /// natural size up to `image_width`.
    fn size_image(&self, image: &NoteImage) {
        let (width, height) = image.natural.get();
        let (width, height) = (width.max(1) as f64, height.max(1) as f64);
        let shown = match self
            .attachment_block(&image.anchor)
            .and_then(|a| a.display_width())
        {
            Some(percent) => self.text_width() as f64 * percent as f64 / 100.0,
            None => width.min(self.image_width() as f64),
        };
        image
            .picture
            .set_size_request(shown as i32, (height * shown / width) as i32);
    }

    /// Width of the text column (images at 100 % fill it).
    fn text_width(&self) -> i32 {
        let page = self.scroller.hadjustment().page_size() as i32;
        let available = if page > 0 { page.min(820) - 64 } else { 520 };
        available.max(80)
    }

    /// Width between the view's margins, the full width of the text (`text_width` before the
    /// view has a size).
    fn column_width(&self) -> i32 {
        let view = self.view.width();
        if view > 0 {
            // A pixel of slack on each side so the line doesn't wrap.
            (view - self.view.left_margin() - self.view.right_margin() - 2).max(80)
        } else {
            self.text_width()
        }
    }

    /// Gives every divider still in the note the width of the text column.
    fn size_dividers(&self) {
        let width = self.column_width();
        let mut dividers = self.dividers.borrow_mut();
        dividers.retain(|d| d.parent().is_some());
        for divider in dividers.iter() {
            divider.set_size_request(width, -1);
        }
    }

    /// Width available for images at their natural size: at most 520 px and never wider than
    /// the text area.
    fn image_width(&self) -> i32 {
        self.text_width().min(520)
    }

    /// Sets "Modified … | Created …", shown above the note when scrolling up at its top.
    pub fn set_dates(&self, modified_ms: i64, created_ms: i64) {
        let format = |ms: i64| {
            glib::DateTime::from_unix_local(ms / 1000)
                .ok()
                .and_then(|d| d.format("%x, %H:%M").ok())
                .map(|s| s.to_string())
                .unwrap_or_default()
        };
        self.dates.set_text(&format!(
            "Modified {} | Created {}",
            format(modified_ms),
            format(created_ms)
        ));
    }

    /// Hides the dates (when another note is opened).
    pub fn hide_dates(&self) {
        self.dates_revealer.set_reveal_child(false);
    }

    // region Find in note

    /// Highlights every occurrence of `query` (case-insensitive) and makes the first one at or
    /// after the cursor current. Returns (current index, count); index is 0-based.
    pub fn find(&self, query: &str) -> (usize, usize) {
        self.clear_find_tags();
        let mut hits = Vec::new();
        if !query.is_empty() {
            let mut from = self.buffer.start_iter();
            let flags = gtk::TextSearchFlags::CASE_INSENSITIVE | gtk::TextSearchFlags::TEXT_ONLY;
            while let Some((s, e)) = from.forward_search(query, flags, None) {
                hits.push((s.offset(), e.offset()));
                from = e;
            }
            // Several words that don't occur together (a query from the notes search): every
            // word that starts with one of them, as the notes search matches.
            if hits.is_empty()
                && opennotes_app::opennotes_core::search::query_terms(query).len() > 1
            {
                hits = self.term_hits(query);
            }
        }
        let cursor = self.cursor_offset();
        let current = hits.iter().position(|(s, _)| *s >= cursor).unwrap_or(0);
        *self.find.borrow_mut() = (hits, current);
        self.show_find(false)
    }

    /// Character offsets of the words matching a term of `query` (core `search::match_ranges`).
    fn term_hits(&self, query: &str) -> Vec<(i32, i32)> {
        let (s, e) = self.buffer.bounds();
        // With the anchors' U+FFFC, so character positions are buffer offsets.
        let text = self.buffer.slice(&s, &e, true);
        let ranges = opennotes_app::opennotes_core::search::match_ranges(&text, query);
        let mut hits = Vec::with_capacity(ranges.len());
        let (mut byte, mut chars) = (0, 0i32);
        for r in ranges {
            chars += text[byte..r.start].chars().count() as i32;
            let start = chars;
            chars += text[r.start..r.end].chars().count() as i32;
            byte = r.end;
            hits.push((start, chars));
        }
        hits
    }

    /// Scrolls the current hit to the upper third of the view (after opening a note from the
    /// notes search; GTK scrolls to a mark once the new text is laid out).
    pub fn reveal_find(&self) {
        let (hits, current) = self.find.borrow().clone();
        let Some((s, _)) = hits.get(current) else {
            return;
        };
        let iter = self.buffer.iter_at_offset(*s);
        let mark = self.buffer.create_mark(None, &iter, true);
        self.view.scroll_to_mark(&mark, 0.0, true, 0.0, 0.3);
        let buffer = self.buffer.clone();
        glib::timeout_add_local_once(std::time::Duration::from_millis(500), move || {
            if !mark.is_deleted() {
                buffer.delete_mark(&mark);
            }
        });
    }

    /// The current hit and the number of hits of the last search.
    pub fn find_position(&self) -> (usize, usize) {
        let find = self.find.borrow();
        (find.1, find.0.len())
    }

    /// Goes to the first (`last` false) or last hit of the last search.
    pub fn find_go(&self, last: bool) -> (usize, usize) {
        {
            let mut find = self.find.borrow_mut();
            if find.0.is_empty() {
                return (0, 0);
            }
            find.1 = if last { find.0.len() - 1 } else { 0 };
        }
        self.show_find(true)
    }

    /// Moves to the next (`delta` 1) or previous (-1) hit.
    pub fn find_step(&self, delta: i32) -> (usize, usize) {
        {
            let mut find = self.find.borrow_mut();
            let count = find.0.len() as i32;
            if count == 0 {
                return (0, 0);
            }
            find.1 = (find.1 as i32 + delta).rem_euclid(count) as usize;
        }
        self.show_find(true)
    }

    pub fn end_find(&self) {
        self.clear_find_tags();
        *self.find.borrow_mut() = (Vec::new(), 0);
    }

    fn clear_find_tags(&self) {
        let (s, e) = self.buffer.bounds();
        self.buffer.remove_tag(&self.tag("find"), &s, &e);
        self.buffer.remove_tag(&self.tag("find-current"), &s, &e);
    }

    fn show_find(&self, select: bool) -> (usize, usize) {
        self.clear_find_tags();
        let (hits, current) = self.find.borrow().clone();
        // Above inline formatting such as highlights.
        let top = self.buffer.tag_table().size() - 1;
        self.tag("find").set_priority(top - 1);
        self.tag("find-current").set_priority(top);
        for (i, (s, e)) in hits.iter().enumerate() {
            let (s, e) = (
                self.buffer.iter_at_offset(*s),
                self.buffer.iter_at_offset(*e),
            );
            let tag = if i == current { "find-current" } else { "find" };
            self.buffer.apply_tag(&self.tag(tag), &s, &e);
        }
        if let Some((s, e)) = hits.get(current) {
            let mut start = self.buffer.iter_at_offset(*s);
            if select {
                self.buffer
                    .select_range(&start, &self.buffer.iter_at_offset(*e));
            }
            self.view.scroll_to_iter(&mut start, 0.15, false, 0.0, 0.0);
        }
        (current, hits.len())
    }

    // endregion

    // region Tags

    fn create_tags(&self) {
        let table = self.buffer.tag_table();
        let dim = gdk::RGBA::new(0.5, 0.5, 0.5, 1.0);
        let tags = [
            gtk::TextTag::builder()
                .name("p:title")
                .scale(1.7)
                .weight(800)
                .pixels_below_lines(8)
                .build(),
            gtk::TextTag::builder()
                .name("p:heading")
                .scale(1.35)
                .weight(700)
                .pixels_above_lines(10)
                .build(),
            gtk::TextTag::builder()
                .name("p:subheading")
                .scale(1.12)
                .weight(700)
                .pixels_above_lines(6)
                .build(),
            gtk::TextTag::builder().name("p:body").build(),
            gtk::TextTag::builder()
                .name("p:monospaced")
                .family("monospace")
                .build(),
            gtk::TextTag::builder()
                .name("p:quote")
                .style(pango::Style::Italic)
                .foreground_rgba(&dim)
                .left_margin(40)
                .build(),
            gtk::TextTag::builder().name("p:bullet").build(),
            gtk::TextTag::builder().name("p:dashed").build(),
            gtk::TextTag::builder().name("p:numbered").build(),
            gtk::TextTag::builder().name("p:checklist").build(),
            gtk::TextTag::builder()
                .name("checked")
                .foreground_rgba(&dim)
                .strikethrough(true)
                .build(),
        ];
        for tag in tags {
            table.add(&tag);
        }
        for n in 1..=MAX_INDENT {
            table.add(&gtk::TextTag::builder().name(format!("ind:{n}")).build());
        }
        // List items: the marker hangs left of the text, so wrapped lines align with the text.
        for n in 0..=MAX_INDENT {
            table.add(&gtk::TextTag::builder().name(format!("hang:{n}")).build());
        }
        self.update_geometry();
        let (hit, current, on_current) = find_colors();
        // Web addresses typed as plain text (spec/FORMAT.md, "Links in text"): display only.
        table.add(
            &gtk::TextTag::builder()
                .name("autolink")
                .foreground_rgba(&link_color())
                .underline(pango::Underline::Single)
                .build(),
        );
        table.add(
            &gtk::TextTag::builder()
                .name("find")
                .background_rgba(&hit)
                .underline(pango::Underline::Single)
                .underline_rgba(&current)
                .build(),
        );
        table.add(
            &gtk::TextTag::builder()
                .name("find-current")
                .background_rgba(&current)
                .foreground_rgba(&on_current)
                .weight(700)
                .build(),
        );
        // Code and formula lines (FORMAT.md, "Code lines and formula lines"); the boxes of code
        // blocks are drawn by `snapshot_code_blocks`.
        let tags = [
            gtk::TextTag::builder()
                .name("code-block")
                .left_margin(PAGE_MARGIN as i32 + CODE_PADDING)
                .right_margin(PAGE_MARGIN as i32 + CODE_PADDING)
                // Hides the background of code marks: the box is drawn below. Not alpha 0:
                // Pango reads a background alpha of 0 as opaque.
                .background_rgba(&gdk::RGBA::new(0.0, 0.0, 0.0, 0.001))
                .build(),
            gtk::TextTag::builder()
                .name("code-first")
                .pixels_above_lines(CODE_GAP + CODE_PADDING)
                .build(),
            gtk::TextTag::builder()
                .name("code-last")
                .pixels_below_lines(CODE_GAP + CODE_PADDING)
                .build(),
            gtk::TextTag::builder()
                .name("formula-line")
                .justification(gtk::Justification::Center)
                .pixels_above_lines(FORMULA_LINE_GAP)
                .pixels_below_lines(FORMULA_LINE_GAP)
                .build(),
        ];
        for tag in tags {
            table.add(&tag);
        }
        self.raise_display_tags();
    }

    /// Margins of the indent and list tags for the current zoom.
    fn update_geometry(&self) {
        let zoom = self.zoom.get();
        let px = |v: f64| v.round() as i32;
        for n in 1..=MAX_INDENT {
            self.tag(&format!("ind:{n}"))
                .set_left_margin(px(PAGE_MARGIN + INDENT_STEP * zoom * n as f64));
        }
        for n in 0..=MAX_INDENT {
            let tag = self.tag(&format!("hang:{n}"));
            // A negative indent is a hanging indent: the first line (the marker) starts at the
            // margin, wrapped lines start after the marker.
            tag.set_left_margin(px(PAGE_MARGIN + INDENT_STEP * n as f64 * zoom));
            tag.set_indent(-px(MARKER_WIDTH * zoom));
        }
    }

    pub fn set_sort_checked_items(&self, sort: bool) {
        self.sort_checked.set(sort);
    }

    pub fn set_clean_links(&self, clean: bool) {
        self.clean_links.set(clean);
    }

    /// The open note's own "sort checked items" choice; `None` follows the setting.
    pub fn note_sort_checked(&self) -> Option<bool> {
        self.note_sort_checked.get()
    }

    /// Changes the open note's choice (saved with the note); turning sorting on sorts its
    /// checklists right away.
    pub fn set_note_sort_checked(self: &Rc<Self>, sort: Option<bool>) {
        if self.note_sort_checked.get() == sort {
            return;
        }
        self.note_sort_checked.set(sort);
        if self.sorts_checked() {
            self.sort_all_checklists();
        }
        self.notify();
    }

    fn sorts_checked(&self) -> bool {
        self.note_sort_checked
            .get()
            .unwrap_or(self.sort_checked.get())
    }

    pub fn zoom(&self) -> f64 {
        self.zoom.get()
    }

    /// Sets the text size factor. The page width stays; call [`Editor::set_document`] afterwards
    /// so list markers and formulas are rebuilt at the new size.
    pub fn set_zoom(&self, zoom: f64) {
        self.zoom.set(zoom);
        for level in ZOOM_LEVELS {
            self.view
                .remove_css_class(&format!("zoom-{}", (level * 100.0) as i32));
        }
        if zoom != 1.0 {
            self.view
                .add_css_class(&format!("zoom-{}", (zoom * 100.0) as i32));
        }
        self.update_geometry();
    }

    fn tag(&self, name: &str) -> gtk::TextTag {
        self.buffer.tag_table().lookup(name).expect("tag exists")
    }

    fn mark_tag(&self, mark: Mark, value: Option<&str>) -> gtk::TextTag {
        let name = mark_tag_name(mark, value);
        if let Some(tag) = self.buffer.tag_table().lookup(&name) {
            return tag;
        }
        let tag = gtk::TextTag::builder().name(&name).build();
        match mark {
            Mark::Bold => tag.set_weight(700),
            Mark::Italic => tag.set_style(pango::Style::Italic),
            Mark::Underline => tag.set_underline(pango::Underline::Single),
            Mark::Strike => tag.set_strikethrough(true),
            Mark::Code => {
                tag.set_family(Some("monospace"));
                tag.set_background_rgba(Some(&code_background()));
            }
            Mark::Highlight => tag.set_background_rgba(Some(&gdk::RGBA::new(1.0, 0.85, 0.2, 0.45))),
            Mark::Link | Mark::Mention => {
                tag.set_foreground_rgba(Some(&link_color()));
                if mark == Mark::Link {
                    tag.set_underline(pango::Underline::Single);
                }
            }
            // Formulas are anchors, never tags.
            Mark::Math => {}
        }
        self.buffer.tag_table().add(&tag);
        self.raise_display_tags();
        tag
    }

    /// Keeps the tags that override mark backgrounds above the mark tags (which are created
    /// later, so they would win): code blocks hide the background of their code marks, find
    /// highlights show everywhere.
    fn raise_display_tags(&self) {
        let top = self.buffer.tag_table().size() - 1;
        for name in ["code-block", "find", "find-current"] {
            self.tag(name).set_priority(top);
        }
    }

    fn marks_of(tags: &[gtk::TextTag]) -> Vec<(Mark, Option<String>)> {
        tags.iter()
            .filter_map(|t| t.name().and_then(|n| parse_mark_tag(&n)))
            .collect()
    }

    // endregion

    // region Lines

    fn line_bounds(&self, line: i32) -> Option<(gtk::TextIter, gtk::TextIter)> {
        let start = self.buffer.iter_at_line(line)?;
        let mut end = start;
        if !end.ends_line() {
            end.forward_to_line_end();
        }
        Some((start, end))
    }

    /// The block id of a line (the first known `blk:` mark at its start).
    fn line_id(&self, line: i32) -> Option<String> {
        let start = self.buffer.iter_at_line(line)?;
        let meta = self.meta.borrow();
        start.marks().into_iter().find_map(|m| {
            m.name()
                .and_then(|n| n.strip_prefix("blk:").map(str::to_owned))
                .filter(|id| meta.contains_key(id))
        })
    }

    fn line_meta(&self, line: i32) -> LineMeta {
        self.line_id(line)
            .and_then(|id| self.meta.borrow().get(&id).copied())
            .unwrap_or_else(LineMeta::body)
    }

    fn set_line_meta(&self, line: i32, meta: LineMeta) {
        match self.line_id(line) {
            Some(id) => {
                self.meta.borrow_mut().insert(id, meta);
            }
            None => self.new_line_id(line, meta),
        }
    }

    fn new_line_id(&self, line: i32, meta: LineMeta) {
        let Some(start) = self.buffer.iter_at_line(line) else {
            return;
        };
        let id = new_id();
        self.buffer
            .create_mark(Some(&format!("blk:{id}")), &start, true);
        self.meta.borrow_mut().insert(id, meta);
    }

    fn remove_id(&self, id: &str) {
        if let Some(mark) = self.buffer.mark(&format!("blk:{id}")) {
            self.buffer.delete_mark(&mark);
        }
        self.meta.borrow_mut().remove(id);
    }

    /// Takes the embedded widgets of the anchors in `start..end` out of the view before the
    /// buffer deletes them. Otherwise GTK unmaps them in the middle of its B-tree deletion, and
    /// the pointer/state updates that follow (e.g. the just-clicked checkbox under the mouse when
    /// sorting checked items) read the half-deleted buffer and segfault (GTK 4.22).
    fn detach_widgets(&self, start: &gtk::TextIter, end: &gtk::TextIter) {
        let widgets: Vec<gtk::Widget> = self
            .anchors
            .borrow()
            .iter()
            .filter(|(a, _)| !a.is_deleted())
            .filter(|(a, _)| {
                let at = self.buffer.iter_at_child_anchor(a);
                *start <= at && at < *end
            })
            .flat_map(|(a, _)| a.widgets())
            .collect();
        for widget in widgets {
            if widget.parent().as_ref() == Some(self.view.upcast_ref()) {
                self.view.remove(&widget);
            }
        }
    }

    fn anchor_kind(&self, anchor: &gtk::TextChildAnchor) -> Option<AnchorKind> {
        self.anchors
            .borrow()
            .iter()
            .find(|(a, _)| a == anchor)
            .map(|(_, k)| k.clone())
    }

    fn block_anchor_on_line(&self, line: i32) -> Option<Block> {
        let (mut iter, end) = self.line_bounds(line)?;
        while iter < end {
            if let Some(anchor) = iter.child_anchor()
                && let Some(AnchorKind::Block(block)) = self.anchor_kind(&anchor)
            {
                return Some(block);
            }
            iter.forward_char();
        }
        None
    }

    fn cursor_line(&self) -> i32 {
        self.buffer.iter_at_mark(&self.buffer.get_insert()).line()
    }

    /// The line's rich text, without list marker.
    fn line_rich_text(&self, line: i32) -> RichText {
        let Some((mut iter, end)) = self.line_bounds(line) else {
            return RichText::default();
        };
        let mut text = String::new();
        let mut spans: Vec<Span> = Vec::new();
        let mut units = 0i32;
        while iter < end {
            let c = iter.char();
            // A formula contributes its source, covered by its own math span.
            let formula = (c == OBJECT)
                .then(|| iter.child_anchor().and_then(|a| self.anchor_kind(&a)))
                .flatten()
                .and_then(|kind| match kind {
                    AnchorKind::Formula(view) => Some(view.source()),
                    _ => None,
                });
            if c != OBJECT || formula.is_some() {
                let piece = formula.clone().unwrap_or_else(|| c.to_string());
                let width = piece.encode_utf16().count() as i32;
                let mut marks = Self::marks_of(&iter.tags());
                if formula.is_some() {
                    marks.push((Mark::Math, None));
                }
                for (mark, value) in marks {
                    match spans.iter_mut().rev().find(|s| {
                        s.mark == mark && s.value == value && s.end == units && mark != Mark::Math
                    }) {
                        Some(span) => span.end += width,
                        None => spans.push(Span::new(units, units + width, mark, value)),
                    }
                }
                text.push_str(&piece);
                units += width;
            }
            iter.forward_char();
        }
        RichText { text, spans }.normalized()
    }

    // endregion

    // region Loading and saving

    /// Replaces the content with `document` and starts a new undo history.
    pub fn set_document(self: &Rc<Self>, document: &NoteDocument) {
        self.load(document);
        let mut h = self.history.borrow_mut();
        if let Some(source) = h.pending.take() {
            source.remove();
        }
        *h = History {
            current: Some(Snapshot {
                document: document.clone(),
                cursor: 0,
            }),
            ..History::default()
        };
        drop(h);
        self.update_undo_buttons();
    }

    /// Replaces the content with `document`, a version of the same state (e.g. with revived
    /// image copies), keeping the undo history. Keeps the cursor.
    pub fn update_document(self: &Rc<Self>, document: &NoteDocument) {
        let cursor = self.cursor_offset();
        self.load(document);
        self.set_cursor_offset(cursor);
        if let Some(current) = self.history.borrow_mut().current.as_mut() {
            current.document = document.clone();
        }
    }

    fn load(self: &Rc<Self>, document: &NoteDocument) {
        self.loading.set(true);
        self.busy.set(true);
        for id in self.meta.borrow().keys().cloned().collect::<Vec<_>>() {
            if let Some(mark) = self.buffer.mark(&format!("blk:{id}")) {
                self.buffer.delete_mark(&mark);
            }
        }
        self.meta.borrow_mut().clear();
        self.buffer.set_text("");
        self.anchors.borrow_mut().clear();
        self.tables.borrow_mut().clear();
        self.images.borrow_mut().clear();
        self.dividers.borrow_mut().clear();
        self.version.set(document.version);
        self.note_sort_checked.set(document.sort_checked);
        *self.pending_marks.borrow_mut() = None;
        *self.pending_insert.borrow_mut() = None;
        *self.pending_unlist.borrow_mut() = None;

        let blocks: Vec<Block> = if document.blocks.is_empty() {
            vec![Block::Text(TextBlock::new(
                BlockStyle::Title,
                RichText::default(),
            ))]
        } else {
            document.blocks.clone()
        };
        let mut seen = HashSet::new();
        for (i, block) in blocks.iter().enumerate() {
            if i > 0 {
                let mut end = self.buffer.end_iter();
                self.buffer.insert(&mut end, "\n");
            }
            let line_start = self.buffer.end_iter().offset();
            // Ids must be unique per buffer; a duplicate (should not happen) gets a new one.
            let id = if seen.insert(block.id().to_owned()) {
                block.id().to_owned()
            } else {
                new_id()
            };
            self.buffer.create_mark(
                Some(&format!("blk:{id}")),
                &self.buffer.iter_at_offset(line_start),
                true,
            );
            match block {
                Block::Text(t) => {
                    self.meta.borrow_mut().insert(
                        id,
                        LineMeta {
                            checked: t.checked,
                            collapsed: t.collapsed,
                            ..LineMeta::with_style(t.style, t.indent)
                        },
                    );
                    self.insert_rich_text(&t.content);
                }
                other => {
                    self.meta.borrow_mut().insert(id, LineMeta::body());
                    let mut iter = self.buffer.end_iter();
                    self.insert_block_anchor(&mut iter, other.clone());
                }
            }
        }
        self.normalize();
        self.buffer.place_cursor(&self.buffer.start_iter());
        self.busy.set(false);
        self.loading.set(false);
    }

    fn insert_rich_text(self: &Rc<Self>, rich: &RichText) {
        self.insert_rich_text_at(self.buffer.end_iter().offset(), rich);
    }

    fn insert_rich_text_at(self: &Rc<Self>, line_start: i32, rich: &RichText) {
        let text = &rich.text;
        let mut iter = self.buffer.iter_at_offset(line_start);
        self.buffer.insert(&mut iter, text);
        // Spans: UTF-16 offsets → char offsets.
        let mut utf16_to_char = Vec::with_capacity(text.len() + 1);
        for (i, c) in text.chars().enumerate() {
            for _ in 0..c.len_utf16() {
                utf16_to_char.push(i as i32);
            }
        }
        let char_count = text.chars().count() as i32;
        utf16_to_char.push(char_count);
        let to_char = |u: i32| {
            utf16_to_char
                .get(u.max(0) as usize)
                .copied()
                .unwrap_or(char_count)
        };
        let normalized = rich.normalized();
        for span in normalized.spans.iter().filter(|s| s.mark != Mark::Math) {
            let tag = self.mark_tag(span.mark, span.value.as_deref());
            let s = self.buffer.iter_at_offset(line_start + to_char(span.start));
            let e = self.buffer.iter_at_offset(line_start + to_char(span.end));
            self.buffer.apply_tag(&tag, &s, &e);
        }
        // Formulas replace their source text, from the back so earlier offsets stay valid.
        let mut formulas: Vec<&Span> = normalized
            .spans
            .iter()
            .filter(|s| s.mark == Mark::Math)
            .collect();
        formulas.sort_by_key(|s| std::cmp::Reverse(s.start));
        for span in formulas {
            let (a, b) = (to_char(span.start), to_char(span.end));
            let mut s = self.buffer.iter_at_offset(line_start + a);
            let mut e = self.buffer.iter_at_offset(line_start + b);
            let source = self.buffer.text(&s, &e, false).to_string();
            self.buffer.delete(&mut s, &mut e);
            self.insert_formula_anchor(&mut s, &source);
        }
    }

    // region Formulas

    /// Pixels per em of the text in a line of `style` (as the paragraph tags scale it).
    fn font_px(&self, style: BlockStyle) -> f32 {
        let points = self
            .view
            .pango_context()
            .font_description()
            .map(|d| {
                let size = d.size() as f32 / pango::SCALE as f32;
                if d.is_size_absolute() {
                    size * 72.0 / 96.0
                } else {
                    size
                }
            })
            .filter(|s| *s > 0.0)
            .unwrap_or(11.0);
        let dpi = gtk::Settings::default()
            .map(|s| s.gtk_xft_dpi())
            .filter(|d| *d > 0)
            .map(|d| d as f32 / 1024.0)
            .unwrap_or(96.0);
        let scale = match style {
            BlockStyle::Title => 1.7,
            BlockStyle::Heading => 1.35,
            BlockStyle::Subheading => 1.12,
            _ => 1.0,
        };
        points * dpi / 72.0 * scale
    }

    fn insert_formula_anchor(self: &Rc<Self>, iter: &mut gtk::TextIter, source: &str) {
        let style = self.line_meta(iter.line()).style;
        let anchor = self.buffer.create_child_anchor(iter);
        let view = FormulaView::new(source, self.font_px(style));
        view.set_valign(gtk::Align::Baseline);
        let this = Rc::downgrade(self);
        let target = anchor.clone();
        view.connect_activate(move |_| {
            if let Some(this) = this.upgrade() {
                this.edit_formula(&target);
            }
        });
        self.anchors
            .borrow_mut()
            .push((anchor.clone(), AnchorKind::Formula(view.clone())));
        self.view.add_child_at_anchor(&view, &anchor);
    }

    fn rise_tag(&self, descent: i32) -> gtk::TextTag {
        self.rise_tags
            .borrow_mut()
            .entry(descent)
            .or_insert_with(|| {
                let tag = gtk::TextTag::builder()
                    .name(format!("rise:{descent}"))
                    .rise(-descent * pango::SCALE)
                    .build();
                self.buffer.tag_table().add(&tag);
                tag
            })
            .clone()
    }

    fn formula_view(&self, anchor: &gtk::TextChildAnchor) -> Option<FormulaView> {
        match self.anchor_kind(anchor) {
            Some(AnchorKind::Formula(view)) if !anchor.is_deleted() => Some(view),
            _ => None,
        }
    }

    /// Opens the formula dialog for a new formula at the cursor; a selection becomes its source.
    pub fn new_formula(self: &Rc<Self>) -> Option<adw::AlertDialog> {
        if !self.view.is_editable() {
            return None;
        }
        let selected = self
            .buffer
            .selection_bounds()
            .map(|(s, e)| self.buffer.text(&s, &e, false).to_string())
            .filter(|t| !t.contains('\n') && !t.contains(OBJECT))
            .unwrap_or_default();
        let this = self.clone();
        Some(formula::edit_dialog(
            &self.view,
            &selected,
            false,
            move |response| {
                if let FormulaResponse::Apply(source) = response {
                    this.insert_formula(&source);
                }
            },
        ))
    }

    /// Replaces the selection with a formula.
    pub fn insert_formula(self: &Rc<Self>, source: &str) {
        let source = source.to_owned();
        self.edit(move |this| {
            this.buffer.delete_selection(true, true);
            let mut at = this.buffer.iter_at_mark(&this.buffer.get_insert());
            if this.block_anchor_on_line(at.line()).is_some() {
                return;
            }
            if at.starts_line()
                && at
                    .child_anchor()
                    .is_some_and(|a| matches!(this.anchor_kind(&a), Some(AnchorKind::Marker(..))))
            {
                at.forward_char();
            }
            this.insert_formula_anchor(&mut at, &source);
            this.buffer.place_cursor(&at);
        });
        self.view.grab_focus();
    }

    fn edit_formula(self: &Rc<Self>, anchor: &gtk::TextChildAnchor) {
        let Some(view) = self.formula_view(anchor) else {
            return;
        };
        if !self.view.is_editable() {
            return;
        }
        let (this, anchor) = (self.clone(), anchor.clone());
        formula::edit_dialog(&self.view, &view.source(), true, move |response| {
            if anchor.is_deleted() {
                return;
            }
            match response {
                FormulaResponse::Apply(source) => {
                    // Through `edit` so the line is normalized again (the descent may change).
                    if source != view.source() {
                        this.edit(|_| view.set_source(&source));
                    }
                }
                FormulaResponse::Remove => this.edit(|this| {
                    let mut s = this.buffer.iter_at_child_anchor(&anchor);
                    let mut e = s;
                    e.forward_char();
                    this.buffer.delete(&mut s, &mut e);
                }),
            }
        });
    }

    /// Sources of the formulas in the note, in order (for tests).
    pub fn formula_sources(&self) -> Vec<String> {
        let mut out = Vec::new();
        let mut iter = self.buffer.start_iter();
        loop {
            if let Some(view) = iter.child_anchor().and_then(|a| self.formula_view(&a)) {
                out.push(view.source());
            }
            if !iter.forward_char() {
                break;
            }
        }
        out
    }

    // endregion

    /// The current content as a document.
    pub fn document(&self) -> NoteDocument {
        let mut blocks = Vec::new();
        for line in 0..self.buffer.line_count() {
            let id = self.line_id(line).unwrap_or_else(new_id);
            if let Some(block) = self.block_anchor_on_line(line) {
                blocks.push(match block {
                    Block::Attachment(a) => Block::Attachment(AttachmentBlock { id, ..a }),
                    Block::Divider(_) => Block::Divider(DividerBlock { id }),
                    other => other,
                });
                continue;
            }
            let meta = self.line_meta(line);
            blocks.push(Block::Text(TextBlock {
                id,
                style: meta.style,
                content: self.line_rich_text(line),
                indent: meta.indent,
                checked: meta.style == BlockStyle::Checklist && meta.checked,
                collapsed: meta.collapsed,
            }));
        }
        NoteDocument {
            version: self.version.get(),
            blocks,
            sort_checked: self.note_sort_checked.get(),
        }
    }

    // endregion

    // region Anchors

    fn insert_block_anchor(self: &Rc<Self>, iter: &mut gtk::TextIter, block: Block) {
        let anchor = self.buffer.create_child_anchor(iter);
        let image = matches!(&block, Block::Attachment(a) if self.is_image(&a.attachment_id));
        let by_anchor = image || matches!(block, Block::Table(_));
        let widget = if by_anchor {
            None
        } else {
            Some(self.block_widget(&block))
        };
        // Registered first: tables and images read their data from the anchor.
        self.anchors
            .borrow_mut()
            .push((anchor.clone(), AnchorKind::Block(block)));
        let widget = widget.unwrap_or_else(|| {
            if image {
                self.image_widget(&anchor)
            } else {
                self.table_widget(&anchor)
            }
        });
        self.view.add_child_at_anchor(&widget, &anchor);
    }

    fn block_widget(&self, block: &Block) -> gtk::Widget {
        match block {
            Block::Attachment(a) => self.attachment_widget(a),
            Block::Divider(_) => {
                let sep = gtk::Separator::new(gtk::Orientation::Horizontal);
                sep.set_size_request(self.column_width(), -1);
                sep.set_margin_top(10);
                sep.set_margin_bottom(10);
                self.dividers.borrow_mut().push(sep.clone());
                sep.upcast()
            }
            // Tables are built by `table_widget`, which needs the anchor.
            Block::Table(_) => gtk::Label::new(None).upcast(),
            Block::Unknown(u) => gtk::Label::builder()
                .label(format!("Content from a newer version ({})", u.block_type))
                .css_classes(["dim-label"])
                .build()
                .upcast(),
            Block::Text(_) => gtk::Label::new(None).upcast(),
        }
    }

    /// A file card: the type's icon, name, type and size; a cloud icon while the file is only on
    /// the server. A click opens the preview (decision 0018).
    fn attachment_widget(&self, a: &AttachmentBlock) -> gtk::Widget {
        let record = self.host.attachment_record(&a.attachment_id);
        let card = gtk::Box::builder()
            .spacing(10)
            .css_classes(["card"])
            .build();
        let icon = gtk::Image::from_gicon(&crate::file_preview::icon(
            record.as_ref().map_or("", |r| r.mime_type.as_str()),
        ));
        icon.set_pixel_size(24);
        icon.set_margin_start(12);
        card.append(&icon);
        let labels = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .margin_top(8)
            .margin_bottom(8)
            .margin_end(12)
            .build();
        labels.append(
            &gtk::Label::builder()
                .label(
                    record
                        .as_ref()
                        .map_or("Missing attachment", |r| r.file_name.as_str()),
                )
                .xalign(0.0)
                .ellipsize(gtk::pango::EllipsizeMode::Middle)
                .max_width_chars(48)
                .build(),
        );
        if let Some(r) = &record {
            labels.append(
                &gtk::Label::builder()
                    .label(
                        crate::file_preview::details(&crate::file_preview::FileInfo {
                            name: r.file_name.clone(),
                            mime_type: r.mime_type.clone(),
                            byte_size: r.byte_size,
                            added_at: r.created_at,
                        })
                        .split(" · ")
                        .take(2)
                        .collect::<Vec<_>>()
                        .join(" · "),
                    )
                    .xalign(0.0)
                    .css_classes(["caption", "dim-label"])
                    .build(),
            );
        }
        card.append(&labels);
        if record.is_some() && !self.host.attachment_on_device(&a.attachment_id) {
            let cloud = gtk::Image::from_icon_name("folder-download-symbolic");
            cloud.add_css_class("dim-label");
            cloud.set_margin_end(12);
            cloud.set_tooltip_text(Some("Not downloaded yet"));
            card.append(&cloud);
        }
        let click = gtk::GestureClick::new();
        let host = self.host.clone();
        let id = a.attachment_id.clone();
        click.connect_released(move |_, _, _, _| host.open_attachment(&id));
        card.add_controller(click);
        card.set_cursor_from_name(Some("pointer"));
        card.set_tooltip_text(Some("Show Preview"));
        card.upcast()
    }

    // region Images

    fn is_image(&self, attachment_id: &str) -> bool {
        self.host
            .attachment_record(attachment_id)
            .is_some_and(|r| r.mime_type.starts_with("image/"))
    }

    fn attachment_block(&self, anchor: &gtk::TextChildAnchor) -> Option<AttachmentBlock> {
        match self.anchor_kind(anchor) {
            Some(AnchorKind::Block(Block::Attachment(a))) => Some(a),
            _ => None,
        }
    }

    fn set_attachment_block(&self, anchor: &gtk::TextChildAnchor, block: AttachmentBlock) {
        if let Some(entry) = self
            .anchors
            .borrow_mut()
            .iter_mut()
            .find(|(a, _)| a == anchor)
        {
            entry.1 = AnchorKind::Block(Block::Attachment(block));
        }
    }

    /// An image of the note. Text views give embedded widgets their minimum size, so the
    /// picture gets a size request (`size_image`). It is decoded in the background: until then
    /// it keeps the place the attachment record's size asks for.
    fn image_widget(self: &Rc<Self>, anchor: &gtk::TextChildAnchor) -> gtk::Widget {
        let block = self.attachment_block(anchor).unwrap_or_default();
        let record = self.host.attachment_record(&block.attachment_id);
        let natural = record.and_then(|r| r.width.zip(r.height)).unwrap_or((4, 3));
        let picture = gtk::Picture::builder()
            .can_shrink(true)
            .css_classes(["note-image"])
            .build();
        let image = Rc::new(NoteImage {
            anchor: anchor.clone(),
            picture: picture.clone(),
            natural: Cell::new(natural),
        });
        self.size_image(&image);
        self.load_image(&image);

        let click = gtk::GestureClick::new();
        let this = Rc::downgrade(self);
        let weak = Rc::downgrade(&image);
        click.connect_released(move |_, _, _, _| {
            if let (Some(this), Some(image)) = (this.upgrade(), weak.upgrade()) {
                this.show_image(&image, false);
            }
        });
        picture.add_controller(click);
        let menu_click = gtk::GestureClick::builder()
            .button(gdk::BUTTON_SECONDARY)
            .build();
        let this = Rc::downgrade(self);
        let weak = Rc::downgrade(&image);
        menu_click.connect_pressed(move |gesture, _, x, y| {
            if let (Some(this), Some(image)) = (this.upgrade(), weak.upgrade()) {
                gesture.set_state(gtk::EventSequenceState::Claimed);
                this.image_menu(&image, x, y);
            }
        });
        picture.add_controller(menu_click);
        picture.set_cursor_from_name(Some("zoom-in"));
        picture.set_tooltip_text(Some("Show full screen (right click: size and crop)"));
        self.images.borrow_mut().push(image);
        picture.upcast()
    }

    /// Shows the block's current attachment in the picture once it is decoded.
    fn load_image(self: &Rc<Self>, image: &Rc<NoteImage>) {
        let Some(id) = self
            .attachment_block(&image.anchor)
            .map(|a| a.attachment_id)
        else {
            return;
        };
        let Some(loader) = self.host.images() else {
            return;
        };
        let host = self.host.clone();
        let fetch_id = id.clone();
        let this = Rc::downgrade(self);
        let weak = Rc::downgrade(image);
        loader.load(
            &id.clone(),
            ImageSize::Note,
            move || host.attachment(&fetch_id).map(|(bytes, _, _)| bytes),
            move |loaded| {
                let (Some(this), Some(image), Some(loaded)) =
                    (this.upgrade(), weak.upgrade(), loaded)
                else {
                    return;
                };
                // The block may show another image by now (a crop was applied meanwhile).
                if this
                    .attachment_block(&image.anchor)
                    .map(|a| a.attachment_id)
                    != Some(id)
                {
                    return;
                }
                image.picture.set_paintable(Some(&loaded.texture));
                image.natural.set(loaded.natural);
                this.size_image(&image);
            },
        );
    }

    /// Opens the viewer on `image`; it can move between all images of the note.
    fn show_image(self: &Rc<Self>, image: &Rc<NoteImage>, start_cropping: bool) {
        let mut images: Vec<Rc<NoteImage>> = self.images.borrow().clone();
        images.sort_by_key(|i| self.buffer.iter_at_child_anchor(&i.anchor).offset());
        let Some(index) = images.iter().position(|i| Rc::ptr_eq(i, image)) else {
            return;
        };
        let editable = self.view.is_editable();
        let entries = images
            .iter()
            .filter_map(|image| self.image_entry(image, editable))
            .collect();
        self.host
            .show_images(entries, index, start_cropping && editable);
    }

    /// The image's block and the callback that puts a changed block (cropped, drawn on) back.
    fn image_entry(self: &Rc<Self>, image: &Rc<NoteImage>, editable: bool) -> Option<ImageEntry> {
        let block = self.attachment_block(&image.anchor)?;
        let this = Rc::downgrade(self);
        let weak = Rc::downgrade(image);
        let on_change: Box<dyn Fn(AttachmentBlock)> = Box::new(move |block| {
            if let (Some(this), Some(image)) = (this.upgrade(), weak.upgrade())
                && editable
            {
                this.set_attachment_block(&image.anchor, block);
                this.load_image(&image);
                this.notify();
            }
        });
        Some((block, on_change))
    }

    /// Right click on an image: its size, crop, drawing and full screen.
    fn image_menu(self: &Rc<Self>, image: &Rc<NoteImage>, x: f64, y: f64) {
        let Some(block) = self.attachment_block(&image.anchor) else {
            return;
        };
        let group = gio::SimpleActionGroup::new();
        let current = block
            .display_width()
            .map_or_else(|| "original".to_owned(), |w| w.to_string());
        let size = gio::SimpleAction::new_stateful(
            "size",
            Some(glib::VariantTy::STRING),
            &current.to_variant(),
        );
        let this = Rc::downgrade(self);
        let weak = Rc::downgrade(image);
        size.connect_activate(move |action, value| {
            let (Some(this), Some(image), Some(value)) = (
                this.upgrade(),
                weak.upgrade(),
                value.and_then(|v| v.get::<String>()),
            ) else {
                return;
            };
            action.set_state(&value.to_variant());
            if let Some(mut block) = this.attachment_block(&image.anchor) {
                block.width = value.parse().ok();
                this.set_attachment_block(&image.anchor, block);
                this.size_image(&image);
                this.notify();
            }
        });
        group.add_action(&size);
        let draw = gio::SimpleAction::new("draw", None);
        let this = Rc::downgrade(self);
        let weak = Rc::downgrade(image);
        draw.connect_activate(move |_, _| {
            if let (Some(this), Some(image)) = (this.upgrade(), weak.upgrade())
                && let Some(entry) = this.image_entry(&image, true)
            {
                this.host.draw_on_image(entry);
            }
        });
        group.add_action(&draw);
        let show = gio::SimpleAction::new("show", None);
        let crop = gio::SimpleAction::new("crop", None);
        for (action, cropping) in [(&show, false), (&crop, true)] {
            let this = Rc::downgrade(self);
            let weak = Rc::downgrade(image);
            action.connect_activate(move |_, _| {
                if let (Some(this), Some(image)) = (this.upgrade(), weak.upgrade()) {
                    this.show_image(&image, cropping);
                }
            });
            group.add_action(action);
        }
        let editable = self.view.is_editable();
        size.set_enabled(editable);
        crop.set_enabled(editable);
        draw.set_enabled(editable);

        let menu = gio::Menu::new();
        let sizes = gio::Menu::new();
        for (label, value) in [
            ("_Small", "25"),
            ("_Medium", "50"),
            ("_Large", "75"),
            ("_Full Width", "100"),
            ("_Original Size", "original"),
        ] {
            let item = gio::MenuItem::new(Some(label), None);
            item.set_action_and_target_value(Some("image.size"), Some(&value.to_variant()));
            sizes.append_item(&item);
        }
        menu.append_section(Some("Size"), &sizes);
        let more = gio::Menu::new();
        more.append(Some("_Crop…"), Some("image.crop"));
        more.append(Some("_Draw on Image…"), Some("image.draw"));
        more.append(Some("Show _Full Screen"), Some("image.show"));
        menu.append_section(None, &more);

        let popover = gtk::PopoverMenu::from_model(Some(&menu));
        popover.set_parent(&image.picture);
        popover.set_has_arrow(false);
        popover.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
        image.picture.insert_action_group("image", Some(&group));
        popover.connect_closed(|p| {
            let p = p.clone();
            glib::idle_add_local_once(move || p.unparent());
        });
        popover.popup();
    }

    // endregion

    // region Tables

    fn table_block(&self, anchor: &gtk::TextChildAnchor) -> Option<TableBlock> {
        match self.anchor_kind(anchor) {
            Some(AnchorKind::Block(Block::Table(t))) => Some(t),
            _ => None,
        }
    }

    fn set_table_block(&self, anchor: &gtk::TextChildAnchor, table: TableBlock) {
        if let Some(entry) = self
            .anchors
            .borrow_mut()
            .iter_mut()
            .find(|(a, _)| a == anchor)
        {
            entry.1 = AnchorKind::Block(Block::Table(table));
        }
    }

    /// An editable table: a grid of cells with thin lines between them. The tools (header row,
    /// rows, columns) appear only while the focus is inside the table.
    fn table_widget(self: &Rc<Self>, anchor: &gtk::TextChildAnchor) -> gtk::Widget {
        let container = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .css_classes(["note-table"])
            .build();
        let focus = Rc::new(Cell::new((0usize, 0usize)));
        self.fill_table(&container, anchor, &focus, None);
        let controller = gtk::EventControllerFocus::new();
        let shown = container.downgrade();
        controller.connect_enter(move |_| {
            if let Some(tools) = shown.upgrade().and_then(|c| Self::table_tools(&c)) {
                tools.set_reveal_child(true);
            }
        });
        // A press on a tool button also reaches the text view, which takes the focus before the
        // button sees the release. Hiding the tools on that focus change would pull the button
        // away under the pointer, so they stay while the pointer is over the table.
        let hover = gtk::EventControllerMotion::new();
        let hide = {
            let (container, focus, hover) = (
                container.downgrade(),
                controller.downgrade(),
                hover.downgrade(),
            );
            move || {
                let (Some(container), Some(focus), Some(hover)) =
                    (container.upgrade(), focus.upgrade(), hover.upgrade())
                else {
                    return;
                };
                if !focus.contains_focus()
                    && !hover.contains_pointer()
                    && let Some(tools) = Self::table_tools(&container)
                {
                    tools.set_reveal_child(false);
                }
            }
        };
        let hide_on_leave = hide.clone();
        controller.connect_leave(move |_| hide_on_leave());
        hover.connect_leave(move |_| hide());
        container.add_controller(controller);
        container.add_controller(hover);
        self.tables
            .borrow_mut()
            .push((anchor.clone(), container.clone()));
        container.upcast()
    }

    fn table_tools(container: &gtk::Box) -> Option<gtk::Revealer> {
        container.last_child().and_downcast::<gtk::Revealer>()
    }

    /// (Re)builds the table's widgets; `grab` focuses that cell afterwards.
    fn fill_table(
        self: &Rc<Self>,
        container: &gtk::Box,
        anchor: &gtk::TextChildAnchor,
        focus: &Rc<Cell<(usize, usize)>>,
        grab: Option<(usize, usize)>,
    ) {
        while let Some(child) = container.first_child() {
            container.remove(&child);
        }
        let Some(table) = self.table_block(anchor) else {
            return;
        };
        let columns = table.column_count().max(1);
        // The grid's background shows through the 1 px gaps as lines between the cells.
        let grid = gtk::Grid::builder()
            .column_spacing(1)
            .row_spacing(1)
            .column_homogeneous(true)
            .overflow(gtk::Overflow::Hidden)
            .css_classes(["table-grid"])
            .build();
        let mut to_focus = None;
        for (r, row) in table.rows.iter().enumerate() {
            for c in 0..columns {
                let text = row
                    .cells
                    .get(c)
                    .map(|cell| cell.text.clone())
                    .unwrap_or_default();
                let entry = gtk::Entry::builder()
                    .text(&text)
                    .width_chars(8)
                    .hexpand(true)
                    .has_frame(false)
                    .css_classes(["table-cell"])
                    .build();
                if r == 0 && table.header_row {
                    entry.add_css_class("table-header");
                }
                if grab == Some((r, c)) {
                    to_focus = Some(entry.clone());
                }
                let cell_focus = gtk::EventControllerFocus::new();
                let focus_ref = focus.clone();
                cell_focus.connect_enter(move |_| focus_ref.set((r, c)));
                // Leaving a cell clears its selection, so only the focused cell shows one.
                let entry_ref = entry.downgrade();
                cell_focus.connect_leave(move |_| {
                    let entry_ref = entry_ref.clone();
                    glib::idle_add_local_once(move || {
                        if let Some(e) = entry_ref.upgrade() {
                            e.set_position(-1);
                        }
                    });
                });
                entry.add_controller(cell_focus);
                let this = Rc::downgrade(self);
                let anchor = anchor.clone();
                entry.connect_changed(move |entry| {
                    let Some(this) = this.upgrade() else { return };
                    let Some(mut table) = this.table_block(&anchor) else {
                        return;
                    };
                    let Some(row) = table.rows.get_mut(r) else {
                        return;
                    };
                    while row.cells.len() <= c {
                        row.cells.push(RichText::default());
                    }
                    if row.cells[c].text != entry.text().as_str() {
                        // Inline formatting of an edited cell is not kept (cells are plain here).
                        row.cells[c] = RichText::plain(entry.text().as_str());
                        this.set_table_block(&anchor, table);
                        this.notify();
                    }
                });
                grid.attach(&entry, c as i32, r as i32, 1, 1);
            }
        }
        container.append(&grid);

        let tools = gtk::Box::builder()
            .spacing(4)
            .css_classes(["table-tools"])
            .build();
        let header = gtk::CheckButton::builder()
            .label("Header row")
            .active(table.header_row)
            .build();
        tools.append(&header);
        tools.append(&gtk::Box::builder().hexpand(true).build());
        let this = Rc::downgrade(self);
        let (anchor_h, container_h, focus_h) = (anchor.clone(), container.clone(), focus.clone());
        header.connect_toggled(move |check| {
            if let Some(this) = this.upgrade() {
                let active = check.is_active();
                this.change_table(
                    &container_h,
                    &anchor_h,
                    &focus_h,
                    move |t| t.header_row = active,
                    |_, keep| keep,
                );
            }
        });
        type Change = fn(&mut TableBlock);
        type Target = fn(&TableBlock, (usize, usize)) -> (usize, usize);
        let button = |icon: &str, tooltip: &str, change: Change, target: Target| {
            let b = gtk::Button::builder()
                .icon_name(icon)
                .tooltip_text(tooltip)
                .css_classes(["flat", "circular"])
                .build();
            let this = Rc::downgrade(self);
            let (anchor, container, focus) = (anchor.clone(), container.clone(), focus.clone());
            b.connect_clicked(move |_| {
                if let Some(this) = this.upgrade() {
                    this.change_table(&container, &anchor, &focus, change, target);
                }
            });
            tools.append(&b);
        };
        button(
            "table-row-add-symbolic",
            "Add Row",
            |t| {
                let columns = t.column_count().max(1);
                t.rows.push(TableRow {
                    id: new_id(),
                    cells: vec![RichText::default(); columns],
                });
            },
            |t, (_, c)| (t.rows.len() - 1, c),
        );
        button(
            "table-row-remove-symbolic",
            "Remove Last Row",
            |t| {
                if t.rows.len() > 1 {
                    t.rows.pop();
                }
            },
            |_, keep| keep,
        );
        button(
            "table-column-add-symbolic",
            "Add Column",
            |t| {
                t.rows
                    .iter_mut()
                    .for_each(|r| r.cells.push(RichText::default()))
            },
            |t, (r, _)| (r, t.column_count() - 1),
        );
        button(
            "table-column-remove-symbolic",
            "Remove Last Column",
            |t| {
                let columns = t.column_count();
                if columns > 1 {
                    t.rows
                        .iter_mut()
                        .for_each(|r| r.cells.truncate(columns - 1));
                }
            },
            |_, keep| keep,
        );
        let revealer = gtk::Revealer::builder()
            .child(&tools)
            .transition_type(gtk::RevealerTransitionType::SlideDown)
            .reveal_child(grab.is_some())
            .build();
        container.append(&revealer);
        container.set_sensitive(self.view.is_editable());
        if let Some(entry) = to_focus {
            entry.grab_focus_without_selecting();
        }
    }

    /// Changes the table, rebuilds it and puts the focus on the cell chosen by `target` (given
    /// the changed table and the previously focused cell), clamped to the table.
    fn change_table(
        self: &Rc<Self>,
        container: &gtk::Box,
        anchor: &gtk::TextChildAnchor,
        focus: &Rc<Cell<(usize, usize)>>,
        change: impl FnOnce(&mut TableBlock),
        target: impl FnOnce(&TableBlock, (usize, usize)) -> (usize, usize),
    ) {
        let Some(mut table) = self.table_block(anchor) else {
            return;
        };
        change(&mut table);
        let (r, c) = target(&table, focus.get());
        let cell = (
            r.min(table.rows.len().saturating_sub(1)),
            c.min(table.column_count().max(1) - 1),
        );
        self.set_table_block(anchor, table);
        // Rebuild after the current signal handler returns.
        let (this, container, anchor, focus) = (
            self.clone(),
            container.clone(),
            anchor.clone(),
            focus.clone(),
        );
        glib::idle_add_local_once(move || this.fill_table(&container, &anchor, &focus, Some(cell)));
        self.notify();
    }

    // endregion

    fn marker_widget(self: &Rc<Self>, style: BlockStyle) -> gtk::Widget {
        let widget: gtk::Widget = match style {
            BlockStyle::Checklist => {
                let check = gtk::CheckButton::new();
                check.set_margin_end(2);
                check.add_css_class("note-check");
                // The text keeps the focus: a focused marker that a sort or edit deletes makes
                // GTK read the buffer in the middle of the deletion (segfault in GTK 4.22).
                check.set_focus_on_click(false);
                check.set_can_focus(false);
                let this = Rc::downgrade(self);
                check.connect_toggled(move |c| {
                    if let Some(this) = this.upgrade() {
                        this.checkbox_toggled(c);
                    }
                });
                check.upcast()
            }
            _ => {
                let label = gtk::Label::new(Some(if style == BlockStyle::Dashed {
                    "–"
                } else {
                    "•"
                }));
                label.set_margin_end(4);
                label.set_width_chars(1);
                // Bullets start at the text's left edge; numbers are right-aligned so their
                // dots line up (9. / 10.).
                label.set_xalign(if style == BlockStyle::Numbered {
                    1.0
                } else {
                    0.0
                });
                label.add_css_class("note-marker");
                label.upcast()
            }
        };
        widget.set_valign(gtk::Align::BaselineFill);
        // Exactly the width the hanging indent reserves (see `update_geometry`).
        let total = (MARKER_WIDTH * self.zoom.get()).round() as i32;
        widget.set_size_request(total - widget.margin_end(), -1);
        widget.set_halign(gtk::Align::Start);
        widget
    }

    fn checkbox_toggled(self: &Rc<Self>, check: &gtk::CheckButton) {
        if self.busy.get() {
            return;
        }
        let target = check.upcast_ref::<gtk::Widget>();
        let anchor = self
            .anchors
            .borrow()
            .iter()
            .find(|(_, k)| matches!(k, AnchorKind::Marker(_, w) if w == target))
            .map(|(a, _)| a.clone());
        let Some(anchor) = anchor else { return };
        let line = self.buffer.iter_at_child_anchor(&anchor).line();
        let checked = check.is_active();
        self.edit(|this| {
            let meta = this.line_meta(line);
            this.set_line_meta(line, LineMeta { checked, ..meta });
        });
        if self.sorts_checked()
            && let Some(id) = self.line_id(line)
        {
            // Sorting deletes this checkbox; never do that inside its own `toggled` handler.
            let this = self.clone();
            glib::idle_add_local_once(move || {
                if let Some(mark) = this.buffer.mark(&format!("blk:{id}")) {
                    this.sort_checklist(this.buffer.iter_at_mark(&mark).line());
                }
            });
        }
    }

    /// Sorts every checklist of the note (after sorting was turned on for it).
    fn sort_all_checklists(self: &Rc<Self>) {
        let mut line = 0;
        let mut in_list = false;
        // Sorting keeps the number of lines, so the line numbers stay valid.
        while line < self.buffer.line_count() {
            let item = self.block_anchor_on_line(line).is_none()
                && self.line_meta(line).style == BlockStyle::Checklist;
            if item && !in_list {
                self.sort_checklist(line);
            }
            in_list = item;
            line += 1;
        }
    }

    /// Moves the checked items of the checklist around `line` to its end (like Android); undo
    /// brings the old order back (snapshot history).
    fn sort_checklist(self: &Rc<Self>, line: i32) {
        let is_item = |l: i32| {
            l >= 0
                && l < self.buffer.line_count()
                && self.block_anchor_on_line(l).is_none()
                && self.line_meta(l).style == BlockStyle::Checklist
        };
        if !is_item(line) {
            return;
        }
        let (mut first, mut last) = (line, line);
        while is_item(first - 1) {
            first -= 1;
        }
        while is_item(last + 1) {
            last += 1;
        }
        let Some(items) = (first..=last)
            .map(|l| Some((self.line_id(l)?, self.line_meta(l))))
            .collect::<Option<Vec<_>>>()
        else {
            return;
        };
        let (mut order, checked): (Vec<_>, Vec<_>) = (first..=last)
            .zip(&items)
            .map(|(l, (_, meta))| (l, meta.checked))
            .partition(|(_, checked)| !checked);
        order.extend(checked);
        self.reorder_lines(first, order.into_iter().map(|(l, _)| l).collect());
    }

    /// Rebuilds the lines from `first` on in `order` (old line numbers), keeping block ids,
    /// properties and the cursor's place in its block. Undoable through the snapshot history
    /// (GTK's own undo is off).
    fn reorder_lines(self: &Rc<Self>, first: i32, order: Vec<i32>) {
        let last = first + order.len() as i32 - 1;
        if order.iter().copied().eq(first..=last) {
            return;
        }
        let Some(items) = (first..=last)
            .map(|l| Some((l, self.line_id(l)?, self.line_rich_text(l))))
            .collect::<Option<Vec<_>>>()
        else {
            return;
        };
        let sorted: Vec<_> = order
            .iter()
            .filter_map(|l| items.iter().find(|(line, _, _)| line == l).cloned())
            .collect();
        // The cursor stays in its block.
        let cursor = self.buffer.iter_at_mark(&self.buffer.get_insert());
        let cursor_at = (first..=last).contains(&cursor.line()).then(|| {
            let start = self.buffer.iter_at_line(cursor.line()).unwrap();
            (
                self.line_id(cursor.line()),
                cursor.offset() - start.offset(),
            )
        });

        // Deleting a focused embedded widget mid-delete crashes GTK; move the focus first.
        if self.view.focus_child().is_some() {
            self.view.grab_focus();
        }
        self.busy.set(true);
        for (_, id, _) in &items {
            if let Some(mark) = self.buffer.mark(&format!("blk:{id}")) {
                self.buffer.delete_mark(&mark);
            }
        }
        let (mut start, _) = self.line_bounds(first).unwrap();
        let (_, mut end) = self.line_bounds(last).unwrap();
        self.buffer.delete(&mut start, &mut end);
        for (i, (_, id, rich)) in sorted.iter().enumerate() {
            let line = first + i as i32;
            if i > 0 {
                let (_, mut end) = self.line_bounds(line - 1).unwrap();
                self.buffer.insert(&mut end, "\n");
            }
            let start = self.buffer.iter_at_line(line).unwrap();
            self.buffer
                .create_mark(Some(&format!("blk:{id}")), &start, true);
            self.insert_rich_text_at(start.offset(), rich);
        }
        self.normalize();
        if let Some((Some(id), column)) = cursor_at
            && let Some(mark) = self.buffer.mark(&format!("blk:{id}"))
        {
            let mut iter = self.buffer.iter_at_mark(&mark);
            let mut line_end = iter;
            if !line_end.ends_line() {
                line_end.forward_to_line_end();
            }
            iter.set_offset((iter.offset() + column).min(line_end.offset()));
            self.buffer.place_cursor(&iter);
        }
        self.busy.set(false);
        self.notify();
    }

    /// How the list item at the cursor would move (spec/FORMAT.md, "Moving list items").
    fn list_move(&self, up: bool) -> Option<ListMove> {
        let line = self.cursor_line();
        let blocks: Vec<Block> = (0..self.buffer.line_count())
            .map(|l| {
                if self.block_anchor_on_line(l).is_some() {
                    return Block::Divider(DividerBlock { id: String::new() });
                }
                let meta = self.line_meta(l);
                let mut text = TextBlock::new(meta.style, RichText::default());
                text.indent = meta.indent;
                Block::Text(text)
            })
            .collect();
        list_item_move(&blocks, line as usize, up)
    }

    /// Whether the list item at the cursor can move up or down (for the menu and the buttons).
    pub fn can_move_list_item(&self, up: bool) -> bool {
        self.list_move(up).is_some()
    }

    /// Swaps the list item at the cursor, children included, with its previous or next sibling;
    /// the cursor stays where it was in the item.
    pub fn move_list_item(self: &Rc<Self>, up: bool) -> bool {
        let Some(m) = self.list_move(up) else {
            return false;
        };
        let (start, end, to) = (m.start as i32, m.end as i32, m.to as i32);
        let len = end - start;
        let (first, order): (i32, Vec<i32>) = if up {
            (to, (start..end).chain(to..start).collect())
        } else {
            (start, (end..to + len).chain(start..end).collect())
        };
        self.reorder_lines(first, order);
        self.view.scroll_mark_onscreen(&self.buffer.get_insert());
        true
    }

    // endregion

    // region Normalization

    /// Restores the invariants: one id per line, block anchors alone on their line, list markers
    /// exactly at the start of list lines, display tags matching the line properties, numbering.
    fn normalize(self: &Rc<Self>) {
        self.normalize_ids();
        let mut line = 0;
        let mut guard = 0;
        while line < self.buffer.line_count() {
            guard += 1;
            if guard > 100_000 {
                break;
            }
            if self.normalize_line(line) {
                continue; // the buffer changed; look at this line again
            }
            line += 1;
        }
        self.normalize_ids();
        self.update_numbers();
        self.update_line_displays();
    }

    /// Every line gets exactly one id mark at its start; marks that ended up inside a line (after
    /// joining lines) or duplicates on the same line are dropped together with their properties.
    fn normalize_ids(&self) {
        let ids: Vec<String> = self.meta.borrow().keys().cloned().collect();
        for id in ids {
            match self.buffer.mark(&format!("blk:{id}")) {
                Some(mark) if self.buffer.iter_at_mark(&mark).starts_line() => {}
                _ => self.remove_id(&id),
            }
        }
        for line in 0..self.buffer.line_count() {
            let Some(start) = self.buffer.iter_at_line(line) else {
                continue;
            };
            let ids: Vec<String> = {
                let meta = self.meta.borrow();
                start
                    .marks()
                    .into_iter()
                    .filter_map(|m| {
                        m.name()
                            .and_then(|n| n.strip_prefix("blk:").map(str::to_owned))
                    })
                    .filter(|id| meta.contains_key(id))
                    .collect()
            };
            match ids.split_first() {
                Some((_, extra)) => extra.iter().for_each(|id| self.remove_id(id)),
                None => self.new_line_id(line, LineMeta::body()),
            }
        }
    }

    /// Returns true if the buffer text changed so the line must be revisited.
    fn normalize_line(self: &Rc<Self>, line: i32) -> bool {
        let Some((start, end)) = self.line_bounds(line) else {
            return false;
        };
        let mut iter = start;
        let mut block_at = None;
        let mut markers = Vec::new();
        let mut formulas = Vec::new();
        while iter < end {
            if let Some(anchor) = iter.child_anchor() {
                match self.anchor_kind(&anchor) {
                    Some(AnchorKind::Block(_)) => block_at = Some(iter.offset()),
                    Some(AnchorKind::Marker(..)) => markers.push(iter.offset()),
                    Some(AnchorKind::Formula(view)) => formulas.push((iter.offset(), view)),
                    None => {}
                }
            }
            iter.forward_char();
        }
        let delete_char = |offset: i32| {
            let mut a = self.buffer.iter_at_offset(offset);
            let mut b = a;
            b.forward_char();
            self.buffer.delete(&mut a, &mut b);
        };

        // Block anchors are alone on their line.
        if let Some(offset) = block_at {
            if let Some(m) = markers.last() {
                delete_char(*m);
                return true;
            }
            if offset + 1 < end.offset() {
                let mut after = self.buffer.iter_at_offset(offset + 1);
                self.buffer.insert(&mut after, "\n");
                return true;
            }
            if offset > start.offset() {
                let mut before = self.buffer.iter_at_offset(offset);
                self.buffer.insert(&mut before, "\n");
                return true;
            }
            self.apply_line_tags(line, LineMeta::body(), false);
            return false;
        }

        let meta = self.line_meta(line);
        let font_px = self.font_px(meta.style);
        let mut line_end = end;
        line_end.forward_char();
        for tag in self.rise_tags.borrow().values() {
            self.buffer.remove_tag(tag, &start, &line_end);
        }
        for (offset, view) in formulas {
            view.set_font_px(font_px);
            let descent = view.descent();
            if descent > 0 {
                let tag = self.rise_tag(descent);
                let a = self.buffer.iter_at_offset(offset);
                let b = self.buffer.iter_at_offset(offset + 1);
                self.buffer.apply_tag(&tag, &a, &b);
            }
        }
        // Markers: exactly one, of the right kind, at the start of list lines.
        for m in markers.iter().rev() {
            let at_start = *m == start.offset();
            let kind_ok = matches!(
                self.buffer.iter_at_offset(*m).child_anchor().and_then(|a| self.anchor_kind(&a)),
                Some(AnchorKind::Marker(s, _)) if marker_class(s) == marker_class(meta.style)
            );
            if !(meta.style.is_list() && at_start && kind_ok) {
                delete_char(*m);
                return true;
            }
        }
        if meta.style.is_list() && markers.is_empty() {
            let id = self.line_id(line);
            let mut at = self.buffer.iter_at_line(line).unwrap();
            let anchor = self.buffer.create_child_anchor(&mut at);
            // Inserting at the line start moved nothing (left gravity), but keep the id at the start.
            if let Some(id) = id {
                let mark = self.buffer.mark(&format!("blk:{id}")).unwrap();
                self.buffer
                    .move_mark(&mark, &self.buffer.iter_at_line(line).unwrap());
            }
            let widget = self.marker_widget(meta.style);
            self.view.add_child_at_anchor(&widget, &anchor);
            widget.set_sensitive(self.view.is_editable());
            self.anchors
                .borrow_mut()
                .push((anchor, AnchorKind::Marker(meta.style, widget)));
            return true;
        }
        self.apply_line_tags(line, meta, true);
        if meta.style == BlockStyle::Checklist
            && let Some(check) = self
                .buffer
                .iter_at_line(line)
                .and_then(|i| i.child_anchor())
                .and_then(|a| self.anchor_kind(&a))
                .and_then(|k| {
                    if let AnchorKind::Marker(_, w) = k {
                        w.downcast::<gtk::CheckButton>().ok()
                    } else {
                        None
                    }
                })
            && check.is_active() != meta.checked
        {
            check.set_active(meta.checked);
        }
        false
    }

    /// Display tags of a line: paragraph style, indent and checked state over the whole line
    /// including its newline.
    fn apply_line_tags(&self, line: i32, meta: LineMeta, text_line: bool) {
        let Some((s, mut e)) = self.line_bounds(line) else {
            return;
        };
        e.forward_char();
        for style in BlockStyle::ALL {
            self.buffer
                .remove_tag(&self.tag(&style_tag_name(*style)), &s, &e);
        }
        for n in 1..=MAX_INDENT {
            self.buffer
                .remove_tag(&self.tag(&format!("ind:{n}")), &s, &e);
        }
        for n in 0..=MAX_INDENT {
            self.buffer
                .remove_tag(&self.tag(&format!("hang:{n}")), &s, &e);
        }
        self.buffer.remove_tag(&self.tag("checked"), &s, &e);
        self.buffer.remove_tag(&self.tag("autolink"), &s, &e);
        if !text_line {
            return;
        }
        for (start, end, _) in self.detected_links(line) {
            self.buffer.apply_tag(
                &self.tag("autolink"),
                &self.buffer.iter_at_offset(start),
                &self.buffer.iter_at_offset(end),
            );
        }
        self.buffer
            .apply_tag(&self.tag(&style_tag_name(meta.style)), &s, &e);
        if meta.style.is_list() {
            self.buffer
                .apply_tag(&self.tag(&format!("hang:{}", meta.indent)), &s, &e);
        } else if meta.indent > 0 {
            self.buffer
                .apply_tag(&self.tag(&format!("ind:{}", meta.indent)), &s, &e);
        }
        if meta.style == BlockStyle::Checklist && meta.checked {
            self.buffer.apply_tag(&self.tag("checked"), &s, &e);
        }
    }

    /// Tags code lines (consecutive ones form one block, its first and last line get the space
    /// for the box) and formula lines.
    fn update_line_displays(&self) {
        let displays: Vec<LineDisplay> = (0..self.buffer.line_count())
            .map(|line| {
                if self.block_anchor_on_line(line).is_some() {
                    LineDisplay::Normal
                } else {
                    line_display(self.line_meta(line).style, &self.line_rich_text(line))
                }
            })
            .collect();
        let tags = ["code-block", "code-first", "code-last", "formula-line"].map(|n| self.tag(n));
        let code = |line: usize| displays.get(line) == Some(&LineDisplay::Code);
        for (line, display) in displays.iter().enumerate() {
            let Some((s, mut e)) = self.line_bounds(line as i32) else {
                continue;
            };
            e.forward_char();
            let wanted = [
                code(line),
                code(line) && (line == 0 || !code(line - 1)),
                code(line) && !code(line + 1),
                *display == LineDisplay::Formula,
            ];
            for (tag, on) in tags.iter().zip(wanted) {
                if on {
                    self.buffer.apply_tag(tag, &s, &e);
                } else {
                    self.buffer.remove_tag(tag, &s, &e);
                }
            }
        }
    }

    /// Draws a box with rounded corners behind each code block, across the text width (in
    /// buffer coordinates, below the text).
    fn snapshot_code_blocks(&self, snapshot: &gtk::Snapshot) {
        let tag = self.tag("code-block");
        let mut iter = self.buffer.start_iter();
        if !iter.starts_tag(Some(&tag)) && !iter.forward_to_tag_toggle(Some(&tag)) {
            return;
        }
        let visible = self.view.visible_rect();
        let left = PAGE_MARGIN as f32;
        let width = (self.view.width() as f32 - 2.0 * left).max(0.0);
        loop {
            let start = iter;
            iter.forward_to_tag_toggle(Some(&tag));
            // The last character of the block (the newline of its last line).
            let mut last = iter;
            last.backward_char();
            let (top, _) = self.view.line_yrange(&start);
            let (y, height) = self.view.line_yrange(&last);
            let (top, bottom) = (top + CODE_GAP, y + height - CODE_GAP);
            if bottom > visible.y() && top < visible.y() + visible.height() {
                let rect = gtk::graphene::Rect::new(left, top as f32, width, (bottom - top) as f32);
                snapshot.push_rounded_clip(&gtk::gsk::RoundedRect::from_rect(rect, 6.0));
                snapshot.append_color(&code_background(), &rect);
                snapshot.pop();
            }
            if !iter.forward_to_tag_toggle(Some(&tag)) {
                break;
            }
        }
    }

    fn update_numbers(&self) {
        let mut blocks = Vec::new();
        let mut markers = Vec::new();
        for line in 0..self.buffer.line_count() {
            if self.block_anchor_on_line(line).is_some() {
                blocks.push(Block::Divider(DividerBlock { id: String::new() }));
                markers.push(None);
                continue;
            }
            let meta = self.line_meta(line);
            let mut block = TextBlock::new(meta.style, RichText::default());
            block.indent = meta.indent;
            blocks.push(Block::Text(block));
            let marker = self
                .buffer
                .iter_at_line(line)
                .and_then(|i| i.child_anchor())
                .and_then(|a| self.anchor_kind(&a));
            markers.push(marker.map(|m| (m, meta.indent)));
        }
        for (number, marker) in list_numbers(&blocks).into_iter().zip(markers) {
            if let (Some(n), Some((AnchorKind::Marker(BlockStyle::Numbered, w), indent))) =
                (number, marker)
                && let Some(label) = w.downcast_ref::<gtk::Label>()
            {
                let text = number_label(n, indent);
                if label.text() != text {
                    label.set_text(&text);
                }
            }
        }
    }

    // endregion

    // region Editing signals

    fn connect_signals(self: &Rc<Self>) {
        self.connect_paste();
        // Our history instead of the text view's own undo (which is off).
        let shortcuts = gtk::ShortcutController::new();
        shortcuts.set_propagation_phase(gtk::PropagationPhase::Capture);
        for (trigger, redo) in [
            ("<Control>z", false),
            ("<Control><Shift>z", true),
            ("<Control>y", true),
        ] {
            let this = Rc::downgrade(self);
            shortcuts.add_shortcut(gtk::Shortcut::new(
                gtk::ShortcutTrigger::parse_string(trigger),
                Some(gtk::CallbackAction::new(move |_, _| {
                    if let Some(this) = this.upgrade() {
                        if redo { this.redo() } else { this.undo() }
                    }
                    glib::Propagation::Stop
                })),
            ));
        }
        self.view.add_controller(shortcuts);
        // The slash menu's keys come first.
        let slash_keys = gtk::EventControllerKey::new();
        slash_keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let this = Rc::downgrade(self);
        slash_keys.connect_key_pressed(move |_, key, _, _| match this.upgrade() {
            Some(this) if this.slash_key(key) => glib::Propagation::Stop,
            _ => glib::Propagation::Proceed,
        });
        self.view.add_controller(slash_keys);
        let this = Rc::downgrade(self);
        self.slash.connect_choose(move |command| {
            if let Some(this) = this.upgrade() {
                this.apply_slash(command);
            }
        });
        let focus = gtk::EventControllerFocus::new();
        let this = Rc::downgrade(self);
        focus.connect_leave(move |_| {
            if let Some(this) = this.upgrade() {
                this.slash.hide();
            }
        });
        self.view.add_controller(focus);
        let this = Rc::downgrade(self);
        self.buffer.connect_insert_text(move |buffer, iter, text| {
            let Some(this) = this.upgrade() else { return };
            if !this.busy.get() {
                this.before_insert(buffer, iter, text);
            }
        });
        let this = Rc::downgrade(self);
        self.buffer.connect_delete_range(move |_, start, end| {
            let Some(this) = this.upgrade() else { return };
            this.detach_widgets(start, end);
            if this.busy.get() {
                return;
            }
            // Backspace right after a list marker removes the list style (like Apple Notes).
            if end.offset() - start.offset() == 1
                && let Some(anchor) = start.child_anchor()
                && matches!(this.anchor_kind(&anchor), Some(AnchorKind::Marker(..)))
            {
                *this.pending_unlist.borrow_mut() =
                    Some(this.buffer.create_mark(None, start, true));
            }
        });
        // Post-processing after the user action, when no iterators are outstanding.
        let this = Rc::downgrade(self);
        self.buffer.connect_end_user_action(move |_| {
            let Some(this) = this.upgrade() else { return };
            if !this.busy.get() && !this.loading.get() {
                this.after_user_action();
            }
        });
        let this = Rc::downgrade(self);
        self.buffer.connect_mark_set(move |_, _, mark| {
            let Some(this) = this.upgrade() else { return };
            if !this.inserting.get() && !this.busy.get() && mark.name().as_deref() == Some("insert")
            {
                *this.pending_marks.borrow_mut() = None;
                this.notify_state();
            }
        });

        // A click on a link opens it (unless the click made a selection); links show a hand
        // cursor.
        let click = gtk::GestureClick::new();
        let this = Rc::downgrade(self);
        click.connect_released(move |gesture, n_press, x, y| {
            let Some(this) = this.upgrade() else { return };
            if n_press != 1
                || this.buffer.has_selection()
                || gesture.current_button() != gdk::BUTTON_PRIMARY
            {
                return;
            }
            if let Some(url) = this.link_at_point(x, y) {
                this.host.open_link(&url);
            }
        });
        self.view.add_controller(click);
        let motion = gtk::EventControllerMotion::new();
        let this = Rc::downgrade(self);
        motion.connect_motion(move |_, x, y| {
            let Some(this) = this.upgrade() else { return };
            let cursor = if this.link_at_point(x, y).is_some() {
                "pointer"
            } else {
                "text"
            };
            this.view.set_cursor_from_name(Some(cursor));
        });
        self.view.add_controller(motion);

        // Scrolling up at the very top reveals the dates; scrolling down hides them.
        let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
        let this = Rc::downgrade(self);
        scroll.connect_scroll(move |_, _, dy| {
            let Some(this) = this.upgrade() else {
                return glib::Propagation::Proceed;
            };
            let at_top = this.scroller.vadjustment().value() <= 0.0;
            if dy < 0.0 && at_top && !this.dates.text().is_empty() {
                this.dates_revealer.set_reveal_child(true);
            } else if dy > 0.0 && this.dates_revealer.reveals_child() {
                this.dates_revealer.set_reveal_child(false);
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        self.scroller.add_controller(scroll);

        // Tab / Shift+Tab indent list items and quotes.
        let keys = gtk::EventControllerKey::new();
        let this = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, state| {
            let Some(this) = this.upgrade() else {
                return glib::Propagation::Proceed;
            };
            // Alt+Up / Alt+Down move a list item with its children (like moving lines in code
            // editors); the right-click menu offers the same.
            if this.view.is_editable()
                && state.contains(gdk::ModifierType::ALT_MASK)
                && matches!(key, gdk::Key::Up | gdk::Key::Down)
                && this.line_meta(this.cursor_line()).style.is_list()
            {
                this.move_list_item(key == gdk::Key::Up);
                return glib::Propagation::Stop;
            }
            if this.view.is_editable() && (key == gdk::Key::Tab || key == gdk::Key::ISO_Left_Tab) {
                let style = this.line_meta(this.cursor_line()).style;
                if style.is_list() || style == BlockStyle::Quote {
                    let back = state.contains(gdk::ModifierType::SHIFT_MASK)
                        || key == gdk::Key::ISO_Left_Tab;
                    this.indent(if back { -1 } else { 1 });
                    return glib::Propagation::Stop;
                }
            }
            glib::Propagation::Proceed
        });
        self.view.add_controller(keys);
        self.add_list_menu();
    }

    /// "Move Item Up" / "Move Item Down" in the text's right-click menu, enabled where the list
    /// item at the cursor can move.
    fn add_list_menu(self: &Rc<Self>) {
        let actions = gtk::gio::SimpleActionGroup::new();
        let mut moves = Vec::new();
        for (name, up) in [("move-up", true), ("move-down", false)] {
            let action = gtk::gio::SimpleAction::new(name, None);
            let this = Rc::downgrade(self);
            action.connect_activate(move |_, _| {
                if let Some(this) = this.upgrade() {
                    this.move_list_item(up);
                }
            });
            actions.add_action(&action);
            moves.push((action, up));
        }
        self.view.insert_action_group("list", Some(&actions));
        let menu = gtk::gio::Menu::new();
        let section = gtk::gio::Menu::new();
        for (label, action, accel) in [
            ("Move Item _Up", "list.move-up", "<Alt>Up"),
            ("Move Item _Down", "list.move-down", "<Alt>Down"),
        ] {
            let item = gtk::gio::MenuItem::new(Some(label), Some(action));
            item.set_attribute_value("accel", Some(&accel.to_variant()));
            section.append_item(&item);
        }
        menu.append_section(None, &section);
        self.view.set_extra_menu(Some(&menu));
        let this = Rc::downgrade(self);
        self.buffer.connect_cursor_position_notify(move |_| {
            let Some(this) = this.upgrade() else { return };
            if this.busy.get() {
                return;
            }
            for (action, up) in &moves {
                action.set_enabled(this.view.is_editable() && this.can_move_list_item(*up));
            }
        });
    }

    fn before_insert(
        self: &Rc<Self>,
        buffer: &gtk::TextBuffer,
        iter: &mut gtk::TextIter,
        text: &str,
    ) {
        let line = iter.line();
        // Never type into a block line: add a new line next to it instead.
        if self.block_anchor_on_line(line).is_some() {
            buffer.stop_signal_emission_by_name("insert-text");
            let (offset, at_start, text) = (iter.offset(), iter.starts_line(), text.to_owned());
            let this = self.clone();
            glib::idle_add_local_once(move || {
                let mut at = this.buffer.iter_at_offset(offset);
                let insert = if at_start {
                    format!("{text}\n")
                } else {
                    format!("\n{text}")
                };
                this.buffer.begin_user_action();
                this.buffer.insert(&mut at, &insert);
                this.buffer.end_user_action();
            });
            return;
        }
        // Text goes after the list marker, never before it: moving the insert position does not
        // change the buffer, so it is allowed here.
        if iter.starts_line()
            && iter
                .child_anchor()
                .is_some_and(|a| matches!(self.anchor_kind(&a), Some(AnchorKind::Marker(..))))
        {
            iter.forward_char();
        }
        // Enter on an empty list item ends the list instead of adding an item. Only the line's
        // properties change here; the marker is removed when the user action ends.
        if text == "\n" {
            let meta = self.line_meta(line);
            if meta.style.is_list() && self.line_rich_text(line).text.is_empty() {
                buffer.stop_signal_emission_by_name("insert-text");
                self.set_line_meta(
                    line,
                    LineMeta {
                        style: BlockStyle::Body,
                        indent: 0,
                        ..meta
                    },
                );
                return;
            }
        }
        self.inserting.set(true);
        let at_line_start = iter.starts_line()
            || (iter.line_offset() == 1 && {
                let mut before = *iter;
                before.backward_char();
                before.child_anchor().is_some()
            });
        *self.pending_insert.borrow_mut() = Some((
            buffer.create_mark(None, iter, true),
            text.chars().count() as i32,
            text.to_owned(),
            at_line_start,
        ));
    }

    fn after_user_action(self: &Rc<Self>) {
        let pending = self.pending_insert.borrow_mut().take();
        let unlist = self.pending_unlist.borrow_mut().take();
        if pending.is_none() && unlist.is_none() {
            // Deletions and other edits still need normalizing.
            self.busy.set(true);
            self.normalize();
            self.busy.set(false);
            self.inserting.set(false);
            self.notify();
            return;
        }
        self.busy.set(true);
        if let Some(mark) = unlist {
            let line = self.buffer.iter_at_mark(&mark).line();
            self.buffer.delete_mark(&mark);
            self.set_line_meta(
                line,
                LineMeta {
                    style: BlockStyle::Body,
                    indent: 0,
                    ..self.line_meta(line)
                },
            );
        }
        if let Some((mark, len, text, at_line_start)) = pending {
            let start = self.buffer.iter_at_mark(&mark);
            self.buffer.delete_mark(&mark);
            let start_offset = start.offset();
            let first_line = start.line();
            self.apply_typing_marks(start_offset, start_offset + len);
            let new_lines = text.matches('\n').count() as i32;
            if new_lines > 0 {
                self.assign_new_lines(
                    first_line,
                    new_lines,
                    at_line_start && text.starts_with('\n'),
                );
            }
            if text == " " {
                self.apply_markdown_shortcut(start_offset + 1);
            }
        }
        self.normalize();
        self.busy.set(false);
        self.inserting.set(false);
        self.notify();
    }

    /// Ids and styles for lines created by typing `\n`. A line created with Enter continues
    /// lists, quotes and code; other styles continue as body text. Enter at the very start of a
    /// line pushes the whole block down, so it keeps its id and style.
    fn assign_new_lines(&self, first_line: i32, count: i32, pushed_down: bool) {
        let origin = self.line_meta(first_line);
        let continued = if origin.style.continues_on_enter() {
            LineMeta::with_style(origin.style, origin.indent)
        } else {
            LineMeta::body()
        };
        if pushed_down {
            // The id mark (left gravity) stayed on the new empty line above: move it down.
            if let Some(id) = self.line_id(first_line) {
                let target = self.buffer.iter_at_line(first_line + count).unwrap();
                let mark = self.buffer.mark(&format!("blk:{id}")).unwrap();
                self.buffer.move_mark(&mark, &target);
            }
            for line in first_line..first_line + count {
                self.new_line_id(line, continued);
            }
        } else {
            for line in first_line + 1..=first_line + count {
                if let Some(id) = self.line_id(line) {
                    self.remove_id(&id);
                }
                self.new_line_id(line, continued);
            }
        }
    }

    fn notify(&self) {
        if self.loading.get() {
            return;
        }
        if let Some(f) = self.on_change.borrow().as_ref() {
            f();
        }
        self.schedule_record();
        self.notify_state();
    }

    /// Inserted text gets the marks of the character before it (links and mentions do not
    /// grow), or the marks toggled with an empty selection.
    fn apply_typing_marks(&self, start: i32, end: i32) {
        let s = self.buffer.iter_at_offset(start);
        let e = self.buffer.iter_at_offset(end);
        let marks = match self.pending_marks.borrow_mut().take() {
            Some(marks) => marks,
            None => {
                let mut before = s;
                if before.starts_line() || !before.backward_char() || before.char() == OBJECT {
                    Vec::new()
                } else {
                    Self::marks_of(&before.tags())
                        .into_iter()
                        .filter(|(mark, value)| {
                            !ATOMIC.contains(mark)
                                || e.has_tag(&self.mark_tag(*mark, value.as_deref()))
                        })
                        .collect()
                }
            }
        };
        for tag in Self::tags_in(&s, &e) {
            if tag.name().is_some_and(|n| n.starts_with("m:")) {
                self.buffer.remove_tag(&tag, &s, &e);
            }
        }
        for (mark, value) in marks {
            self.buffer
                .apply_tag(&self.mark_tag(mark, value.as_deref()), &s, &e);
        }
    }

    fn tags_in(start: &gtk::TextIter, end: &gtk::TextIter) -> Vec<gtk::TextTag> {
        let mut tags: Vec<gtk::TextTag> = Vec::new();
        let mut iter = *start;
        while iter < *end {
            for tag in iter.tags() {
                if !tags.contains(&tag) {
                    tags.push(tag);
                }
            }
            iter.forward_char();
        }
        tags
    }

    /// `- `, `[] `, `1. `, `# ` … at the start of a body line turn it into that style.
    fn apply_markdown_shortcut(&self, cursor: i32) {
        let iter = self.buffer.iter_at_offset(cursor);
        let line = iter.line();
        let meta = self.line_meta(line);
        if meta.style != BlockStyle::Body {
            return;
        }
        let start = self.buffer.iter_at_line(line).unwrap();
        let prefix = self.buffer.text(&start, &iter, false).to_string();
        if let Some((len, style)) = match_markdown_shortcut(&prefix)
            && len == prefix.chars().count()
        {
            let mut s = start;
            let mut e = iter;
            self.buffer.delete(&mut s, &mut e);
            self.set_line_meta(line, LineMeta::with_style(style, 0));
        }
    }

    // endregion

    // region Commands

    fn selected_lines(&self) -> (i32, i32) {
        match self.buffer.selection_bounds() {
            Some((s, e)) => {
                let last = if e.starts_line() && e.line() > s.line() {
                    e.line() - 1
                } else {
                    e.line()
                };
                (s.line(), last)
            }
            None => {
                let l = self.cursor_line();
                (l, l)
            }
        }
    }

    /// Runs a programmatic edit as one undoable user action, then normalizes and saves.
    fn edit(self: &Rc<Self>, f: impl FnOnce(&Rc<Self>)) {
        if !self.view.is_editable() {
            return;
        }
        self.busy.set(true);
        self.buffer.begin_user_action();
        f(self);
        self.normalize();
        self.buffer.end_user_action();
        self.busy.set(false);
        self.notify();
    }

    fn set_styles(self: &Rc<Self>, first: i32, last: i32, style: BlockStyle) {
        self.edit(|this| {
            for line in first..=last {
                if this.block_anchor_on_line(line).is_none() {
                    let meta = this.line_meta(line);
                    this.set_line_meta(
                        line,
                        LineMeta {
                            checked: meta.checked,
                            ..LineMeta::with_style(style, meta.indent)
                        },
                    );
                }
            }
        });
    }

    /// Sets the paragraph style of the selected lines.
    pub fn set_style(self: &Rc<Self>, style: BlockStyle) {
        let (first, last) = self.selected_lines();
        self.set_styles(first, last, style);
    }

    /// Turns the selected lines into a list of `style`, or back into body text if they all are.
    pub fn toggle_list(self: &Rc<Self>, style: BlockStyle) {
        let (first, last) = self.selected_lines();
        let all = (first..=last).all(|l| self.line_meta(l).style == style);
        self.set_styles(first, last, if all { BlockStyle::Body } else { style });
    }

    pub fn indent(self: &Rc<Self>, delta: i32) {
        let (first, last) = self.selected_lines();
        self.edit(|this| {
            for line in first..=last {
                let meta = this.line_meta(line);
                if meta.style.is_list() || meta.style == BlockStyle::Quote {
                    this.set_line_meta(
                        line,
                        LineMeta {
                            indent: (meta.indent + delta).clamp(0, MAX_INDENT),
                            ..meta
                        },
                    );
                }
            }
        });
    }

    /// Bold, italic … on the selection; with an empty selection for the next typed text.
    pub fn toggle_mark(self: &Rc<Self>, mark: Mark) {
        let Some((s, e)) = self.buffer.selection_bounds() else {
            let cursor = self.buffer.iter_at_mark(&self.buffer.get_insert());
            let mut current = self.pending_marks.borrow().clone().unwrap_or_else(|| {
                let mut before = cursor;
                if before.starts_line() || !before.backward_char() {
                    Vec::new()
                } else {
                    Self::marks_of(&before.tags())
                }
            });
            if let Some(pos) = current.iter().position(|(m, _)| *m == mark) {
                current.remove(pos);
            } else {
                current.push((mark, None));
            }
            *self.pending_marks.borrow_mut() = Some(current);
            self.notify_state();
            return;
        };
        let tag = self.mark_tag(mark, None);
        let mut all = true;
        let mut iter = s;
        while iter < e {
            if iter.char() != '\n' && iter.char() != OBJECT && !iter.has_tag(&tag) {
                all = false;
                break;
            }
            iter.forward_char();
        }
        let (so, eo) = (s.offset(), e.offset());
        self.edit(|this| {
            let (s, e) = (
                this.buffer.iter_at_offset(so),
                this.buffer.iter_at_offset(eo),
            );
            if all {
                this.buffer.remove_tag(&tag, &s, &e);
            } else {
                this.buffer.apply_tag(&tag, &s, &e);
            }
        });
    }

    /// Removes all inline formatting (bold, links …) from the selection.
    pub fn clear_formatting(self: &Rc<Self>) {
        let Some((s, e)) = self.buffer.selection_bounds() else {
            *self.pending_marks.borrow_mut() = Some(Vec::new());
            self.notify_state();
            return;
        };
        let (so, eo) = (s.offset(), e.offset());
        self.edit(|this| {
            let (s, e) = (
                this.buffer.iter_at_offset(so),
                this.buffer.iter_at_offset(eo),
            );
            for tag in Self::tags_in(&s, &e) {
                if tag.name().is_some_and(|n| n.starts_with("m:")) {
                    this.buffer.remove_tag(&tag, &s, &e);
                }
            }
        });
    }

    /// The URL of the link under a point of the view (widget coordinates).
    fn link_at_point(&self, x: f64, y: f64) -> Option<String> {
        let (bx, by) =
            self.view
                .window_to_buffer_coords(gtk::TextWindowType::Widget, x as i32, y as i32);
        let iter = self.view.iter_at_location(bx, by)?;
        // Only when the pointer is really over the character, not beside the line's end.
        let location = self.view.iter_location(&iter);
        if bx < location.x() || bx > location.x() + location.width().max(1) {
            return None;
        }
        self.link_at_iter(&iter)
    }

    /// The URL of a link mark at `iter`, or of an address typed as plain text.
    fn link_at_iter(&self, iter: &gtk::TextIter) -> Option<String> {
        Self::marks_of(&iter.tags())
            .into_iter()
            .find_map(|(mark, value)| if mark == Mark::Link { value } else { None })
            .or_else(|| {
                let offset = iter.offset();
                self.detected_links(iter.line())
                    .into_iter()
                    .find(|(start, end, _)| (*start..*end).contains(&offset))
                    .map(|(_, _, url)| url)
            })
    }

    /// Web addresses in the line's text as buffer offsets (`start`, `end`) and the URL to open.
    fn detected_links(&self, line: i32) -> Vec<(i32, i32, String)> {
        let Some((start, end)) = self.line_bounds(line) else {
            return Vec::new();
        };
        let text = self.buffer.slice(&start, &end, true);
        let links = opennotes_app::opennotes_core::links::detect_links(&text);
        if links.is_empty() {
            return Vec::new();
        }
        // The core counts UTF-16 units; the buffer counts characters.
        let mut char_at = Vec::with_capacity(text.len() + 1);
        for (i, c) in text.chars().enumerate() {
            char_at.extend(std::iter::repeat_n(i as i32, c.len_utf16()));
        }
        char_at.push(text.chars().count() as i32);
        links
            .into_iter()
            .map(|l| {
                (
                    start.offset() + char_at[l.start],
                    start.offset() + char_at[l.end],
                    l.url,
                )
            })
            .collect()
    }

    /// The URL of the link at the cursor or selection start, if any.
    pub fn link_at_cursor(&self) -> Option<String> {
        let iter = match self.buffer.selection_bounds() {
            Some((s, _)) => s,
            None => self.buffer.iter_at_mark(&self.buffer.get_insert()),
        };
        Self::marks_of(&iter.tags())
            .into_iter()
            .find(|(m, _)| *m == Mark::Link)
            .and_then(|(_, v)| v)
    }

    /// Pastes plain text with its addresses cleaned ("Cleanup links"); without the setting GTK
    /// pastes on its own.
    fn connect_paste(self: &Rc<Self>) {
        let this = Rc::downgrade(self);
        self.view.connect_paste_clipboard(move |view| {
            let Some(this) = this.upgrade() else { return };
            if !this.clean_links.get() {
                return;
            }
            view.stop_signal_emission_by_name("paste-clipboard");
            let weak = Rc::downgrade(&this);
            view.clipboard()
                .read_text_async(None::<&gtk::gio::Cancellable>, move |text| {
                    let (Some(this), Ok(Some(text))) = (weak.upgrade(), text) else {
                        return;
                    };
                    let cleaned = opennotes_app::opennotes_core::links::clean_links_in_text(&text);
                    let editable = this.view.is_editable();
                    this.buffer.begin_user_action();
                    this.buffer.delete_selection(true, editable);
                    this.buffer.insert_interactive_at_cursor(&cleaned, editable);
                    this.buffer.end_user_action();
                    this.view.scroll_mark_onscreen(&this.buffer.get_insert());
                });
        });
    }

    pub fn has_selection(&self) -> bool {
        self.buffer.has_selection()
    }

    /// Links the selection to `url` (empty removes links).
    pub fn set_link(self: &Rc<Self>, url: &str) {
        let Some((s, e)) = self.buffer.selection_bounds() else {
            return;
        };
        let (so, eo) = (s.offset(), e.offset());
        let url = url.trim().to_owned();
        self.edit(|this| {
            let (s, e) = (
                this.buffer.iter_at_offset(so),
                this.buffer.iter_at_offset(eo),
            );
            for tag in Self::tags_in(&s, &e) {
                if tag
                    .name()
                    .and_then(|n| parse_mark_tag(&n))
                    .is_some_and(|(m, _)| m == Mark::Link)
                {
                    this.buffer.remove_tag(&tag, &s, &e);
                }
            }
            if !url.is_empty() {
                this.buffer
                    .apply_tag(&this.mark_tag(Mark::Link, Some(&url)), &s, &e);
            }
        });
    }

    /// Inserts a block (attachment, divider, table) on its own line, as on Android: an empty
    /// line (other than a title) becomes the block, a cursor inside a line splits it, at the
    /// start of a line the block goes before it, otherwise after it. An empty body line to
    /// continue typing follows only when the block ends the note.
    pub fn insert_block(self: &Rc<Self>, block: Block) {
        let cursor = self.buffer.iter_at_mark(&self.buffer.get_insert()).offset();
        let line = self.cursor_line();
        self.edit(|this| {
            let (start, end) = this.line_bounds(line).unwrap();
            let text_line = this.block_anchor_on_line(line).is_none();
            let meta = this.line_meta(line);
            let marker = start
                .child_anchor()
                .and_then(|a| this.anchor_kind(&a))
                .is_some_and(|k| matches!(k, AnchorKind::Marker(..)));
            let text_start = start.offset() + i32::from(marker);
            let block_start = if text_line
                && meta.style != BlockStyle::Title
                && this.line_rich_text(line).text.is_empty()
            {
                // The empty line goes; the block gets a new id (a block never changes type).
                if let Some(id) = this.line_id(line) {
                    this.remove_id(&id);
                }
                let (mut s, mut e) = (start, end);
                this.buffer.delete(&mut s, &mut e);
                s.offset()
            } else if text_line && cursor > text_start && cursor < end.offset() {
                let mut at = this.buffer.iter_at_offset(cursor);
                this.buffer.insert(&mut at, "\n\n");
                this.new_line_id(line + 2, LineMeta::with_style(meta.style, meta.indent));
                cursor + 1
            } else if text_line && cursor <= text_start && text_start < end.offset() {
                let id = this.line_id(line);
                let mut at = start;
                this.buffer.insert(&mut at, "\n");
                // The id stays with the text, now on the next line.
                if let Some(mark) = id.and_then(|id| this.buffer.mark(&format!("blk:{id}"))) {
                    this.buffer
                        .move_mark(&mark, &this.buffer.iter_at_line(line + 1).unwrap());
                }
                start.offset()
            } else {
                let mut at = end;
                this.buffer.insert(&mut at, "\n");
                at.offset()
            };
            let mut at = this.buffer.iter_at_offset(block_start);
            this.insert_block_anchor(&mut at, block);
            let mut after = this.buffer.iter_at_offset(block_start + 1);
            if after.is_end() {
                this.buffer.insert(&mut after, "\n");
            }
            this.normalize_ids();
            this.buffer
                .place_cursor(&this.buffer.iter_at_offset(block_start + 2));
        });
    }

    // endregion

    // region Test helpers

    /// Types `text` at the cursor as if entered with the keyboard (for tests).
    #[doc(hidden)]
    /// The slash menu's commands while it shows, and a key for it (for tests).
    #[doc(hidden)]
    pub fn test_slash_menu(&self) -> Vec<&'static str> {
        self.slash.test_shown()
    }

    #[doc(hidden)]
    pub fn test_slash_key(self: &Rc<Self>, key: gdk::Key) -> bool {
        self.slash_key(key)
    }

    #[doc(hidden)]
    pub fn test_slash_snapshot(&self, path: &std::path::Path) {
        self.slash.test_snapshot(path);
    }

    /// The style of the cursor's line (for tests).
    #[doc(hidden)]
    pub fn test_cursor_style(&self) -> BlockStyle {
        self.current_style()
    }

    pub fn type_text(&self, text: &str) {
        self.buffer.begin_user_action();
        self.buffer.insert_interactive_at_cursor(text, true);
        self.buffer.end_user_action();
    }

    /// Scrolls to the end of the note (for tests).
    #[doc(hidden)]
    pub fn scroll_to_end(&self) {
        let adjustment = self.scroller.vadjustment();
        adjustment.set_value(adjustment.upper() - adjustment.page_size());
    }

    /// Replaces the image block with the same id (for tests).
    #[doc(hidden)]
    pub fn test_replace_image(self: &Rc<Self>, block: AttachmentBlock) {
        // Block ids live on the lines (`document` reads them from there).
        let image = self
            .images
            .borrow()
            .iter()
            .find(|image| {
                let line = self.buffer.iter_at_child_anchor(&image.anchor).line();
                self.line_id(line).as_deref() == Some(block.id.as_str())
            })
            .cloned();
        if let Some(image) = image {
            self.set_attachment_block(&image.anchor, block);
            self.size_image(&image);
            self.load_image(&image);
            self.notify();
        }
    }

    /// Types into a cell of the first table (for tests).
    #[doc(hidden)]
    pub fn set_table_cell(&self, row: usize, column: usize, text: &str) {
        let Some(widget) = self
            .tables
            .borrow()
            .first()
            .map(|(_, w)| w.clone().upcast::<gtk::Widget>())
        else {
            return;
        };
        let mut entries = Vec::new();
        let mut stack = vec![widget];
        while let Some(w) = stack.pop() {
            if let Ok(entry) = w.clone().downcast::<gtk::Entry>() {
                entries.push(entry);
            }
            let mut child = w.last_child();
            while let Some(c) = child {
                child = c.prev_sibling();
                stack.push(c);
            }
        }
        // Grid children are visited in insertion order: row by row.
        let columns = self.table_block_count_columns();
        if let Some(entry) = entries.get(row * columns + column) {
            entry.set_text(text);
        }
    }

    fn table_block_count_columns(&self) -> usize {
        self.anchors
            .borrow()
            .iter()
            .find_map(|(_, k)| {
                if let AnchorKind::Block(Block::Table(t)) = k {
                    Some(t.column_count().max(1))
                } else {
                    None
                }
            })
            .unwrap_or(1)
    }

    /// Focuses a cell of the first table (for tests).
    #[doc(hidden)]
    pub fn focus_table_cell(&self, row: usize, column: usize) {
        let Some(widget) = self
            .tables
            .borrow()
            .first()
            .map(|(_, w)| w.clone().upcast::<gtk::Widget>())
        else {
            return;
        };
        let grid = widget.first_child().and_downcast::<gtk::Grid>();
        if let Some(cell) = grid
            .and_then(|g| g.child_at(column as i32, row as i32))
            .and_downcast::<gtk::Entry>()
        {
            cell.grab_focus_without_selecting();
        }
    }

    /// Selects the first occurrence of `text` (for tests).
    #[doc(hidden)]
    pub fn select_text(&self, text: &str) {
        let start = self.buffer.start_iter();
        if let Some((s, e)) = start.forward_search(text, gtk::TextSearchFlags::empty(), None) {
            self.buffer.select_range(&s, &e);
        }
    }

    /// The link a click in the middle of `text` would open (for tests).
    #[doc(hidden)]
    pub fn link_at_text(&self, text: &str) -> Option<String> {
        let (s, _) =
            self.buffer
                .start_iter()
                .forward_search(text, gtk::TextSearchFlags::empty(), None)?;
        let mut middle = s;
        middle.forward_chars(text.chars().count() as i32 / 2);
        let rect = self.view.iter_location(&middle);
        let (x, y) = self.view.buffer_to_window_coords(
            gtk::TextWindowType::Widget,
            rect.x() + 1,
            rect.y() + rect.height() / 2,
        );
        self.link_at_point(x as f64, y as f64)
    }

    #[doc(hidden)]
    pub fn reveal_dates(&self) {
        self.dates_revealer.set_reveal_child(true);
    }

    #[doc(hidden)]
    pub fn test_cursor_line_text(&self) -> String {
        self.line_rich_text(self.cursor_line()).text
    }

    #[doc(hidden)]
    pub fn move_to_end(&self) {
        self.buffer.place_cursor(&self.buffer.end_iter());
    }

    /// Places the cursor at the start of the text of the line containing `text` (after a
    /// list marker) and presses Backspace (for tests).
    #[doc(hidden)]
    pub fn backspace_at_start_of(&self, text: &str) {
        for line in 0..self.buffer.line_count() {
            if self.line_rich_text(line).text == text {
                let mut iter = self.buffer.iter_at_line(line).unwrap();
                if iter.child_anchor().is_some() {
                    iter.forward_char();
                }
                self.buffer.place_cursor(&iter);
                self.buffer.backspace(&mut iter, true, true);
                return;
            }
        }
    }

    /// Clicks the checkbox of the line containing `text` (for tests).
    #[doc(hidden)]
    pub fn check_item(&self, text: &str) {
        for line in 0..self.buffer.line_count() {
            if self.line_rich_text(line).text == text {
                let kind = self
                    .buffer
                    .iter_at_line(line)
                    .and_then(|i| i.child_anchor())
                    .and_then(|a| self.anchor_kind(&a));
                if let Some(AnchorKind::Marker(_, w)) = kind
                    && let Some(check) = w.downcast_ref::<gtk::CheckButton>()
                {
                    // Only the first: with sorting on, the item moves to a later line.
                    check.set_active(!check.is_active());
                    return;
                }
            }
        }
    }

    // endregion
}
