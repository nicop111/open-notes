//! `NoteView`: the note editor's `GtkTextView` with a hook to draw behind the text (the boxes of
//! code blocks).

use std::cell::RefCell;

use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

/// Draws below the text, in buffer coordinates.
type Painter = Box<dyn Fn(&gtk::TextView, &gtk::Snapshot)>;

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct NoteView {
        pub below_text: RefCell<Option<Painter>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for NoteView {
        const NAME: &'static str = "OpenNotesNoteView";
        type Type = super::NoteView;
        type ParentType = gtk::TextView;
    }

    impl ObjectImpl for NoteView {}
    impl WidgetImpl for NoteView {}

    impl TextViewImpl for NoteView {
        fn snapshot_layer(&self, layer: gtk::TextViewLayer, snapshot: gtk::Snapshot) {
            if layer == gtk::TextViewLayer::BelowText
                && let Some(paint) = self.below_text.borrow().as_ref()
            {
                paint(self.obj().upcast_ref(), &snapshot);
            }
            self.parent_snapshot_layer(layer, snapshot);
        }
    }
}

glib::wrapper! {
    pub struct NoteView(ObjectSubclass<imp::NoteView>)
        @extends gtk::TextView, gtk::Widget,
        @implements gtk::Accessible, gtk::AccessibleText, gtk::Buildable, gtk::ConstraintTarget,
            gtk::Scrollable;
}

impl NoteView {
    pub fn new(buffer: &gtk::TextBuffer) -> NoteView {
        glib::Object::builder().property("buffer", buffer).build()
    }

    /// Sets what is drawn below the text.
    pub fn set_below_text(&self, paint: impl Fn(&gtk::TextView, &gtk::Snapshot) + 'static) {
        *self.imp().below_text.borrow_mut() = Some(Box::new(paint));
        self.queue_draw();
    }
}
