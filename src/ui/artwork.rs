//! Cover art: a loader with memory and disk caches, and the widgets that show it.
//!
//! Downloading and decoding happen off the GTK thread, images are scaled to the exact pixels they
//! cover, and only artwork on screen (or about to be) loads. Together that keeps scrolling smooth
//! through libraries with thousands of covers.

use crate::core::background;
use crate::core::config::paths;
use crate::core::http::{self, Error};
use adw::prelude::*;
use fast_image_resize as fr;
use gtk::gdk::{self, RGBA};
use gtk::glib;
use gtk::graphene;
use gtk::gsk;
use gtk::subclass::prelude::*;
use md5::{Digest, Md5};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant, SystemTime};
use tokio::sync::Semaphore;

// MARK: Disk cache

const DISK_LIMIT: u64 = 512 << 20;
const EXPIRY: Duration = Duration::from_secs(30 * 86_400);
const RETRY_AFTER: Duration = Duration::from_secs(60);

fn directory() -> PathBuf {
    paths().cache.join("artwork")
}

/// Identifies an image regardless of the credentials in its URL, which change at every launch.
fn key(url: &str) -> String {
    let (base, query) = url.split_once('?').unwrap_or((url, ""));
    let mut digest = Md5::new();
    digest.update(base);
    for pair in query.split('&') {
        let name = pair.split('=').next().unwrap_or_default();
        if !matches!(name, "u" | "t" | "s" | "v" | "c" | "f" | "token" | "apikey") {
            digest.update("&");
            digest.update(pair);
        }
    }
    crate::api::subsonic::hex(&digest.finalize())
}

/// The image as a local file, downloading it if needed. `None` when there is no such image.
pub async fn local_file(url: &str) -> Option<PathBuf> {
    static FAILED: LazyLock<Mutex<HashMap<String, Instant>>> = LazyLock::new(Mutex::default);
    static DOWNLOADS: Semaphore = Semaphore::const_new(8);
    // Two widgets asking for the same cover share one download. A few locks shared by hash are enough.
    static LOCKS: LazyLock<Vec<tokio::sync::Mutex<()>>> = LazyLock::new(|| (0..64).map(|_| Default::default()).collect());

    let key = key(url);
    let path = directory().join(&key);
    if is_fresh(&path).await {
        return Some(path);
    }
    let shard = usize::from_str_radix(&key[..2], 16).unwrap_or(0) % LOCKS.len();
    let _lock = LOCKS[shard].lock().await;
    if is_fresh(&path).await {
        return Some(path);
    }
    let stale = || path.exists().then(|| path.clone());
    if FAILED.lock().unwrap().get(&key).is_some_and(|when| when.elapsed() < RETRY_AFTER) {
        return stale();
    }
    let _slot = DOWNLOADS.acquire().await;
    let saved = async {
        let data = http::fetch(url.parse().map_err(|_| Error::InvalidUrl)?).await?;
        // Servers answer some failures with a JSON or HTML page and status 200.
        if image::guess_format(&data).is_err() {
            return Err(Error::Decoding("image".into()));
        }
        let path = path.clone();
        tokio::task::spawn_blocking(move || crate::core::config::write_atomic(&path, &data, false))
            .await
            .map_err(std::io::Error::other)
            .flatten()
            .map_err(|error| Error::Server(error.to_string()))
    };
    if saved.await.is_ok() {
        return Some(path);
    }
    FAILED.lock().unwrap().insert(key, Instant::now());
    stale()
}

async fn is_fresh(path: &Path) -> bool {
    let modified = tokio::fs::metadata(path).await.and_then(|metadata| metadata.modified());
    modified.is_ok_and(|time| SystemTime::now().duration_since(time).unwrap_or_default() < EXPIRY)
}

