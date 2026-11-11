//! Decoded images for the editor, the note list and the viewer. Decoding a camera photo at full
//! resolution takes long, so images are decoded on worker threads, at most as large as they are
//! shown (JPEG decodes directly at a smaller scale), turned upright per their EXIF orientation,
//! and kept in a cache: opening a note again or changing the text size reuses the textures.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use gtk::gdk_pixbuf::{Pixbuf, PixbufLoader};
use gtk::prelude::*;
use gtk::{gdk, glib};

/// How large an image is decoded (its longer side, in pixels).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ImageSize {
    /// Note list thumbnails (44 px, twice that for HiDPI screens and some room).
    Thumbnail,
    /// Images in a note (up to the full text width on HiDPI screens).
    Note,
    /// Full resolution (viewer, cropping).
    Full,
}

impl ImageSize {
    fn max_side(self) -> Option<i32> {
        match self {
            ImageSize::Thumbnail => Some(160),
            ImageSize::Note => Some(1600),
            ImageSize::Full => None,
        }
    }
}

/// A decoded image and the size of the upright original.
#[derive(Clone)]
pub struct LoadedImage {
    pub texture: gdk::Texture,
    pub natural: (i32, i32),
}

/// Pixels as decoded on a worker thread (textures are made on the main thread).
struct Decoded {
    bytes: glib::Bytes,
    width: i32,
    height: i32,
    stride: usize,
    has_alpha: bool,
    natural: (i32, i32),
}

struct Job {
    bytes: Vec<u8>,
    max_side: Option<i32>,
    reply: async_channel::Sender<Option<Decoded>>,
}

type Key = (String, ImageSize);
type Waiter = Box<dyn FnOnce(Option<LoadedImage>)>;

/// Cache budget in bytes of decoded pixels.
const CACHE_BYTES: usize = 256 * 1024 * 1024;

pub struct ImageLoader {
    jobs: async_channel::Sender<Job>,
    cache: RefCell<HashMap<Key, (LoadedImage, u64)>>,
    cache_bytes: Cell<usize>,
    /// Use counter for the least-recently-used order.
    clock: Cell<u64>,
    pending: RefCell<HashMap<Key, Vec<Waiter>>>,
}

impl ImageLoader {
    pub fn new() -> Rc<Self> {
        let (jobs, queue) = async_channel::unbounded::<Job>();
        let workers = std::thread::available_parallelism().map_or(2, |n| n.get().clamp(1, 4));
        for _ in 0..workers {
            let queue = queue.clone();
            std::thread::spawn(move || {
                while let Ok(job) = queue.recv_blocking() {
                    let _ = job.reply.send_blocking(decode(&job.bytes, job.max_side));
                }
            });
        }
        Rc::new(Self {
            jobs,
            cache: RefCell::new(HashMap::new()),
            cache_bytes: Cell::new(0),
            clock: Cell::new(0),
            pending: RefCell::new(HashMap::new()),
        })
    }

    /// The image if it is decoded already.
    pub fn cached(&self, id: &str, size: ImageSize) -> Option<LoadedImage> {
        let tick = self.tick();
        let mut cache = self.cache.borrow_mut();
        let entry = cache.get_mut(&(id.to_owned(), size))?;
        entry.1 = tick;
        Some(entry.0.clone())
    }

    /// Calls `done` with the decoded image: at once from the cache, otherwise after `fetch`
    /// (on the main loop, so the caller can show the note first) and decoding on a worker.
    /// Requests for the same image while it is decoded share the work.
    pub fn load(
        self: &Rc<Self>,
        id: &str,
        size: ImageSize,
        fetch: impl FnOnce() -> Option<Vec<u8>> + 'static,
        done: impl FnOnce(Option<LoadedImage>) + 'static,
    ) {
        if let Some(image) = self.cached(id, size) {
            done(Some(image));
            return;
        }
        let key = (id.to_owned(), size);
        {
            let mut pending = self.pending.borrow_mut();
            if let Some(waiters) = pending.get_mut(&key) {
                waiters.push(Box::new(done));
                return;
            }
            pending.insert(key.clone(), vec![Box::new(done)]);
        }
        let this = Rc::downgrade(self);
        glib::idle_add_local_once(move || {
            let Some(this) = this.upgrade() else { return };
            let Some(bytes) = fetch() else {
                this.finish(&key, None);
                return;
            };
            let (reply, result) = async_channel::bounded(1);
            let job = Job {
                bytes,
                max_side: size.max_side(),
                reply,
            };
            if this.jobs.send_blocking(job).is_err() {
                this.finish(&key, None);
                return;
            }
            glib::spawn_future_local(async move {
                let decoded = result.recv().await.ok().flatten();
                let image = decoded.map(|d| LoadedImage {
                    texture: gdk::MemoryTexture::new(
                        d.width,
                        d.height,
                        if d.has_alpha {
                            gdk::MemoryFormat::R8g8b8a8
                        } else {
                            gdk::MemoryFormat::R8g8b8
                        },
                        &d.bytes,
                        d.stride,
                    )
                    .upcast(),
                    natural: d.natural,
                });
                this.finish(&key, image);
            });
        });
    }

