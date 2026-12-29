//! Turning pages into images.

use std::collections::HashSet;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;

use eframe::egui::{Color32, ColorImage};
use hayro::hayro_interpret::InterpreterSettings;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{PixmapSettings, RenderCache, RenderSettings};
use rayon::prelude::*;

use crate::pdf::SourcePdf;

/// Larger images are neither useful on screen nor accepted by every graphics card.
const MAX_SIDE: f32 = 4096.0;

/// An opaque image, row by row.
#[derive(Clone)]
pub struct Image {
    width: usize,
    height: usize,
    pixels: Vec<Color32>,
}

impl Image {
    fn white(width: usize, height: usize) -> Self {
        Self { width, height, pixels: vec![Color32::WHITE; width * height] }
    }

    pub fn size(&self) -> (usize, usize) {
        (self.width, self.height)
    }

    pub fn pixel(&self, x: usize, y: usize) -> Color32 {
        self.pixels[y * self.width + x]
    }
}

impl From<Image> for ColorImage {
    fn from(image: Image) -> Self {
        Self::new([image.width, image.height], image.pixels)
    }
}

/// The size in pixels of the view at the given scale.
fn image_size(source: &SourcePdf, scale: f32) -> (usize, usize) {
    let (width, height) = source.size();
    let pixels = |points: f32| (points * scale).round().max(1.0) as usize;
    (pixels(width), pixels(height))
}

/// The number of pixels per point that is used if `wanted` is asked for.
pub fn effective_scale(source: &SourcePdf, wanted: f32) -> f32 {
    let (width, height) = source.size();
    wanted.min(MAX_SIDE / width.max(height)).max(0.01)
}

/// Renders a page at the lower left corner of a white image that has the size of the view.
/// Returns `None` if that is not possible.
pub fn render_page<'a>(
    source: &'a SourcePdf,
    cache: &RenderCache<'a>,
    index: usize,
    scale: f32,
) -> Option<Image> {
    let page = source.renderer().pages().get(index)?;
    let (width, height) = image_size(source, scale);
    let (page_width, page_height) = page.render_dimensions();
    // Fill whole pixels. The renderer rounds down, which must not cost one of them.
    let fit = |points: f32| {
        let pixels = (points * scale).round().max(1.0);
        let scale = pixels / points;
        if points * scale < pixels { scale.next_up() } else { scale }
    };
    let settings =
        PixmapSettings { x_scale: fit(page_width), y_scale: fit(page_height), bg_color: WHITE };
    // A malformed page must not take down the application.
    let pixmap = catch_unwind(AssertUnwindSafe(|| {
        hayro::render(
            page,
            cache,
            &InterpreterSettings::default(),
            &RenderSettings::default(),
            &settings,
        )
    }))
    .ok()?;

    let mut image = Image::white(width, height);
    let source_width = pixmap.width() as usize;
    let columns = source_width.min(width);
    let rows = (pixmap.height() as usize).min(height);
    let top = height - rows;
    for (y, row) in pixmap.data().chunks_exact(source_width).take(rows).enumerate() {
        let start = (top + y) * width;
        for (target, p) in image.pixels[start..start + columns].iter_mut().zip(row) {
            *target = Color32::from_rgb(p.r, p.g, p.b);
        }
    }
    Some(image)
}

/// Draws the pages over each other, half transparent and the first one on top, so that the area
/// covered by any of them shows. Returns `None` if `cancel` was set meanwhile.
pub fn render_stack(
    source: &SourcePdf,
    pages: &[usize],
    scale: f32,
    cancel: &AtomicBool,
    mut progress: impl FnMut(usize),
) -> Option<Image> {
    let (width, height) = image_size(source, scale);
    let mut stack = Image::white(width, height);
    let mut done = 0;
    // Rendering takes most of the time and is done in parallel, whereas the order matters for
    // drawing. Batches limit the number of images in memory.
    for batch in pages.rchunks(rayon::current_num_threads().max(1)) {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let images: Vec<_> = batch
            .par_iter()
            .map_init(RenderCache::new, |cache, &page| {
                if cancel.load(Ordering::Relaxed) {
                    return None;
                }
                render_page(source, cache, page, scale)
            })
            .collect();
        for image in images.iter().rev().flatten() {
            blend(&mut stack, image);
        }
        done += batch.len();
        progress(done);
    }
    (!cancel.load(Ordering::Relaxed)).then_some(stack)
}