/// Deletes the oldest images when the cache outgrows its limit. Runs once per launch.
pub fn prune() {
    let Ok(entries) = std::fs::read_dir(directory()) else { return };
    let mut files: Vec<(SystemTime, u64, PathBuf)> = entries
        .flatten()
        .filter_map(|entry| entry.metadata().ok().map(|data| (data.modified().unwrap_or(SystemTime::UNIX_EPOCH), data.len(), entry.path())))
        .collect();
    let mut total: u64 = files.iter().map(|(_, size, _)| size).sum();
    if total <= DISK_LIMIT {
        return;
    }
    files.sort();
    for (_, size, path) in files {
        if total <= DISK_LIMIT / 4 * 3 {
            break;
        }
        if std::fs::remove_file(path).is_ok() {
            total -= size;
        }
    }
}

// MARK: Decoding

/// Decodes an image so that it covers a square of `pixels`, never enlarging it.
fn decode(data: &[u8], pixels: u32, blur: bool) -> Option<gdk::Texture> {
    let image = image::load_from_memory(data).ok()?;
    let opaque = !image.color().has_alpha();
    let (width, height) = (image.width(), image.height());
    let image = image.into_rgba8();
    let mut buffer = fr::images::Image::from_vec_u8(width, height, image.into_raw(), fr::PixelType::U8x4).ok()?;
    let premultiply = fr::MulDiv::new();
    if !opaque {
        premultiply.multiply_alpha_inplace(&mut buffer).ok()?;
    }
    let scale = f64::from(pixels) / f64::from(width.min(height).max(1));
    if scale < 1.0 {
        let scaled = |side: u32| ((f64::from(side) * scale).round() as u32).max(1);
        let mut small = fr::images::Image::new(scaled(width), scaled(height), fr::PixelType::U8x4);
        let options = fr::ResizeOptions::new().use_alpha(false).resize_alg(fr::ResizeAlg::Convolution(fr::FilterType::CatmullRom));
        fr::Resizer::new().resize(&buffer, &mut small, &options).ok()?;
        buffer = small;
    }
    let (width, height) = (buffer.width(), buffer.height());
    let mut pixels = buffer.into_vec();
    if blur {
        let mut image = image::RgbaImage::from_raw(width, height, pixels)?;
        image = image::imageops::fast_blur(&image, width as f32 / 14.0);
        pixels = image.into_raw();
    }
    let bytes = glib::Bytes::from_owned(pixels);
    let format = gdk::MemoryFormat::R8g8b8a8Premultiplied;
    Some(gdk::MemoryTexture::new(width as i32, height as i32, format, &bytes, width as usize * 4).upcast())
}

/// Texture sizes, so that small layout changes don't decode the same cover again.
fn bucket(pixels: f64) -> u32 {
    let pixels = pixels.ceil().max(1.0) as u32;
    if pixels <= 128 { pixels.next_multiple_of(8) } else { pixels.next_multiple_of(64) }.min(2048)
}

// MARK: Memory cache

const MEMORY_LIMIT: usize = 96 << 20;

#[derive(Default)]
struct Memory {
    textures: HashMap<(String, u32), (gdk::Texture, u64)>,
    bytes: usize,
    clock: u64,
}

impl Memory {
    fn size(texture: &gdk::Texture) -> usize {
        texture.width() as usize * texture.height() as usize * 4
    }

    fn get(&mut self, key: &(String, u32)) -> Option<gdk::Texture> {
        self.clock += 1;
        let (texture, used) = self.textures.get_mut(key)?;
        *used = self.clock;
        Some(texture.clone())
    }

    fn insert(&mut self, key: (String, u32), texture: gdk::Texture) {
        self.clock += 1;
        self.bytes += Self::size(&texture);
        if let Some((old, _)) = self.textures.insert(key, (texture, self.clock)) {
            self.bytes -= Self::size(&old);
        }
        if self.bytes > MEMORY_LIMIT {
            // Drop the least recently used quarter in one go instead of one image at every insert.
            let mut ages: Vec<(u64, (String, u32))> = self.textures.iter().map(|(key, (_, used))| (*used, key.clone())).collect();
            ages.sort_unstable();
            for (_, key) in ages {
                if self.bytes <= MEMORY_LIMIT / 4 * 3 {
                    break;
                }
                if let Some((old, _)) = self.textures.remove(&key) {
                    self.bytes -= Self::size(&old);
                }
            }
        }
    }
}

