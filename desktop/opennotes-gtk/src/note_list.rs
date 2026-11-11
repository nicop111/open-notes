//! The notes column's list: a `GtkListView`, so only the rows on screen exist as widgets
//! (thousands of notes stay fast). The window owns what a row shows and does ([`Entry`] in,
//! a widget out through the `build_row` callback); this module keeps the model, the selection,
//! the group headers and updates that only replace the rows that changed.
//!
//! Rows are found by their key: the widget a row is built into is named after its entry's key
//! (`note:<id>` / `clip:<id>`), so a click or a drag finds its entry even after the list moved.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gio, glib};
use opennotes_app::opennotes_core::records::Clip;
use opennotes_app::opennotes_core::search::TextMatch;
use opennotes_app::opennotes_store::NoteSummary;

/// One row of the list.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    /// `note:<id>` or `clip:<id>`; also the row widget's name.
    pub key: String,
    /// The group heading shown above this row when it starts a new group ("Pinned", "Today" …).
    pub header: Option<String>,
    pub kind: EntryKind,
}

#[derive(Clone, Debug, PartialEq)]
pub enum EntryKind {
    /// A note, with its folder's path when the list shows folders.
    Note {
        note: NoteSummary,
        folder: Option<String>,
    },
    /// A clipboard clip among the search results.
    Clip { clip: Clip, found: TextMatch },
}

impl Entry {
    pub fn note(note: NoteSummary, folder: Option<String>, header: Option<String>) -> Entry {
        Entry {
            key: format!("note:{}", note.id),
            header,
            kind: EntryKind::Note { note, folder },
        }
    }

    pub fn clip(clip: Clip, found: TextMatch, header: Option<String>) -> Entry {
        Entry {
            key: format!("clip:{}", clip.id),
            header,
            kind: EntryKind::Clip { clip, found },
        }
    }

    pub fn note_id(&self) -> Option<&str> {
        match &self.kind {
            EntryKind::Note { note, .. } => Some(&note.id),
            EntryKind::Clip { .. } => None,
        }
    }
}

/// A model item: the entry and the number of its group (consecutive rows with the same heading).
struct Item {
    entry: Entry,
    section: u32,
}

type BuildRow = dyn Fn(&Entry) -> gtk::Widget;

pub struct NoteList {
    pub view: gtk::ListView,
    store: gio::ListStore,
    selection: gtk::MultiSelection,
    entries: RefCell<Vec<Entry>>,
    /// Set while this module changes the selection itself (not the user).
    changing: Rc<Cell<bool>>,
    build_row: Rc<RefCell<Option<Rc<BuildRow>>>>,
}

impl NoteList {
    /// An empty list; [`NoteList::set_build_row`] says how rows look.
    pub fn new() -> NoteList {
        let build_row: Rc<RefCell<Option<Rc<BuildRow>>>> = Rc::default();
        let store = gio::ListStore::new::<glib::BoxedAnyObject>();
        // Groups for the headers: the sort model reports runs of equal `section` numbers as
        // sections; the numbers rise along the list, so the order stays as given.
        let section_of = |o: &glib::Object| {
            o.downcast_ref::<glib::BoxedAnyObject>()
                .map_or(0, |b| b.borrow::<Item>().section)
        };
        let sections = gtk::CustomSorter::new(move |a, b| section_of(a).cmp(&section_of(b)).into());
        let sorted = gtk::SortListModel::builder()
            .model(&store)
            .section_sorter(&sections)
            .build();
        let selection = gtk::MultiSelection::new(Some(sorted));

        let factory = gtk::SignalListItemFactory::new();
        let builder = build_row.clone();
        factory.connect_bind(move |_, item| {
            let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
                return;
            };
            let Some(boxed) = item.item().and_downcast::<glib::BoxedAnyObject>() else {
                return;
            };
            let entry = boxed.borrow::<Item>().entry.clone();
            let Some(build) = builder.borrow().clone() else {
                return;
            };
            let widget = build(&entry);
            widget.set_widget_name(&entry.key);
            item.set_selectable(matches!(entry.kind, EntryKind::Note { .. }));
            item.set_child(Some(&widget));
        });
        factory.connect_unbind(|_, item| {
            if let Some(item) = item.downcast_ref::<gtk::ListItem>() {
                item.set_child(None::<&gtk::Widget>);
            }
        });

        let headers = gtk::SignalListItemFactory::new();
        headers.connect_setup(|_, header| {
            if let Some(header) = header.downcast_ref::<gtk::ListHeader>() {
                header.set_child(Some(
                    &gtk::Label::builder()
                        .xalign(0.0)
                        .css_classes(["heading", "dim-label"])
                        .margin_start(12)
                        .margin_top(12)
                        .margin_bottom(4)
                        .build(),
                ));
            }
        });
        headers.connect_bind(|_, header| {
            let Some(header) = header.downcast_ref::<gtk::ListHeader>() else {
                return;
            };
            let text = header
                .item()
                .and_downcast::<glib::BoxedAnyObject>()
                .and_then(|b| b.borrow::<Item>().entry.header.clone());
            if let Some(label) = header.child().and_downcast::<gtk::Label>() {
                label.set_visible(text.is_some());
                label.set_label(text.as_deref().unwrap_or(""));
            }
        });