/// Draws `image` at half opacity, leaving out white and light gray.
fn blend(stack: &mut Image, image: &Image) {
    let row = stack.width;
    stack.pixels.par_chunks_mut(row).zip(image.pixels.par_chunks(row)).for_each(|(below, above)| {
        for (below, above) in below.iter_mut().zip(above) {
            let [r, g, b, _] = above.to_array();
            if r == g && g == b && r > 150 {
                continue;
            }
            let mix = |a: u8, b: u8| (a as u16 + b as u16).div_ceil(2) as u8;
            *below = Color32::from_rgb(mix(below.r(), r), mix(below.g(), g), mix(below.b(), b));
        }
    });
}

/// Shrinks an image to the given width by averaging.
pub fn thumbnail(image: &Image, width: usize) -> Image {
    let width = width.clamp(1, image.width);
    let height = (image.height * width / image.width).max(1);
    let bytes: Vec<u8> = image.pixels.iter().flat_map(|p| p.to_array()).collect();
    let buffer = image::RgbaImage::from_raw(image.width as u32, image.height as u32, bytes)
        .expect("the buffer has the size of the image");
    let small = image::imageops::thumbnail(&buffer, width as u32, height as u32);
    let pixels = small.pixels().map(|p| Color32::from_rgb(p[0], p[1], p[2])).collect();
    Image { width, height, pixels }
}

/// An image of a single page.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PageKey {
    pub page: usize,
    /// Pixels per 1000 points.
    pub scale: u32,
}

#[derive(Default)]
struct Queue {
    /// In order of importance.
    wanted: Vec<PageKey>,
    in_progress: HashSet<PageKey>,
    stop: bool,
}

/// Renders pages in the background, always those first that are needed most at the time.
pub struct PageRenderer {
    shared: Arc<(Mutex<Queue>, Condvar)>,
}

impl PageRenderer {
    /// `deliver` is called from the worker threads, with `None` for pages that cannot be rendered.
    pub fn new(
        source: Arc<SourcePdf>,
        deliver: impl Fn(PageKey, Option<Image>) + Clone + Send + 'static,
    ) -> Self {
        let shared = Arc::new((Mutex::new(Queue::default()), Condvar::new()));
        for _ in 0..thread::available_parallelism().map_or(1, |n| n.get().div_ceil(2).min(4)) {
            let (shared, source, deliver) = (shared.clone(), source.clone(), deliver.clone());
            thread::spawn(move || work(&shared, &source, deliver));
        }
        Self { shared }
    }

    /// Replaces the list of images that are to be rendered.
    pub fn request(&self, wanted: Vec<PageKey>) {
        let (queue, signal) = &*self.shared;
        let mut queue = queue.lock().unwrap();
        queue.wanted = wanted;
        let in_progress = std::mem::take(&mut queue.in_progress);
        queue.wanted.retain(|key| !in_progress.contains(key));
        queue.in_progress = in_progress;
        if !queue.wanted.is_empty() {
            signal.notify_all();
        }
    }
}

impl Drop for PageRenderer {
    fn drop(&mut self) {
        let (queue, signal) = &*self.shared;
        queue.lock().unwrap().stop = true;
        signal.notify_all();
    }
}

fn work(
    (queue, signal): &(Mutex<Queue>, Condvar),
    source: &SourcePdf,
    deliver: impl Fn(PageKey, Option<Image>),
) {
    let cache = RenderCache::new();
    loop {
        let key = {
            let mut queue = queue.lock().unwrap();
            loop {
                if queue.stop {
                    return;
                }
                if !queue.wanted.is_empty() {
                    break;
                }
                queue = signal.wait(queue).unwrap();
            }
            let key = queue.wanted.remove(0);
            queue.in_progress.insert(key);
            key
        };
        let image = render_page(source, &cache, key.page, key.scale as f32 / 1000.0);
        // Deliver first: the image must not be requested again in between.
        deliver(key, image);
        queue.lock().unwrap().in_progress.remove(&key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stacking_ignores_light_gray_only() {
        let mut stack = Image::white(4, 1);
        let mut image = Image::white(4, 1);
        image.pixels[0] = Color32::from_gray(151);
        image.pixels[1] = Color32::BLACK;
        image.pixels[2] = Color32::from_rgb(255, 255, 0);
        image.pixels[3] = Color32::from_gray(150);
        blend(&mut stack, &image);
        assert_eq!(stack.pixels[0], Color32::WHITE);
        assert_eq!(stack.pixels[1], Color32::from_gray(128));
        assert_eq!(stack.pixels[2], Color32::from_rgb(255, 255, 128));
        assert_eq!(stack.pixels[3], Color32::from_gray(203));
    }
}