thread_local! {
    static MEMORY: RefCell<Memory> = RefCell::default();
}

fn cached(url: &str, pixels: u32) -> Option<gdk::Texture> {
    MEMORY.with_borrow_mut(|memory| memory.get(&(key(url), pixels)))
}

/// Loads an image to cover `pixels`, from memory, disk or the network.
async fn load(url: &str, pixels: u32, blur: bool) -> Option<gdk::Texture> {
    static DECODERS: Semaphore = Semaphore::const_new(3);
    let owned = url.to_owned();
    let texture = background(async move {
        let path = local_file(&owned).await?;
        let _slot = DECODERS.acquire().await;
        tokio::task::spawn_blocking(move || {
            let texture = std::fs::read(&path).ok().and_then(|data| decode(&data, pixels, blur));
            if texture.is_none() {
                // Damaged on disk: let the next attempt download it again.
                let _ = std::fs::remove_file(&path);
            }
            texture
        })
        .await
        .ok()?
    })
    .await?;
    if !blur {
        MEMORY.with_borrow_mut(|memory| memory.insert((key(url), pixels), texture.clone()));
    }
    Some(texture)
}

// MARK: Loading only what's on screen

thread_local! {
    static MAPPED: RefCell<HashMap<usize, glib::WeakRef<Artwork>>> = RefCell::default();
    static POKED: Cell<bool> = const { Cell::new(false) };
}

/// Something scrolled, appeared or changed size: check soon which artworks need loading.
pub fn poke() {
    if !POKED.replace(true) {
        // Below GTK's drawing priority, so a frame is never late because of this.
        glib::timeout_add_local_full(Duration::from_millis(40), glib::Priority::DEFAULT_IDLE, || {
            POKED.set(false);
            update_visible();
            glib::ControlFlow::Break
        });
    }
}

fn update_visible() {
    let artworks: Vec<Artwork> = MAPPED.with_borrow(|mapped| mapped.values().filter_map(glib::WeakRef::upgrade).collect());
    let mut wanted = Vec::new();
    for artwork in artworks {
        let Some(root) = artwork.root() else { continue };
        let Some(bounds) = artwork.compute_bounds(&root) else { continue };
        let (width, height) = (root.width() as f32, root.height() as f32);
        // How far the artwork is outside of the window, in windows.
        let outside = |start: f32, size: f32, window: f32| (-(start + size)).max(start - window).max(0.0) / window.max(1.0);
        let distance = outside(bounds.y(), bounds.height(), height).max(outside(bounds.x(), bounds.width(), width));
        match distance {
            distance if distance < 0.75 => wanted.push((distance, artwork)),
            // Hysteresis: only let go when it's well away.
            distance if distance > 2.0 => artwork.unload(),
            _ => {}
        }
    }
    wanted.sort_by(|a, b| a.0.total_cmp(&b.0));
    for (_, artwork) in wanted {
        artwork.load();
    }
}

/// A scrolled window that loads artwork as it comes into view.
pub fn scroller(child: &impl IsA<gtk::Widget>, horizontal: bool) -> gtk::ScrolledWindow {
    let (h, v) = if horizontal { (gtk::PolicyType::External, gtk::PolicyType::Never) } else { (gtk::PolicyType::Never, gtk::PolicyType::Automatic) };
    let scroller = gtk::ScrolledWindow::builder().hscrollbar_policy(h).vscrollbar_policy(v).child(child).build();
    let adjustment = if horizontal { scroller.hadjustment() } else { scroller.vadjustment() };
    adjustment.connect_value_changed(|_| poke());
    scroller
}