        let view = gtk::ListView::builder()
            .model(&selection)
            .factory(&factory)
            .header_factory(&headers)
            .css_classes(["note-list"])
            .build();
        NoteList {
            view,
            store,
            selection,
            entries: RefCell::new(Vec::new()),
            changing: Rc::new(Cell::new(false)),
            build_row,
        }
    }

    /// `build_row` makes the widget of a row when it scrolls into view.
    pub fn set_build_row(&self, build_row: impl Fn(&Entry) -> gtk::Widget + 'static) {
        *self.build_row.borrow_mut() = Some(Rc::new(build_row));
    }

    pub fn entries(&self) -> std::cell::Ref<'_, Vec<Entry>> {
        self.entries.borrow()
    }

    pub fn len(&self) -> usize {
        self.entries.borrow().len()
    }

    pub fn position(&self, key: &str) -> Option<usize> {
        self.entries.borrow().iter().position(|e| e.key == key)
    }

    pub fn note_position(&self, id: &str) -> Option<usize> {
        self.position(&format!("note:{id}"))
    }

    /// Shows `entries`, replacing only the rows between the unchanged start and end of the
    /// list (an autosave moves one note to the top: one row changes, the rest stay as they
    /// are, and so does the scroll position).
    pub fn set_entries(&self, entries: Vec<Entry>) {
        let mut sections = Vec::with_capacity(entries.len());
        let mut section = 0u32;
        for (i, entry) in entries.iter().enumerate() {
            if i > 0 && entry.header != entries[i - 1].header {
                section += 1;
            }
            sections.push(section);
        }
        let old = self.entries.borrow();
        let old_sections: Vec<u32> = (0..self.store.n_items())
            .filter_map(|i| self.store.item(i).and_downcast::<glib::BoxedAnyObject>())
            .map(|b| b.borrow::<Item>().section)
            .collect();
        let same = |o: usize, n: usize| old[o] == entries[n] && old_sections[o] == sections[n];
        let mut start = 0;
        while start < old.len() && start < entries.len() && same(start, start) {
            start += 1;
        }
        let mut end = 0;
        while end < old.len() - start
            && end < entries.len() - start
            && same(old.len() - 1 - end, entries.len() - 1 - end)
        {
            end += 1;
        }
        let removed = old.len() - start - end;
        drop(old);
        let added: Vec<glib::BoxedAnyObject> = entries[start..entries.len() - end]
            .iter()
            .zip(&sections[start..entries.len() - end])
            .map(|(entry, section)| {
                glib::BoxedAnyObject::new(Item {
                    entry: entry.clone(),
                    section: *section,
                })
            })
            .collect();
        self.changing.set(true);
        self.store.splice(start as u32, removed as u32, &added);
        self.changing.set(false);
        *self.entries.borrow_mut() = entries;
    }

    // region Selection

    /// Calls `f` with the selected position when the user changes the selection with the
    /// keyboard and exactly one row is selected (clicks are handled by the window).
    pub fn connect_user_selection(&self, f: impl Fn(usize) + 'static) {
        let changing = self.changing.clone();
        self.selection
            .connect_selection_changed(move |selection, _, _| {
                if changing.get() {
                    return;
                }
                let selected = selection.selection();
                if selected.size() == 1 {
                    f(selected.nth(0) as usize);
                }
            });
    }

    fn quietly(&self, f: impl FnOnce(&gtk::MultiSelection)) {
        self.changing.set(true);
        f(&self.selection);
        self.changing.set(false);
    }

    pub fn select(&self, position: usize, exclusive: bool) {
        self.quietly(|s| {
            s.select_item(position as u32, exclusive);
        });
    }

    pub fn unselect(&self, position: usize) {
        self.quietly(|s| {
            s.unselect_item(position as u32);
        });
    }

    pub fn unselect_all(&self) {
        self.quietly(|s| {
            s.unselect_all();
        });
    }

    pub fn is_selected(&self, position: usize) -> bool {
        self.selection.is_selected(position as u32)
    }

    pub fn selected_positions(&self) -> Vec<usize> {
        let set = self.selection.selection();
        (0..set.size())
            .map(|i| set.nth(i as u32) as usize)
            .collect()
    }

    /// Selects exactly these positions.
    pub fn set_selected(&self, positions: &[usize]) {
        let set = gtk::Bitset::new_empty();
        for p in positions {
            set.add(*p as u32);
        }
        let all = gtk::Bitset::new_range(0, self.len() as u32);
        self.quietly(|s| {
            s.set_selection(&set, &all);
        });
    }

    // endregion

    /// Selects a row the way GTK's keyboard navigation does (for the UI checks).
    #[doc(hidden)]
    pub fn test_user_select(&self, position: usize) {
        self.selection.select_item(position as u32, true);
    }

    /// Moves the keyboard focus to a row (scrolling it into view).
    pub fn focus(&self, position: usize) {
        self.view
            .scroll_to(position as u32, gtk::ListScrollFlags::FOCUS, None);
    }

    /// Scrolls a row into view without moving the keyboard focus.
    pub fn reveal(&self, position: usize) {
        self.view
            .scroll_to(position as u32, gtk::ListScrollFlags::NONE, None);
    }

    /// The key of the row a widget belongs to (a widget picked under the pointer).
    pub fn key_of(&self, widget: &gtk::Widget) -> Option<String> {
        let mut current = Some(widget.clone());
        while let Some(w) = current {
            if w == *self.view.upcast_ref::<gtk::Widget>() {
                return None;
            }
            let name = w.widget_name();
            if name.starts_with("note:") || name.starts_with("clip:") {
                return Some(name.to_string());
            }
            current = w.parent();
        }
        None
    }

    /// The widget of a row on screen.
    pub fn row_widget(&self, key: &str) -> Option<gtk::Widget> {
        let mut row = self.view.first_child();
        while let Some(r) = row {
            let mut child = r.first_child();
            while let Some(c) = child {
                if c.widget_name() == key {
                    return Some(c);
                }
                child = c.next_sibling();
            }
            row = r.next_sibling();
        }
        None
    }
}
