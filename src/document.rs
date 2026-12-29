//! An open document along with its images.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use eframe::egui::{Context, TextureHandle, TextureOptions};

use crate::crops::Crops;
use crate::editor::Editor;
use crate::page_group::{GroupType, PageGroup};
use crate::pdf::SourcePdf;
use crate::render::{Image, PageKey, PageRenderer};

/// The number of images to keep, of whole pages and thumbnails respectively.
const MAX_PAGES: usize = 6;
const MAX_THUMBNAILS: usize = 300;

struct PageImage {
    /// `None` if the page cannot be rendered.
    texture: Option<TextureHandle>,
    is_thumbnail: bool,
    last_used: u64,
}

/// The images of a group of several pages.
#[derive(Clone)]
pub struct StackImages {
    pub stack: TextureHandle,
    pub thumbnail: TextureHandle,
}

pub enum Lookup {
    Ready(TextureHandle),
    Pending,
    Failed,
}

pub struct OpenDocument {
    pub id: u64,
    pub path: PathBuf,
    pub source: Arc<SourcePdf>,
    pub group_type: GroupType,
    pub editor: Editor,
    /// The revision of the areas that was saved last.
    pub saved_revision: u64,
    /// The latest revision and when it was noticed.
    pub changed: (u64, Instant),
    /// By index of the group.
    pub stacks: HashMap<usize, StackImages>,
    /// Stops the creation of stacks.
    pub cancel: Arc<AtomicBool>,
    renderer: PageRenderer,
    images: HashMap<PageKey, PageImage>,
    wanted: Vec<PageKey>,
    frame: u64,
}

impl OpenDocument {
    pub fn new(
        id: u64,
        path: PathBuf,
        source: Arc<SourcePdf>,
        group_type: GroupType,
        cancel: Arc<AtomicBool>,
        deliver: impl Fn(PageKey, Option<Image>) + Clone + Send + 'static,
    ) -> Self {
        let (width, height) = source.view_size();
        let groups = PageGroup::create(group_type, source.page_count());
        Self {
            id,
            path,
            group_type,
            editor: Editor::new(groups, width, height),
            saved_revision: 0,
            changed: (0, Instant::now()),
            stacks: HashMap::new(),
            cancel,
            renderer: PageRenderer::new(source.clone(), deliver),
            source,
            images: HashMap::new(),
            wanted: Vec::new(),
            frame: 0,
        }
    }

    pub fn crops(&self) -> Crops {
        Crops { group_type: self.group_type, areas: self.editor.all_areas() }
    }

    pub fn add_page_image(&mut self, ctx: &Context, key: PageKey, image: Option<Image>) {
        let texture = image.map(|image| load_texture(ctx, image));
        let image = PageImage { texture, is_thumbnail: false, last_used: self.frame };
        self.images.insert(key, image);
    }

    /// Looks up an image and has it rendered if needed. The images asked for first come first.
    pub fn page_image(&mut self, key: PageKey, is_thumbnail: bool) -> Lookup {
        match self.images.get_mut(&key) {
            Some(image) => {
                image.last_used = self.frame;
                image.is_thumbnail = is_thumbnail;
                image.texture.clone().map_or(Lookup::Failed, Lookup::Ready)
            }
            None => {
                self.wanted.push(key);
                Lookup::Pending
            }
        }
    }

    /// Any image of a page, to be shown until the right one is there.
    pub fn substitute(&self, page: usize) -> Option<TextureHandle> {
        let candidates = self.images.iter().filter(|(key, _)| key.page == page);
        candidates.max_by_key(|(key, _)| key.scale).and_then(|(_, image)| image.texture.clone())
    }

    /// To be called once all images needed for a frame were looked up.
    pub fn end_frame(&mut self) {
        self.renderer.request(std::mem::take(&mut self.wanted));
        self.evict(false, MAX_PAGES);
        self.evict(true, MAX_THUMBNAILS);
        self.frame += 1;
    }

    fn evict(&mut self, thumbnails: bool, limit: usize) {
        let mut unused: Vec<_> = self
            .images
            .iter()
            .filter(|(_, image)| image.is_thumbnail == thumbnails)
            .map(|(key, image)| (image.last_used, *key))
            .collect();
        let Some(excess) = unused.len().checked_sub(limit) else { return };
        unused.sort_unstable_by_key(|(last_used, _)| *last_used);
        for (last_used, key) in unused.into_iter().take(excess) {
            if last_used < self.frame {
                self.images.remove(&key);
            }
        }
    }
}

impl Drop for OpenDocument {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

pub fn load_texture(ctx: &Context, image: Image) -> TextureHandle {
    ctx.load_texture("page", eframe::egui::ColorImage::from(image), TextureOptions::LINEAR)
}