// MARK: Widget

/// How the widget gets its size.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Shape {
    /// A square of this side.
    Fixed(i32),
    /// As tall as the width it's given.
    #[default]
    Square,
    /// The biggest square that fits in the space it's given, centered.
    Fit,
    /// All the space it's given, cropping the image.
    Fill,
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Artwork {
        pub shape: Cell<Shape>,
        pub radius: Cell<f32>,
        pub shadow: Cell<bool>,
        pub icon: Cell<&'static str>,
        pub placeholder: RefCell<Option<gtk::IconPaintable>>,
        pub url: RefCell<Option<String>>,
        pub texture: RefCell<Option<gdk::Texture>>,
        /// Size the current texture (or the one being loaded) was asked for.
        pub pixels: Cell<u32>,
        pub task: RefCell<Option<glib::JoinHandle<()>>>,
        pub opacity: Cell<f64>,
        pub fade: RefCell<Option<adw::TimedAnimation>>,
        pub scale: Cell<f64>,
        pub spring: RefCell<Option<adw::SpringAnimation>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Artwork {
        const NAME: &'static str = "DromedaryArtwork";
        type Type = super::Artwork;
        type ParentType = gtk::Widget;

        fn class_init(class: &mut Self::Class) {
            class.set_css_name("artwork");
            class.set_accessible_role(gtk::AccessibleRole::Presentation);
        }
    }

    impl ObjectImpl for Artwork {
        fn dispose(&self) {
            if let Some(task) = self.task.take() {
                task.abort();
            }
        }
    }

    impl WidgetImpl for Artwork {
        fn request_mode(&self) -> gtk::SizeRequestMode {
            if self.shape.get() == Shape::Square { gtk::SizeRequestMode::HeightForWidth } else { gtk::SizeRequestMode::ConstantSize }
        }

        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            let size = match self.shape.get() {
                Shape::Fixed(side) => side,
                Shape::Square if orientation == gtk::Orientation::Vertical => for_size.max(0),
                _ => 0,
            };
            (size, size, -1, -1)
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            self.parent_size_allocate(width, height, baseline);
            if self.url.borrow().is_some() && self.obj().wanted_pixels() != self.pixels.get() {
                poke();
            }
        }

        fn map(&self) {
            self.parent_map();
            let this = self.obj();
            MAPPED.with_borrow_mut(|mapped| mapped.insert(this.as_ptr() as usize, this.downgrade()));
            poke();
        }

        fn unmap(&self) {
            self.parent_unmap();
            MAPPED.with_borrow_mut(|mapped| mapped.remove(&(self.obj().as_ptr() as usize)));
            self.obj().unload();
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let this = self.obj();
            let (mut width, mut height) = (this.width() as f32, this.height() as f32);
            if width <= 0.0 || height <= 0.0 {
                return;
            }
            if self.shape.get() == Shape::Fit {
                let side = width.min(height);
                snapshot.translate(&graphene::Point::new((width - side) / 2.0, (height - side) / 2.0));
                (width, height) = (side, side);
            }
            let scale = self.scale.get() as f32;
            if scale != 1.0 {
                snapshot.translate(&graphene::Point::new(width * (1.0 - scale) / 2.0, height * (1.0 - scale) / 2.0));
                snapshot.scale(scale, scale);
            }
            let bounds = graphene::Rect::new(0.0, 0.0, width, height);
            let outline = gsk::RoundedRect::from_rect(bounds, self.radius.get().min(width.min(height) / 2.0));
            if self.shadow.get() {
                snapshot.append_outset_shadow(&outline, &RGBA::new(0.0, 0.0, 0.0, 0.25), 0.0, 8.0, 0.0, 26.0);
            }
            let foreground = this.color();
            let tint = |alpha: f32| RGBA::new(foreground.red(), foreground.green(), foreground.blue(), alpha);
            let texture = self.texture.borrow();
            let opacity = if texture.is_some() { self.opacity.get() } else { 0.0 };
            snapshot.push_rounded_clip(&outline);
            if opacity < 1.0 {
                snapshot.append_color(&tint(0.1), &bounds);
                self.snapshot_icon(snapshot, width, height, tint(0.5));
            }
            if let Some(texture) = &*texture {
                let (w, h) = (texture.width() as f32, texture.height() as f32);
                let cover = (width / w).max(height / h);
                let image = graphene::Rect::new((width - w * cover) / 2.0, (height - h * cover) / 2.0, w * cover, h * cover);
                if opacity < 1.0 {
                    snapshot.push_opacity(opacity);
                }
                snapshot.append_scaled_texture(texture, gsk::ScalingFilter::Linear, &image);
                if opacity < 1.0 {
                    snapshot.pop();
                }
            }
            snapshot.pop();
            snapshot.append_border(&outline, &[0.5; 4], &[tint(0.12); 4]);
        }
    }

    impl Artwork {
        fn snapshot_icon(&self, snapshot: &gtk::Snapshot, width: f32, height: f32, color: RGBA) {
            let side = f64::from((width.min(height) * 0.36).clamp(14.0, 72.0));
            let mut placeholder = self.placeholder.borrow_mut();
            let icon = placeholder.get_or_insert_with(|| {
                let this = self.obj();
                let theme = gtk::IconTheme::for_display(&this.display());
                theme.lookup_icon(self.icon.get(), &[], side as i32, this.scale_factor(), this.direction(), gtk::IconLookupFlags::empty())
            });
            snapshot.save();
            snapshot.translate(&graphene::Point::new((width - side as f32) / 2.0, (height - side as f32) / 2.0));
            icon.snapshot_symbolic(snapshot, side, side, &[color]);
            snapshot.restore();
        }
    }
}