    /// Forgets the decoded versions of an attachment (its bytes changed, e.g. through sync).
    pub fn forget(&self, id: &str) {
        let mut cache = self.cache.borrow_mut();
        cache.retain(|(cached, _), (image, _)| {
            let keep = cached != id;
            if !keep {
                self.cache_bytes
                    .set(self.cache_bytes.get() - texture_bytes(&image.texture));
            }
            keep
        });
    }

    pub fn clear(&self) {
        self.cache.borrow_mut().clear();
        self.cache_bytes.set(0);
    }

    fn finish(&self, key: &Key, image: Option<LoadedImage>) {
        if let Some(image) = &image {
            self.insert(key.clone(), image.clone());
        }
        let waiters = self.pending.borrow_mut().remove(key).unwrap_or_default();
        for done in waiters {
            done(image.clone());
        }
    }

    fn insert(&self, key: Key, image: LoadedImage) {
        let tick = self.tick();
        let mut cache = self.cache.borrow_mut();
        self.cache_bytes
            .set(self.cache_bytes.get() + texture_bytes(&image.texture));
        if let Some((old, _)) = cache.insert(key, (image, tick)) {
            self.cache_bytes
                .set(self.cache_bytes.get() - texture_bytes(&old.texture));
        }
        // Drop the least recently used images beyond the budget (keeping the newest).
        while self.cache_bytes.get() > CACHE_BYTES && cache.len() > 1 {
            let Some(oldest) = cache
                .iter()
                .min_by_key(|(_, (_, used))| *used)
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            if let Some((old, _)) = cache.remove(&oldest) {
                self.cache_bytes
                    .set(self.cache_bytes.get() - texture_bytes(&old.texture));
            }
        }
    }

    fn tick(&self) -> u64 {
        self.clock.set(self.clock.get() + 1);
        self.clock.get()
    }
}

fn texture_bytes(texture: &gdk::Texture) -> usize {
    texture.width() as usize * texture.height() as usize * 4
}

/// Decodes `bytes` at most `max_side` pixels on the longer side, upright (worker thread).
fn decode(bytes: &[u8], max_side: Option<i32>) -> Option<Decoded> {
    let pixbuf = decode_pixbuf(bytes, max_side)?;
    let (natural_w, natural_h) = pixbuf.1;
    let pixbuf = pixbuf.0;
    Some(Decoded {
        bytes: pixbuf.read_pixel_bytes(),
        width: pixbuf.width(),
        height: pixbuf.height(),
        stride: pixbuf.rowstride() as usize,
        has_alpha: pixbuf.has_alpha(),
        natural: (natural_w, natural_h),
    })
}

/// Decodes an image upright (EXIF orientation applied), scaled down to `max_side`; also returns
/// the size of the upright original. Safe to call on any thread.
pub fn decode_pixbuf(bytes: &[u8], max_side: Option<i32>) -> Option<(Pixbuf, (i32, i32))> {
    let loader = PixbufLoader::new();
    let original = Rc::new(Cell::new((0, 0)));
    let seen = original.clone();
    loader.connect_size_prepared(move |loader, width, height| {
        seen.set((width, height));
        if let Some(max) = max_side {
            let longer = width.max(height);
            if longer > max {
                let scale = max as f64 / longer as f64;
                loader.set_size(
                    ((width as f64 * scale).round() as i32).max(1),
                    ((height as f64 * scale).round() as i32).max(1),
                );
            }
        }
    });
    loader.write(bytes).ok()?;
    loader.close().ok()?;
    let pixbuf = loader.pixbuf()?;
    // Quarter turns swap the original's sides as well.
    let turned = pixbuf
        .option("orientation")
        .is_some_and(|o| matches!(o.as_str(), "5" | "6" | "7" | "8"));
    let pixbuf = pixbuf.apply_embedded_orientation().unwrap_or(pixbuf);
    let (w, h) = original.get();
    Some((pixbuf, if turned { (h, w) } else { (w, h) }))
}