glib::wrapper! {
    pub struct Artwork(ObjectSubclass<imp::Artwork>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Artwork {
    pub fn new(shape: Shape, radius: f32, icon: &'static str) -> Self {
        let this: Self = glib::Object::new();
        let imp = this.imp();
        imp.shape.set(shape);
        imp.radius.set(radius);
        imp.icon.set(icon);
        imp.scale.set(1.0);
        this
    }

    pub fn with_url(self, url: Option<String>) -> Self {
        self.set_url(url);
        self
    }

    pub fn with_shadow(self) -> Self {
        self.imp().shadow.set(true);
        self
    }

    pub fn set_url(&self, url: Option<String>) {
        let imp = self.imp();
        if *imp.url.borrow() == url {
            return;
        }
        self.cancel();
        imp.url.replace(url);
        imp.pixels.set(0);
        // Straight from memory if possible: rows recycled while scrolling shouldn't flash.
        let known = imp.url.borrow().as_deref().filter(|_| self.width() > 0).and_then(|url| cached(url, self.wanted_pixels()));
        match known {
            Some(texture) => self.show(texture, false),
            None => {
                imp.texture.take();
                self.queue_draw();
                if self.is_mapped() {
                    poke();
                }
            }
        }
    }

    /// Animates towards a scale, like the cover shrinking while playback is paused.
    pub fn spring_to(&self, scale: f64) {
        let spring = self.imp().spring.borrow_mut().get_or_insert_with(|| {
            let target = adw::CallbackAnimationTarget::new(glib::clone!(
                #[weak(rename_to = this)] self,
                move |value| {
                    this.imp().scale.set(value);
                    this.queue_draw();
                }
            ));
            adw::SpringAnimation::new(self, 1.0, 1.0, adw::SpringParams::new(0.7, 1.0, 180.0), target)
        }).clone();
        if spring.value_to() != scale {
            spring.set_value_from(self.imp().scale.get());
            spring.set_value_to(scale);
            spring.play();
        }
    }

    fn wanted_pixels(&self) -> u32 {
        let (width, height) = (self.width(), self.height());
        let side = match self.imp().shape.get() {
            Shape::Fixed(side) => side,
            Shape::Fit => width.min(height),
            Shape::Square | Shape::Fill => width.max(height),
        };
        let density = self.native().and_then(|native| native.surface()).map_or(1.0, |surface| surface.scale());
        bucket(f64::from(side) * density)
    }

    fn load(&self) {
        let imp = self.imp();
        let Some(url) = imp.url.borrow().clone() else { return };
        let pixels = self.wanted_pixels();
        if self.width() <= 0 || imp.pixels.get() == pixels {
            return;
        }
        self.cancel();
        imp.pixels.set(pixels);
        if let Some(texture) = cached(&url, pixels) {
            return self.show(texture, false);
        }
        let task = glib::spawn_future_local(glib::clone!(
            #[weak(rename_to = this)] self,
            async move {
                if let Some(texture) = load(&url, pixels, false).await {
                    // Replacing a texture of another size needs no transition.
                    let first = this.imp().texture.borrow().is_none();
                    this.show(texture, first);
                }
            }
        ));
        imp.task.replace(Some(task));
    }

    fn cancel(&self) {
        if let Some(task) = self.imp().task.take() {
            task.abort();
        }
    }

    /// Far off screen: the memory cache keeps the texture for a while.
    fn unload(&self) {
        self.cancel();
        self.imp().pixels.set(0);
        self.imp().texture.take();
    }

    fn show(&self, texture: gdk::Texture, animated: bool) {
        let imp = self.imp();
        imp.texture.replace(Some(texture));
        if let Some(fade) = imp.fade.take() {
            fade.skip();
        }
        imp.opacity.set(1.0);
        if animated {
            let target = adw::CallbackAnimationTarget::new(glib::clone!(
                #[weak(rename_to = this)] self,
                move |value| {
                    this.imp().opacity.set(value);
                    this.queue_draw();
                }
            ));
            let fade = adw::TimedAnimation::new(self, 0.0, 1.0, 180, target);
            fade.play();
            imp.fade.replace(Some(fade));
        }
        self.queue_draw();
    }
}

// MARK: Backdrop

/// A small, already blurred texture of a cover: stretched behind the player it costs nothing to draw.
pub async fn backdrop(url: &str) -> Option<gdk::Texture> {
    load(url, 64, true).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_key_ignores_credentials() {
        let first = key("http://nas/rest/getCoverArt.view?id=al-1&size=400&u=luis&t=abc&s=1&v=1.16.1&c=Dromedary&f=json");
        assert_eq!(first, key("http://nas/rest/getCoverArt.view?id=al-1&size=400&u=luis&t=zzz&s=2&v=1.16.1&c=Dromedary&f=json"));
        assert_ne!(first, key("http://nas/rest/getCoverArt.view?id=al-1&size=800&u=luis&t=abc&s=1"));
        assert_ne!(key("http://a/x?id=1"), key("http://b/x?id=1"));
    }

    #[test]
    fn buckets_round_up() {
        assert_eq!((bucket(44.0), bucket(88.0), bucket(170.0), bucket(212.5), bucket(9000.0)), (48, 88, 192, 256, 2048));
    }

    #[test]
    fn decodes_to_the_size_needed() {
        let source = image::RgbImage::from_fn(300, 200, |x, _| image::Rgb([x as u8, 80, 200]));
        let mut png = std::io::Cursor::new(Vec::new());
        source.write_to(&mut png, image::ImageFormat::Png).unwrap();
        let small = decode(png.get_ref(), 100, false).unwrap();
        assert_eq!((small.width(), small.height()), (150, 100));
        let original = decode(png.get_ref(), 1000, false).unwrap();
        assert_eq!((original.width(), original.height()), (300, 200));
        assert!(decode(b"<html>", 100, false).is_none());
    }
}
