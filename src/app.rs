//! The user interface.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align, Align2, Button, CentralPanel, Color32, ComboBox, Context, CursorIcon, DragValue,
    Event, FontId, Id, Key, KeyboardShortcut, Layout, Modifiers, Panel, Pos2, ProgressBar,
    Rect, ScrollArea, Sense, Spinner, Stroke, StrokeKind, TextureHandle, Ui, Vec2,
    pos2, vec2,
};

use crate::crops::{self, CropStore, Crops};
use crate::document::{Lookup, OpenDocument, StackImages, load_texture};
use crate::editor::{Alignment, Hover, Mode, View};
use crate::geometry::{Area, Corner, HANDLE_SIZE, Point, pt};
use crate::page_group::GroupType;
use crate::pdf::{LoadError, SourcePdf, write_file};
use crate::ratio::{PRESETS, Preset, Shape};
use crate::render::{Image, PageKey, effective_scale, render_stack, thumbnail};
use crate::settings::{OpenOptions, Settings, WindowState};
use crate::theme::{self, icon};

/// The application that this one takes its idea from.
const ORIGINAL_URL: &str = "https://github.com/abdullah-mazed/pdfscissors";

const COMMAND_SHIFT: Modifiers = Modifiers::COMMAND.plus(Modifiers::SHIFT);
const OPEN: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::O);
const QUICK_OPEN: KeyboardShortcut = KeyboardShortcut::new(COMMAND_SHIFT, Key::O);
const SAVE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::S);
const SAVE_SELECTION: KeyboardShortcut = KeyboardShortcut::new(COMMAND_SHIFT, Key::S);
const COPY: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::C);
const CUT: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::X);
const PASTE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::V);
const DELETE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::NONE, Key::Delete);

/// Dialogs about work in progress appear only if it takes longer than this.
const PATIENCE: Duration = Duration::from_millis(200);

/// Changed crop areas are saved once there was no further change for this long.
const AUTOSAVE_DELAY: Duration = Duration::from_millis(500);

/// What the command line asks for.
#[derive(Default)]
pub struct Startup {
    pub file: Option<PathBuf>,
    pub show_open_dialog: bool,
}

/// What the user can do by means of menus, buttons and shortcuts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    ShowOpenDialog,
    PickFile,
    Save,
    SaveSelection,
    SaveCrops,
    RestoreCrops,
    SetMode(Mode),
    Copy,
    Cut,
    Paste,
    Delete,
    DeleteAll,
    EqualizeWidths,
    EqualizeHeights,
    EqualizeSizes,
    Align(Alignment),
    SplitHorizontally,
    SplitVertically,
    StepView(isize),
    About,
}

/// What the menu to arrange areas contains, in sections.
const ARRANGE: [[(&str, &str, Action); 3]; 3] = [
    [
        (icon::ALIGN_LEFT, "Align Left", Action::Align(Alignment::Left)),
        (icon::ALIGN_CENTER_HORIZONTAL, "Align Center", Action::Align(Alignment::Center)),
        (icon::ALIGN_RIGHT, "Align Right", Action::Align(Alignment::Right)),
    ],
    [
        (icon::ALIGN_TOP, "Align Top", Action::Align(Alignment::Top)),
        (icon::ALIGN_CENTER_VERTICAL, "Align Middle", Action::Align(Alignment::Middle)),
        (icon::ALIGN_BOTTOM, "Align Bottom", Action::Align(Alignment::Bottom)),
    ],
    [
        (icon::ARROWS_HORIZONTAL, "Same Width", Action::EqualizeWidths),
        (icon::ARROWS_VERTICAL, "Same Height", Action::EqualizeHeights),
        (icon::RESIZE, "Same Width and Height", Action::EqualizeSizes),
    ],
];

enum Dialog {
    Message(String),
    About,
    Open { options: OpenOptions, show_advanced: bool, is_new: bool },
    Password {
        path: PathBuf,
        options: OpenOptions,
        as_before: bool,
        reason: String,
        password: String,
    },
    ConfirmDeleteAll,
    ConfirmRestore(Crops),
    ConfirmSave { question: String, path: PathBuf, pages: Vec<(usize, Vec<Area>)> },
}

/// A file that is being opened.
struct Opening {
    id: u64,
    path: PathBuf,
    options: OpenOptions,
    /// Whether to group the pages the way they were when the document was last cropped.
    as_before: bool,
    has_password: bool,
    cancel: Arc<AtomicBool>,
    started: Instant,
    progress: f32,
    message: String,
    /// The document if it is only waiting for its stacked views.
    document: Option<OpenDocument>,
}

/// News from background threads. The numbers tell which document they are about.
enum Message {
    Loaded(u64, Result<Arc<SourcePdf>, LoadError>),
    StackProgress(u64, f32, String),
    Stack(u64, usize, Image, Image),
    StacksDone(u64),
    Page(u64, PageKey, Option<Image>),
    Saved(PathBuf, Result<(), String>),
}

fn load_icon(ctx: &Context) -> TextureHandle {
    let icon = image::load_from_memory(include_bytes!("../res/icon.png")).expect("a valid image");
    // About the size at which it is shown, as scaling down further looks rough.
    let icon = image::imageops::thumbnail(&icon.to_rgba8(), 256, 256);
    let icon = egui::ColorImage::from_rgba_unmultiplied([256, 256], icon.as_raw());
    ctx.load_texture("icon", icon, egui::TextureOptions::LINEAR)
}

pub struct App {
    settings: Settings,
    crop_store: CropStore,
    /// Whether the user knows that crop areas cannot be saved automatically.
    autosave_failed: bool,
    icon: TextureHandle,
    document: Option<OpenDocument>,
    opening: Option<Opening>,
    saving: Option<(PathBuf, Instant)>,
    dialog: Option<Dialog>,
    clipboard: Option<Area>,
    /// The contents of the field to enter a page number.
    go_to_page: String,
    /// Whether to scroll to the current group in the list.
    reveal_group: bool,
    sender: Sender<Message>,
    receiver: Receiver<Message>,
    last_id: u64,
    /// Whether to show files in the default application once they are saved.
    pub open_saved_files: bool,
}

impl App {
    pub fn new(ctx: &Context, settings: Settings, startup: Startup) -> Self {
        theme::apply(ctx);
        let (sender, receiver) = channel();
        let mut app = Self {
            crop_store: CropStore::new(settings.crops_directory()),
            autosave_failed: false,
            settings,
            icon: load_icon(ctx),
            document: None,
            opening: None,
            saving: None,
            dialog: None,
            clipboard: None,
            go_to_page: String::new(),
            reveal_group: false,
            sender,
            receiver,
            last_id: 0,
            open_saved_files: true,
        };
        match startup.file {
            Some(file) if !file.exists() => {
                app.show_message(format!("{} does not exist.", file.display()));
            }
            Some(file) if startup.show_open_dialog => {
                app.remember_directory(&file);
                app.show_open_dialog();
            }
            Some(file) => {
                app.start_opening(ctx, file, app.settings.default_open_options(), true, None);
            }
            None if startup.show_open_dialog => app.show_open_dialog(),
            None => {}
        }
        app
    }

    pub fn document_path(&self) -> Option<&Path> {
        self.document.as_ref().map(|document| document.path.as_path())
    }

    pub fn is_busy(&self) -> bool {
        self.opening.is_some() || self.saving.is_some()
    }

    pub fn areas(&self) -> &[Area] {
        self.document.as_ref().map_or(&[], |document| document.editor.areas())
    }

    fn show_message(&mut self, message: impl Into<String>) {
        self.dialog = Some(Dialog::Message(message.into()));
    }

    fn show_open_dialog(&mut self) {
        self.dialog = Some(Dialog::Open {
            options: self.settings.last_open_options(),
            show_advanced: self.settings.show_advanced(),
            is_new: true,
        });
    }

    fn remember_directory(&mut self, file: &Path) {
        if let Some(directory) = file.canonicalize().ok().as_deref().and_then(Path::parent) {
            self.settings.set_last_directory(directory);
        }
    }

    // Opening files

    /// Loads a file in the background. The current document stays until that succeeds.
    pub fn open(
        &mut self,
        ctx: &Context,
        path: PathBuf,
        options: OpenOptions,
        password: Option<String>,
    ) {
        self.start_opening(ctx, path, options, false, password);
    }

    fn start_opening(
        &mut self,
        ctx: &Context,
        path: PathBuf,
        options: OpenOptions,
        as_before: bool,
        password: Option<String>,
    ) {
        self.last_id += 1;
        let id = self.last_id;
        self.opening = Some(Opening {
            id,
            path: path.clone(),
            options,
            as_before,
            has_password: password.is_some(),
            cancel: Arc::default(),
            started: Instant::now(),
            progress: 0.0,
            message: "Opening pdf...".into(),
            document: None,
        });
        let (sender, ctx) = (self.sender.clone(), ctx.clone());
        thread::spawn(move || {
            let load = || SourcePdf::load(&path, password.as_deref()).map(Arc::new);
            let result = catch_unwind(AssertUnwindSafe(load))
                .unwrap_or_else(|_| Err(LoadError::Other("The PDF is damaged.".into())));
            let _ = sender.send(Message::Loaded(id, result));
            ctx.request_repaint();
        });
    }

    fn loaded(&mut self, ctx: &Context, result: Result<Arc<SourcePdf>, LoadError>) {
        let Some(mut opening) = self.opening.take() else { return };
        let source = match result {
            Ok(source) => source,
            Err(error @ (LoadError::Password | LoadError::OwnerPassword)) => {
                let reason = match (&error, opening.has_password) {
                    (LoadError::Password, false) => "Please enter the password.".into(),
                    _ => error.to_string(),
                };
                self.dialog = Some(Dialog::Password {
                    path: opening.path,
                    options: opening.options,
                    as_before: opening.as_before,
                    reason,
                    password: String::new(),
                });
                return;
            }
            Err(LoadError::Other(error)) => {
                let name = opening.path.display();
                self.show_message(format!("Failed to load {name}.\n\nDetails: {error}"));
                return;
            }
        };

        // This may be the document that is open already.
        self.autosave(None);
        if opening.as_before
            && let Some(group_type) = self.crop_store.last_group_type(source.fingerprint())
        {
            opening.options.group_type = group_type;
        }
        let crops = self.crop_store.load(source.fingerprint(), opening.options.group_type);
        let mut document = self.create_document(ctx, &opening, source);
        if let Some(crops) = crops {
            document.editor.set_all_areas(&crops.areas);
            document.saved_revision = document.editor.revision();
        }
        self.show_with_stacks(ctx, opening, document);
    }

    fn create_document(
        &self,
        ctx: &Context,
        opening: &Opening,
        source: Arc<SourcePdf>,
    ) -> OpenDocument {
        let id = opening.id;
        let (sender, context) = (self.sender.clone(), ctx.clone());
        let deliver = move |key, image| {
            let _ = sender.send(Message::Page(id, key, image));
            context.request_repaint();
        };
        OpenDocument::new(
            id,
            opening.path.clone(),
            source,
            opening.options.group_type,
            opening.cancel.clone(),
            deliver,
        )
    }

    /// Shows a document, after its stacked views are there if that is what the options say.
    fn show_with_stacks(&mut self, ctx: &Context, mut opening: Opening, document: OpenDocument) {
        let has_stacks = self.create_stacks(ctx, &document);
        if has_stacks && opening.options.stacked_view {
            opening.message = "Stacking pages".into();
            opening.document = Some(document);
            self.opening = Some(opening);
        } else {
            self.show_document(document);
        }
    }

    /// Creates the stacked views in the background. Returns whether there are any.
    fn create_stacks(&self, ctx: &Context, document: &OpenDocument) -> bool {
        let stacks: Vec<_> = document
            .editor
            .groups()
            .iter()
            .enumerate()
            .filter(|(_, group)| group.is_stack())
            .map(|(index, group)| (index, group.clone()))
            .collect();
        if stacks.is_empty() {
            return false;
        }
        let (id, source, cancel) = (document.id, document.source.clone(), document.cancel.clone());
        let (sender, ctx) = (self.sender.clone(), ctx.clone());
        let scale = effective_scale(&source, ctx.pixels_per_point());
        let thumbnail_width = (200.0 * ctx.pixels_per_point()) as usize;
        thread::spawn(move || {
            let send = |message| {
                let _ = sender.send(message);
                ctx.request_repaint();
            };
            let total: usize = stacks.iter().map(|(_, group)| group.pages.len()).sum();
            let mut done = 0;
            for (index, group) in stacks {
                let message = format!("Stacking {}", group.name);
                let progress = |pages| {
                    let progress = (done + pages) as f32 / total as f32;
                    send(Message::StackProgress(id, progress, message.clone()));
                };
                progress(0);
                let Some(stack) = render_stack(&source, &group.pages, scale, &cancel, progress)
                else {
                    return;
                };
                let small = thumbnail(&stack, thumbnail_width);
                send(Message::Stack(id, index, stack, small));
                done += group.pages.len();
            }
            send(Message::StacksDone(id));
        });
        true
    }

    fn show_document(&mut self, mut document: OpenDocument) {
        self.autosave(None);
        document.editor.set_ratio(self.settings.shape().ratio());
        if document.source.unreadable_objects() > 0 {
            self.show_message(
                "This PDF is damaged and some of its contents cannot be read. \
                 They will be missing in cropped copies.",
            );
        }
        self.document = Some(document);
        self.reveal_group = true;
    }

    fn cancel_opening(&mut self) {
        // Dropping the document stops its threads.
        self.opening = None;
    }

    fn document_mut(&mut self, id: u64) -> Option<&mut OpenDocument> {
        let opening = self.opening.as_mut().and_then(|opening| opening.document.as_mut());
        self.document.iter_mut().chain(opening).find(|document| document.id == id)
    }

    fn receive(&mut self, ctx: &Context) {
        while let Ok(message) = self.receiver.try_recv() {
            let opening = self.opening.as_mut();
            match message {
                Message::Loaded(id, result) => {
                    if opening.is_some_and(|opening| opening.id == id) {
                        self.loaded(ctx, result);
                    }
                }
                Message::StackProgress(id, progress, message) => {
                    if let Some(opening) = opening.filter(|opening| opening.id == id) {
                        opening.progress = progress;
                        opening.message = message;
                    }
                }
                Message::Stack(id, group, stack, thumbnail) => {
                    if let Some(document) = self.document_mut(id) {
                        let images = StackImages {
                            stack: load_texture(ctx, stack),
                            thumbnail: load_texture(ctx, thumbnail),
                        };
                        document.stacks.insert(group, images);
                    }
                }
                Message::StacksDone(id) => {
                    if opening.is_some_and(|opening| opening.id == id)
                        && let Some(document) = self.opening.take().and_then(|o| o.document)
                    {
                        self.show_document(document);
                    }
                }
                Message::Page(id, key, image) => {
                    if let Some(document) = self.document_mut(id) {
                        document.add_page_image(ctx, key, image);
                    }
                }
                Message::Saved(path, result) => self.saved(&path, result),
            }
        }
    }

    // Saving files

    /// Saves the given pages, after confirmation if that would replace the original file or, in
    /// case of `check_existing`, any other.
    pub fn save(
        &mut self,
        ctx: &Context,
        path: PathBuf,
        pages: Vec<(usize, Vec<Area>)>,
        check_existing: bool,
    ) {
        let Some(document) = &self.document else { return };
        let is_original = match (path.canonicalize(), document.path.canonicalize()) {
            (Ok(target), Ok(original)) => target == original,
            _ => false,
        };
        if is_original {
            let question = "You are about to overwrite the original PDF file. \
                What is outside of the crop areas will no longer be visible.\n\nOverwrite it?";
            self.dialog = Some(Dialog::ConfirmSave { question: question.into(), path, pages });
        } else if check_existing && path.exists() {
            let question = format!("{} already exists. Overwrite it?", path.display());
            self.dialog = Some(Dialog::ConfirmSave { question, path, pages });
        } else {
            self.start_saving(ctx, path, pages);
        }
    }

    fn start_saving(&mut self, ctx: &Context, path: PathBuf, pages: Vec<(usize, Vec<Area>)>) {
        let Some(document) = &self.document else { return };
        self.saving = Some((path.clone(), Instant::now()));
        let (source, sender, ctx) = (document.source.clone(), self.sender.clone(), ctx.clone());
        thread::spawn(move || {
            let save = || write_file(&path, &source.crop(&pages)?).map_err(|e| e.to_string());
            let result = catch_unwind(AssertUnwindSafe(save))
                .unwrap_or_else(|_| Err("The PDF is damaged.".into()));
            let _ = sender.send(Message::Saved(path, result));
            ctx.request_repaint();
        });
    }

    fn saved(&mut self, path: &Path, result: Result<(), String>) {
        self.saving = None;
        let name = path.display();
        if let Err(error) = result {
            self.show_message(format!("Failed to save {name}.\n\nDetails: {error}"));
        } else if self.open_saved_files
            && let Err(error) = open::that_detached(path)
        {
            self.show_message(format!("Saved {name}, but could not open it.\n\nDetails: {error}"));
        }
    }

    /// Everything to be saved: all pages, or the selected area only.
    pub fn pages_to_save(&self, selection_only: bool) -> Vec<(usize, Vec<Area>)> {
        let Some(document) = &self.document else { return Vec::new() };
        let editor = &document.editor;
        if !selection_only {
            return editor.areas_by_page();
        }
        let area = editor.selected_area();
        area.map(|area| (editor.current_page(), vec![area])).into_iter().collect()
    }

    fn suggested_name(&self, selection_only: bool) -> String {
        let Some(document) = &self.document else { return String::new() };
        let name = document.path.file_stem().unwrap_or_default().to_string_lossy();
        if selection_only {
            let digits = document.source.page_count().to_string().len();
            let page = document.editor.current_page() + 1;
            format!("{name}_croppedpage{page:0digits$}.pdf")
        } else {
            format!("{name}_cropped.pdf")
        }
    }

    fn pick_target(&mut self, ctx: &Context, frame: &eframe::Frame, selection_only: bool) {
        let mut dialog = rfd::FileDialog::new()
            .set_parent(frame)
            .add_filter("PDF", &["pdf"])
            .set_file_name(self.suggested_name(selection_only));
        if let Some(directory) = self.document_path().and_then(Path::parent) {
            dialog = dialog.set_directory(directory);
        }
        if let Some(mut path) = dialog.save_file() {
            // The file dialog has asked about existing files, unless the name changes now.
            let is_pdf = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf"));
            if !is_pdf {
                path.add_extension("pdf");
            }
            self.save(ctx, path, self.pages_to_save(selection_only), !is_pdf);
        }
    }

    fn pick_file(
        &mut self,
        ctx: &Context,
        frame: &eframe::Frame,
        options: OpenOptions,
        as_before: bool,
    ) -> bool {
        let mut dialog = rfd::FileDialog::new().set_parent(frame).add_filter("PDF", &["pdf", "PDF"]);
        if let Some(directory) = self.settings.last_directory() {
            dialog = dialog.set_directory(directory);
        }
        let Some(path) = dialog.pick_file() else { return false };
        self.remember_directory(&path);
        self.settings.set_last_open_options(options);
        let _ = self.settings.save();
        self.start_opening(ctx, path, options, as_before, None);
        true
    }

    // Crop areas in files

    /// Saves the areas if they changed, and with a context only once the user has paused.
    fn autosave(&mut self, ctx: Option<&Context>) {
        let Some(document) = &mut self.document else { return };
        let revision = document.editor.revision();
        if revision == document.saved_revision {
            return;
        }
        if let Some(ctx) = ctx {
            if document.changed.0 != revision {
                document.changed = (revision, Instant::now());
            }
            if document.editor.is_dragging() || document.changed.1.elapsed() < AUTOSAVE_DELAY {
                return ctx.request_repaint_after(AUTOSAVE_DELAY);
            }
        }
        document.saved_revision = revision;
        let result = self.crop_store.save(document.source.fingerprint(), &document.crops());
        if let Err(error) = result
            && !std::mem::replace(&mut self.autosave_failed, true)
        {
            eprintln!("Failed to save the crop areas: {error}");
            self.show_message(format!(
                "The crop areas cannot be saved automatically.\n\nDetails: {error}"
            ));
        }
    }

    pub fn save_crops(&mut self, path: &Path) {
        let Some(document) = &self.document else { return };
        if let Err(error) = document.crops().write(path) {
            let name = path.display();
            self.show_message(format!("Failed to save {name}.\n\nDetails: {error}"));
        }
    }

    /// Replaces all areas by those in a file, after confirmation if any would be lost.
    pub fn restore_crops(&mut self, ctx: &Context, path: &Path) {
        let Some(document) = &self.document else { return };
        let crops = match Crops::read(path) {
            Ok(crops) => crops,
            Err(error) => {
                let name = path.display();
                return self.show_message(format!("Failed to read {name}.\n\nDetails: {error}"));
            }
        };
        let is_lost = if crops.group_type == document.group_type {
            let present = document.crops();
            !present.areas.is_empty() && present != crops
        } else {
            let stored = self.crop_store.load(document.source.fingerprint(), crops.group_type);
            stored.is_some_and(|stored| stored != crops)
        };
        if is_lost {
            self.dialog = Some(Dialog::ConfirmRestore(crops));
        } else {
            self.apply_crops(ctx, &crops);
        }
    }

    fn apply_crops(&mut self, ctx: &Context, crops: &Crops) {
        let Some(document) = &mut self.document else { return };
        let left_out = if crops.group_type == document.group_type {
            document.editor.set_all_areas(&crops.areas)
        } else {
            // The pages have to be grouped anew.
            let (path, source) = (document.path.clone(), document.source.clone());
            self.last_id += 1;
            let opening = Opening {
                id: self.last_id,
                path,
                options: OpenOptions {
                    group_type: crops.group_type,
                    ..self.settings.last_open_options()
                },
                as_before: false,
                has_password: false,
                cancel: Arc::default(),
                started: Instant::now(),
                progress: 0.0,
                message: String::new(),
                document: None,
            };
            let mut document = self.create_document(ctx, &opening, source);
            let left_out = document.editor.set_all_areas(&crops.areas);
            self.show_with_stacks(ctx, opening, document);
            left_out
        };
        if left_out > 0 {
            let (areas, are) = if left_out == 1 { ("area", "is") } else { ("areas", "are") };
            self.show_message(format!(
                "This document has fewer pages than the one the crops were made for. \
                 {left_out} crop {areas} {are} left out."
            ));
        }
    }

    fn crops_dialog(&self, frame: &eframe::Frame) -> rfd::FileDialog {
        let dialog = rfd::FileDialog::new()
            .set_parent(frame)
            .add_filter("Crop areas", &[crops::EXTENSION]);
        match self.document_path().and_then(Path::parent) {
            Some(directory) => dialog.set_directory(directory),
            None => dialog,
        }
    }

    // Actions

    pub fn is_enabled(&self, action: Action) -> bool {
        let editor = self.document.as_ref().map(|document| &document.editor);
        match action {
            Action::ShowOpenDialog | Action::PickFile | Action::About => true,
            Action::Save
            | Action::RestoreCrops
            | Action::SetMode(_)
            | Action::StepView(_) => editor.is_some(),
            Action::SaveCrops => {
                editor.is_some_and(|e| e.groups().iter().any(|group| !group.areas.is_empty()))
            }
            Action::Paste => editor.is_some() && self.clipboard.is_some(),
            Action::DeleteAll => !self.areas().is_empty(),
            Action::EqualizeWidths
            | Action::EqualizeHeights
            | Action::EqualizeSizes
            | Action::Align(_) => self.areas().len() > 1,
            Action::Delete => editor.is_some_and(|e| e.selected_count() > 0),
            // These are about a single area.
            Action::SaveSelection
            | Action::Copy
            | Action::Cut
            | Action::SplitHorizontally
            | Action::SplitVertically => editor.is_some_and(|e| e.selected_count() == 1),
        }
    }

    fn perform(&mut self, action: Action, ctx: &Context, frame: &eframe::Frame) {
        if self.is_busy() || !self.is_enabled(action) {
            return;
        }
        match action {
            Action::ShowOpenDialog => return self.show_open_dialog(),
            Action::PickFile => {
                self.pick_file(ctx, frame, self.settings.last_open_options(), true);
                return;
            }
            Action::Save => return self.pick_target(ctx, frame, false),
            Action::SaveSelection => return self.pick_target(ctx, frame, true),
            Action::SaveCrops => {
                let name = self.document_path().and_then(Path::file_stem).unwrap_or_default();
                let name = format!("{}.{}", name.to_string_lossy(), crops::EXTENSION);
                if let Some(path) = self.crops_dialog(frame).set_file_name(name).save_file() {
                    self.save_crops(&path);
                }
                return;
            }
            Action::RestoreCrops => {
                if let Some(path) = self.crops_dialog(frame).pick_file() {
                    self.restore_crops(ctx, &path);
                }
                return;
            }
            Action::About => return self.dialog = Some(Dialog::About),
            Action::DeleteAll => return self.dialog = Some(Dialog::ConfirmDeleteAll),
            _ => {}
        }
        let Some(document) = &mut self.document else { return };
        let editor = &mut document.editor;
        match action {
            Action::SetMode(mode) => editor.set_mode(mode),
            Action::Copy | Action::Cut => {
                self.clipboard = editor.selected_area();
                if let Some(Area { x, y, w, h }) = self.clipboard {
                    // The shortcut to paste is reported only if the system clipboard has text.
                    ctx.copy_text(format!("{x} {y} {w} {h}"));
                }
                if action == Action::Cut {
                    editor.delete_selected();
                }
            }
            Action::Paste => {
                if let Some(area) = self.clipboard {
                    editor.paste(area);
                }
            }
            Action::Delete => {
                editor.delete_selected();
            }
            Action::EqualizeWidths => editor.equalize_widths(),
            Action::EqualizeHeights => editor.equalize_heights(),
            Action::EqualizeSizes => editor.equalize_sizes(),
            Action::Align(alignment) => editor.align(alignment),
            Action::SplitHorizontally => editor.split_horizontally(),
            Action::SplitVertically => editor.split_vertically(),
            Action::StepView(offset) => editor.step_view(offset),
            _ => {}
        }
    }

    fn shortcuts(&mut self, ctx: &Context) -> Option<Action> {
        // Those with more modifiers go first, as the others match them as well.
        let shortcuts = [
            (QUICK_OPEN, Action::PickFile),
            (OPEN, Action::ShowOpenDialog),
            (SAVE_SELECTION, Action::SaveSelection),
            (SAVE, Action::Save),
        ];
        for (shortcut, action) in shortcuts {
            if ctx.input_mut(|input| input.consume_shortcut(&shortcut)) {
                return Some(action);
            }
        }
        // The rest is needed by text fields.
        if ctx.egui_wants_keyboard_input() {
            return None;
        }
        let action = ctx.input_mut(|input| {
            for event in &input.events {
                match event {
                    Event::Copy => return Some(Action::Copy),
                    Event::Cut => return Some(Action::Cut),
                    Event::Paste(_) => return Some(Action::Paste),
                    _ => {}
                }
            }
            // Keyboards of Macs have no other key to delete.
            let delete = input.consume_key(Modifiers::NONE, Key::Delete)
                || input.consume_key(Modifiers::NONE, Key::Backspace);
            delete.then_some(Action::Delete)
        });
        if action.is_some() {
            return action;
        }
        let step = ctx.input_mut(|input| {
            let down = input.consume_key(Modifiers::NONE, Key::ArrowDown);
            let up = input.consume_key(Modifiers::NONE, Key::ArrowUp);
            down as isize - up as isize
        });
        if step != 0
            && let Some(document) = &mut self.document
        {
            let editor = &mut document.editor;
            let last = editor.groups().len() - 1;
            let group = editor.current_group().saturating_add_signed(step).min(last);
            if group != editor.current_group() {
                editor.select_group(group);
                self.reveal_group = true;
            }
        }
        None
    }

    // Panels

    fn menu_bar(&self, ui: &mut Ui) -> Option<Action> {
        let mut chosen = None;
        let mut item = |ui: &mut Ui, text: &str, shortcut: Option<&KeyboardShortcut>, action| {
            let mut button = Button::new(text);
            if let Some(shortcut) = shortcut {
                button = button.shortcut_text(ui.ctx().format_shortcut(shortcut));
            }
            if ui.add_enabled(self.is_enabled(action), button).clicked() {
                chosen = Some(action);
                ui.close();
            }
        };
        egui::MenuBar::new().ui(ui, |ui| {
            ui.menu_button("File", |ui| {
                item(ui, "Open ...", Some(&OPEN), Action::ShowOpenDialog);
                item(ui, "Quick Open ...", Some(&QUICK_OPEN), Action::PickFile);
                item(ui, "Crop & Save", Some(&SAVE), Action::Save);
                let text = "Crop & Save Current Selection";
                item(ui, text, Some(&SAVE_SELECTION), Action::SaveSelection);
                ui.separator();
                item(ui, "Save Crops ...", None, Action::SaveCrops);
                item(ui, "Restore Crops ...", None, Action::RestoreCrops);
            });
            ui.menu_button("Edit", |ui| {
                item(ui, "Copy", Some(&COPY), Action::Copy);
                item(ui, "Cut", Some(&CUT), Action::Cut);
                item(ui, "Paste", Some(&PASTE), Action::Paste);
                item(ui, "Delete", Some(&DELETE), Action::Delete);
            });
            ui.menu_button("Arrange", |ui| {
                for (index, section) in ARRANGE.into_iter().enumerate() {
                    if index > 0 {
                        ui.separator();
                    }
                    for (_, text, action) in section {
                        item(ui, text, None, action);
                    }
                }
            });
            ui.menu_button("Help", |ui| {
                item(ui, "About", None, Action::About);
            });
        });
        chosen
    }

    fn toolbar(&self, ui: &mut Ui) -> Option<Action> {
        const DELETE_ALL: &str = "Delete all crop areas";
        let mode = self.document.as_ref().map(|document| document.editor.mode());
        let groups = [
            &[
                (icon::SELECTION_PLUS, "Draw an area for cropping", Action::SetMode(Mode::Draw)),
                (
                    icon::CURSOR,
                    "Select and resize an already created crop area",
                    Action::SetMode(Mode::Select),
                ),
            ][..],
            &[
                (
                    icon::ARROWS_HORIZONTAL,
                    "Give areas the same width",
                    Action::EqualizeWidths,
                ),
                (icon::ARROWS_VERTICAL, "Give areas the same height", Action::EqualizeHeights),
                (
                    icon::SQUARE_SPLIT_HORIZONTAL,
                    "Split area into two equal areas side by side",
                    Action::SplitHorizontally,
                ),
                (
                    icon::SQUARE_SPLIT_VERTICAL,
                    "Split area into two equal areas one above the other",
                    Action::SplitVertically,
                ),
            ],
            &[
                (icon::ERASER, "Delete selected crop area", Action::Delete),
                (icon::TRASH, DELETE_ALL, Action::DeleteAll),
            ],
        ];
        let mut chosen = None;
        let is_wide = ui.available_width() > 640.0;
        let save = |ui: &mut Ui, chosen: &mut Option<Action>| {
            let enabled = self.is_enabled(Action::Save);
            let text = format!("{}  Crop & Save", icon::SCISSORS);
            let button = theme::primary_button(ui, enabled, text);
            if theme::labeled(button, enabled, false, "Crop and save to another PDF").clicked() {
                *chosen = Some(Action::Save);
            }
            let enabled = self.is_enabled(Action::SaveSelection);
            let label = "Crop current selection and save to another PDF";
            if theme::icon_button(ui, enabled, false, icon::EXPORT, label).clicked() {
                *chosen = Some(Action::SaveSelection);
            }
        };
        let open = |ui: &mut Ui, chosen: &mut Option<Action>| {
            let open = ui.button(format!("{}  Open", icon::FOLDER_OPEN));
            if theme::labeled(open, true, false, "Open a PDF file").clicked() {
                *chosen = Some(Action::ShowOpenDialog);
            }
        };
        let arrange = |ui: &mut Ui, chosen: &mut Option<Action>| {
            let enabled = self.is_enabled(Action::EqualizeSizes);
            let label = "Align areas or make them the same size";
            let button = theme::icon_button(ui, enabled, false, icon::ALIGN_LEFT, label);
            egui::Popup::menu(&button).show(|ui| {
                for (index, section) in ARRANGE.into_iter().enumerate() {
                    if index > 0 {
                        ui.separator();
                    }
                    for (icon, text, action) in section {
                        if ui.button(format!("{icon}  {text}")).clicked() {
                            *chosen = Some(action);
                            ui.close();
                        }
                    }
                }
            });
        };
        let tools = |ui: &mut Ui, chosen: &mut Option<Action>| {
            for (index, group) in groups.into_iter().enumerate() {
                if is_wide || index > 0 {
                    ui.add_space(2.0);
                    ui.add(egui::Separator::default().vertical().shrink(5.0));
                    ui.add_space(2.0);
                }
                for (icon, label, action) in group {
                    let selected = mode.is_some_and(|mode| *action == Action::SetMode(mode));
                    let enabled = self.is_enabled(*action);
                    if theme::icon_button(ui, enabled, selected, icon, label).clicked() {
                        *chosen = Some(*action);
                    }
                    if *action == Action::EqualizeHeights {
                        arrange(ui, chosen);
                    }
                }
            }
        };
        // Rows are as high as the buttons, which centers what is lower.
        ui.spacing_mut().interact_size.y = theme::ICON_BUTTON.y;
        ui.spacing_mut().item_spacing.x = 4.0;
        ui.horizontal(|ui| {
            open(ui, &mut chosen);
            if is_wide {
                tools(ui, &mut chosen);
            }
            let layout = Layout::right_to_left(Align::Center);
            ui.with_layout(layout, |ui| save(ui, &mut chosen));
        });
        if !is_wide {
            ui.horizontal(|ui| tools(ui, &mut chosen));
        }
        chosen
    }

    fn bottom_bar(&mut self, ui: &mut Ui) -> Option<Action> {
        let mut chosen = None;
        let Some(document) = &mut self.document else {
            ui.weak("No file is open.");
            return None;
        };
        let editor = &mut document.editor;
        ui.horizontal_wrapped(|ui| {
            let label = |view: &View| match view {
                View::Stacked => "Stacked view".to_owned(),
                View::Page(page) => format!("Page {}", page + 1),
            };
            let views = editor.views();
            let current = editor.view();
            let has_choice = views.len() > 1;
            let is_first = views.first() == Some(&current);
            let is_last = views.last() == Some(&current);
            if has_choice {
                let label = "Back one page";
                if theme::icon_button(ui, !is_first, false, icon::CARET_LEFT, label).clicked() {
                    chosen = Some(Action::StepView(-1));
                }
            }
            ui.add_enabled_ui(has_choice, |ui| {
                let response = ComboBox::from_id_salt("view")
                    .selected_text(label(&current))
                    .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                    .show_ui(ui, |ui| {
                        ui.horizontal(|ui| {
                            let text = ui.label("Go to page");
                            let field = egui::TextEdit::singleline(&mut self.go_to_page);
                            let field = ui.add(field.desired_width(50.0)).labelled_by(text.id);
                            if field.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter)) {
                                if let Ok(page @ 1..) = self.go_to_page.trim().parse::<usize>() {
                                    editor.set_view(View::Page(page - 1));
                                }
                                self.go_to_page.clear();
                                ui.close();
                            }
                        });
                        for view in &views {
                            if ui.selectable_label(*view == current, label(view)).clicked() {
                                editor.set_view(*view);
                                ui.close();
                            }
                        }
                    })
                    .response;
                response.widget_info(|| {
                    let mut info = egui::WidgetInfo::labeled(egui::Role::ComboBox, has_choice, "View");
                    info.current_text_value = Some(label(&current));
                    info
                });
            });
            if has_choice {
                let label = "Forward one page";
                if theme::icon_button(ui, !is_last, false, icon::CARET_RIGHT, label).clicked() {
                    chosen = Some(Action::StepView(1));
                }
            }

            separate(ui, 200.0);
            if let Some(shape) = shape_selector(ui, self.settings.shape()) {
                self.settings.set_shape(shape);
                editor.set_ratio(shape.ratio());
            }

            separate(ui, 400.0);
            let selected = editor.selected_area();
            let mut area = selected.unwrap_or_default();
            let (width, height) = document.source.view_size();
            ui.horizontal(|ui| {
                if selected.is_none() {
                    ui.disable();
                }
                let (right, bottom) = (width - area.w, height - area.h);
                let fields = [
                    ("X", &mut area.x, 0..=right),
                    ("Y", &mut area.y, 0..=bottom),
                    ("Width", &mut area.w, 1..=width),
                    ("Height", &mut area.h, 1..=height),
                ];
                for (name, value, range) in fields {
                    let label = ui.weak(name);
                    // An invalid range would alter the zeros shown without a selection.
                    let range = if selected.is_some() { range } else { 0..=0 };
                    let field = DragValue::new(value).range(range).update_while_editing(false);
                    ui.add_sized([52.0, 26.0], field).labelled_by(label.id);
                    ui.add_space(4.0);
                }
            });
            if selected.is_some_and(|selected| selected != area) {
                editor.set_selected_area(area);
            }
        });
        chosen
    }

    fn group_list(&mut self, ui: &mut Ui) {
        const PADDING: f32 = 8.0;
        let Some(document) = &mut self.document else { return };
        let palette = theme::palette(ui);
        let (page_width, page_height) = document.source.size();
        let bar = ui.spacing().scroll.allocated_width();
        let space = (ui.available_width() - 2.0 * PADDING - bar).max(20.0);
        // Pages may be extremely narrow or flat.
        let scale = (space / page_width).min(2.0 * space / page_height);
        let size = vec2(page_width, page_height) * scale;
        let text_height = ui.text_style_height(&egui::TextStyle::Body);
        let row_height = size.y + text_height + 3.0 * PADDING;
        let row_distance = row_height + ui.spacing().item_spacing.y;

        // Avoid rendering anew at every step while the panel is being resized.
        let pixels_per_point = ui.ctx().pixels_per_point();
        let pixels = (size.x * pixels_per_point / 64.0).ceil() * 64.0;
        let render_scale = effective_scale(&document.source, pixels / page_width);
        let (view_width, view_height) = document.source.view_size();
        let area_scale = vec2(size.x / view_width as f32, size.y / view_height as f32);

        let mut list = ScrollArea::vertical().id_salt(document.id).auto_shrink(false);
        if std::mem::take(&mut self.reveal_group) {
            let top = row_distance * document.editor.current_group() as f32;
            let offset = top - (ui.available_height() - row_height) / 2.0;
            list = list.vertical_scroll_offset(offset.max(0.0));
        }
        let count = document.editor.groups().len();
        let mut clicked = None;
        list.show_rows(ui, row_height, count, |ui, rows| {
            for index in rows {
                let (rect, response) =
                    ui.allocate_exact_size(vec2(ui.available_width(), row_height), Sense::click());
                let group = &document.editor.groups()[index];
                let is_current = index == document.editor.current_group();
                let (name, areas) = (group.name.clone(), group.areas.clone());
                let single_page = (!group.is_stack()).then(|| group.pages[0]);
                response.widget_info(|| {
                    egui::WidgetInfo::selected(egui::Role::Button, true, is_current, &name)
                });
                if response.clicked() {
                    clicked = Some(index);
                }

                let painter = ui.painter();
                if is_current {
                    painter.rect_filled(rect, 10.0, palette.accent_soft);
                } else if response.hovered() {
                    painter.rect_filled(rect, 10.0, palette.hovered);
                }
                let left = rect.center().x - size.x / 2.0;
                let page = Rect::from_min_size(pos2(left, rect.top() + PADDING), size);
                let texture = match single_page {
                    None => document.stacks.get(&index).map(|images| images.thumbnail.clone()),
                    Some(page) => {
                        let key = PageKey { page, scale: (render_scale * 1000.0) as u32 };
                        match document.page_image(key, true) {
                            Lookup::Ready(texture) => Some(texture),
                            Lookup::Pending => document.substitute(page),
                            Lookup::Failed => None,
                        }
                    }
                };
                paint_page(painter, page, texture.as_ref(), true);
                for area in &areas {
                    let rect = to_screen(*area, page.min, area_scale);
                    let color = theme::AREA_SELECTED;
                    painter.rect_filled(rect, 1.0, color.gamma_multiply(0.25));
                    painter.rect_stroke(rect, 1.0, Stroke::new(1.0, color), StrokeKind::Middle);
                }
                painter.text(
                    pos2(rect.center().x, rect.bottom() - PADDING),
                    Align2::CENTER_BOTTOM,
                    &name,
                    egui::TextStyle::Body.resolve(ui.style()),
                    if is_current { palette.accent_text } else { palette.text },
                );
            }
        });
        if let Some(index) = clicked {
            document.editor.select_group(index);
        }
    }

    /// What is shown as long as no file is open.
    fn start_screen(&self, ui: &mut Ui) -> Option<Action> {
        let height = 250.0;
        let mut chosen = None;
        ui.vertical_centered(|ui| {
            ui.add_space(((ui.available_height() - height) / 2.0).max(0.0));
            ui.add(egui::Image::new(&self.icon).fit_to_exact_size(Vec2::splat(112.0)));
            ui.add_space(14.0);
            ui.heading("Crop the pages of a PDF");
            ui.weak("Cut off margins, or split pages into several.");
            ui.add_space(14.0);
            let shortcut = ui.ctx().format_shortcut(&OPEN);
            if theme::primary_button(ui, true, format!("Open PDF...   {shortcut}")).clicked() {
                chosen = Some(Action::ShowOpenDialog);
            }
        });
        chosen
    }

    fn page_view(&mut self, ui: &mut Ui) -> Option<Action> {
        let Some(document) = &mut self.document else { return self.start_screen(ui) };
        let (width, height) = document.source.view_size();
        let size = vec2(width as f32, height as f32);
        let source = egui::scroll_area::ScrollSource {
            drag: egui::scroll_area::DragScroll::Never,
            ..Default::default()
        };
        // Fading out the edges would hide what is to be cropped.
        ui.spacing_mut().scroll.fade.strength = 0.0;
        let area = ScrollArea::both().id_salt(("page", document.id)).auto_shrink(false);
        area.scroll_source(source).show(ui, |ui| {
            let margin = Vec2::splat(24.0);
            let space = ui.available_size().max(size + 2.0 * margin);
            let (outer, _) = ui.allocate_exact_size(space, Sense::hover());
            let pixels_per_point = ui.ctx().pixels_per_point();
            let origin = outer.center() - size / 2.0;
            let origin = (origin.to_vec2() * pixels_per_point).round() / pixels_per_point;
            let page = Rect::from_min_size(origin.to_pos2(), size);

            let view = document.editor.view();
            let (texture, notice) = match view {
                View::Stacked => {
                    let images = document.stacks.get(&document.editor.current_group());
                    let notice = "The stacked view is being created.\n\
                        View individual pages using the toolbar below.";
                    (images.map(|images| images.stack.clone()), notice)
                }
                View::Page(page) => {
                    let scale = effective_scale(&document.source, pixels_per_point);
                    let key = PageKey { page, scale: (scale * 1000.0) as u32 };
                    match document.page_image(key, false) {
                        Lookup::Ready(texture) => (Some(texture), ""),
                        Lookup::Pending => (document.substitute(page), ""),
                        Lookup::Failed => (None, "This page cannot be displayed."),
                    }
                }
            };
            let painter = ui.painter();
            paint_page(painter, page, texture.as_ref(), false);
            if texture.is_none() {
                let font = FontId::proportional(14.0);
                painter.text(page.center(), Align2::CENTER_CENTER, notice, font, theme::NOTICE);
            }

            let to_page = |p: Pos2| {
                let p = p - page.min;
                pt(p.x.round() as i32, p.y.round() as i32)
            };
            // Handles at the edge of the page reach beyond it.
            let sensitive = page.expand(HANDLE_SIZE as f32);
            let response = ui.interact(sensitive, Id::unique("page area"), Sense::drag());
            response.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::Image, true, "Page with crop areas")
            });
            handle_pointer(ui, &response, &mut document.editor, to_page);

            let painter = ui.painter();
            let editor = &document.editor;
            for (index, area) in editor.areas().iter().enumerate() {
                let is_main = editor.selected() == Some(index);
                paint_area(painter, *area, page.min, index, editor.is_selected(index), is_main);
            }
        });
        None
    }

    // Dialogs

    fn dialogs(&mut self, ctx: &Context, frame: &eframe::Frame) {
        self.progress_dialogs(ctx);
        let Some(mut dialog) = self.dialog.take() else { return };
        // A new dialog may be set meanwhile, which then takes precedence.
        let keep = match &mut dialog {
            Dialog::Message(text) => message_dialog(ctx, text),
            Dialog::About => about_dialog(ctx, &self.icon),
            Dialog::Open { options, show_advanced, is_new } => {
                self.open_dialog(ctx, frame, options, show_advanced, is_new)
            }
            Dialog::Password { path, options, as_before, reason, password } => {
                let answer = password_dialog(ctx, path, reason, password);
                if answer == Some(true) {
                    let password = std::mem::take(password);
                    self.start_opening(ctx, path.clone(), *options, *as_before, Some(password));
                }
                answer.is_none()
            }
            Dialog::ConfirmDeleteAll => {
                let count = self.areas().len();
                let plural = if count > 1 { "s" } else { "" };
                let question = format!("Delete {count} crop area{plural}?");
                let answer = question_dialog(ctx, "Delete crop areas", &question, "Delete");
                if answer == Some(true)
                    && let Some(document) = &mut self.document
                {
                    document.editor.delete_all();
                }
                answer.is_none()
            }
            Dialog::ConfirmRestore(crops) => {
                let question = "The present crop areas will be replaced by those in the file.";
                let answer = question_dialog(ctx, "Restore crops", question, "Replace");
                if answer == Some(true) {
                    self.apply_crops(ctx, crops);
                }
                answer.is_none()
            }
            Dialog::ConfirmSave { question, path, pages } => {
                let answer = question_dialog(ctx, "Overwrite file", question, "Overwrite");
                if answer == Some(true) {
                    self.start_saving(ctx, path.clone(), std::mem::take(pages));
                }
                answer.is_none()
            }
        };
        if keep && self.dialog.is_none() {
            self.dialog = Some(dialog);
        }
    }

    fn progress_dialogs(&mut self, ctx: &Context) {
        if let Some((path, started)) = &self.saving {
            if started.elapsed() < PATIENCE {
                ctx.request_repaint_after(PATIENCE);
                return;
            }
            theme::modal(ctx, "saving").show(ctx, |ui| {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                ui.horizontal(|ui| {
                    ui.add(Spinner::new());
                    ui.label(format!("Saving {name}..."));
                });
            });
        }
        let Some(opening) = &self.opening else { return };
        if opening.started.elapsed() < PATIENCE {
            ctx.request_repaint_after(PATIENCE);
            return;
        }
        let response = theme::modal(ctx, "opening").show(ctx, |ui| {
            ui.set_width(400.0);
            if opening.document.is_some() {
                ui.heading("Stacking pages");
                ui.weak("The pages are shown on top of each other, so that you can crop them together.");
            } else {
                ui.heading("Opening PDF");
            }
            ui.add_space(14.0);
            ui.add(ProgressBar::new(opening.progress).desired_height(8.0).animate(true));
            ui.horizontal(|ui| {
                ui.weak(&opening.message);
                let layout = Layout::right_to_left(Align::Center);
                ui.with_layout(layout, |ui| ui.button("Cancel").clicked()).inner
            })
            .inner
        });
        if response.inner || ctx.input(|input| input.key_pressed(Key::Escape)) {
            self.cancel_opening();
        }
    }

    /// Returns whether the dialog stays open, as do the following.
    fn open_dialog(
        &mut self,
        ctx: &Context,
        frame: &eframe::Frame,
        options: &mut OpenOptions,
        show_advanced: &mut bool,
        is_new: &mut bool,
    ) -> bool {
        let mut pick = ctx.input_mut(|input| input.consume_shortcut(&OPEN));
        let response = theme::modal(ctx, "open").show(ctx, |ui| {
            ui.set_width(400.0);
            ui.heading("Open PDF");
            ui.weak("Which pages do you want to crop together?");
            ui.add_space(10.0);
            for (group_type, icon, title, explanation) in [
                (
                    GroupType::All,
                    icon::STACK,
                    "All pages together",
                    "The easiest way: every page is cropped alike.",
                ),
                (
                    GroupType::OddEven,
                    icon::BOOK_OPEN,
                    "Odd and even pages separately",
                    "For books whose left and right margins differ.",
                ),
                (
                    GroupType::Individual,
                    icon::FILES,
                    "Every page separately",
                    "Each page has crop areas of its own.",
                ),
            ] {
                let selected = options.group_type == group_type;
                if theme::option_card(ui, selected, icon, title, explanation).clicked() {
                    options.group_type = group_type;
                }
            }
            ui.add_space(6.0);
            let (verb, caret) = match *show_advanced {
                true => ("Hide", icon::CARET_DOWN),
                false => ("Show", icon::CARET_RIGHT),
            };
            let label = format!("{verb} advanced options");
            let toggle = ui.add(Button::new(format!("{caret} {label}")).frame_when_inactive(false));
            toggle.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
            if toggle.clicked() {
                *show_advanced = !*show_advanced;
            }
            if *show_advanced {
                let text = "Wait for the stacked view that helps cropping";
                ui.checkbox(&mut options.stacked_view, text);
            }
            ui.add_space(12.0);
            let (confirm, cancel) = buttons(ui, "Open...", Some("Cancel"), false);
            if std::mem::take(is_new) {
                confirm.request_focus();
            }
            pick |= confirm.clicked();
            cancel.is_some_and(|cancel| cancel.clicked())
        });
        if pick {
            self.settings.set_show_advanced(*show_advanced);
            return !self.pick_file(ctx, frame, *options, false);
        }
        !(response.inner || response.should_close())
    }

    fn track_window(&mut self, ctx: &Context) {
        let (position, size, maximized) = ctx.input(|input| {
            let viewport = input.viewport();
            let position = viewport.outer_rect.map(|rect| rect.min.into());
            (position, viewport.inner_rect.map(|rect| rect.size().into()), viewport.maximized)
        });
        let maximized = maximized.unwrap_or(false);
        let last = self.settings.window();
        // Remember the size the window has when it is not maximized.
        let window = match size {
            Some(size) if !maximized => WindowState { position, size, maximized },
            _ => WindowState { maximized, ..last },
        };
        self.settings.set_window(window);
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        let ctx = &ui.ctx().clone();
        self.receive(ctx);
        self.track_window(ctx);

        let mut action = None;
        if self.dialog.is_none() && !self.is_busy() {
            action = self.shortcuts(ctx);
        }
        let bar = theme::bar_frame(ui);
        let menu = Panel::top("menu").show_separator_line(false);
        menu.frame(bar.inner_margin(egui::Margin { left: 10, right: 10, top: 4, bottom: 0 })).show(ui, |ui| action = action.or(self.menu_bar(ui)));
        Panel::top("toolbar").frame(bar).show(ui, |ui| action = action.or(self.toolbar(ui)));
        Panel::bottom("status").frame(bar).show(ui, |ui| {
            action = action.or(self.bottom_bar(ui));
        });
        if self.document.is_some() {
            // The page comes before its thumbnails, but panels must be laid out first.
            let list = Panel::left("groups").resizable(true).default_size(150.0);
            list.size_range(80.0..=400.0).show(ui, |ui| self.group_list(ui));
        }
        let canvas = egui::Frame::new().fill(theme::palette(ui).canvas);
        CentralPanel::default().frame(canvas).show(ui, |ui| action = action.or(self.page_view(ui)));
        if let Some(document) = &mut self.document {
            document.end_frame();
        }

        if let Some(action) = action {
            self.perform(action, ctx, frame);
        }
        self.dialogs(ctx, frame);
        self.autosave(Some(ctx));
    }

    fn on_exit(&mut self) {
        self.autosave(None);
        if let Err(error) = self.settings.save() {
            eprintln!("Failed to save the settings: {error}");
        }
    }
}

/// Begins another section of a bar, in a new row if there is less space left than it needs.
fn separate(ui: &mut Ui, needed: f32) {
    if ui.available_size_before_wrap().x < needed {
        ui.end_row();
    } else {
        ui.separator();
    }
}

/// Returns the shape once another one is chosen.
fn shape_selector(ui: &mut Ui, current: Shape) -> Option<Shape> {
    const ANY: &str = "Any shape";
    let mut chosen = None;
    let response = ComboBox::from_id_salt("shape")
        .selected_text(current.name().unwrap_or(ANY))
        .width(135.0)
        .height(520.0)
        .show_ui(ui, |ui| {
            const COLUMN: f32 = 204.0;
            ui.set_min_width(2.0 * COLUMN + ui.spacing().item_spacing.x);
            if ui.selectable_label(current.preset.is_none(), ANY).clicked() {
                chosen = Some(Shape { preset: None, ..current });
            }
            // Two columns show everything without scrolling.
            let mut list = |ui: &mut Ui, (title, presets): &(&str, &'static [Preset])| {
                ui.add_space(6.0);
                ui.label(egui::RichText::new(*title).small().weak());
                for preset in *presets {
                    let size = format!("{} \u{d7} {}", preset.width, preset.height);
                    let is_current = current.name() == Some(preset.name);
                    let button = Button::selectable(is_current, preset.name).shortcut_text(size);
                    if ui.add(button).clicked() {
                        chosen = Some(Shape { preset: Some(preset), ..current });
                    }
                }
            };
            ui.horizontal_top(|ui| {
                for column in PRESETS.chunks(2) {
                    ui.allocate_ui_with_layout(
                        vec2(COLUMN, 0.0),
                        Layout::top_down_justified(Align::Min),
                        |ui| {
                            ui.set_width(COLUMN);
                            ui.spacing_mut().item_spacing.y = 1.0;
                            column.iter().for_each(|group| list(ui, group));
                        },
                    );
                }
            });
        })
        .response;
    response.widget_info(|| {
        let mut info = egui::WidgetInfo::labeled(egui::Role::ComboBox, true, "Shape of crop areas");
        info.current_text_value = Some(current.name().unwrap_or(ANY).to_owned());
        info
    });
    response.on_hover_text("Keep crop areas in the proportions of a screen or page");
    let label = "Switch between portrait and landscape";
    let can_rotate = current.ratio().is_some();
    let rotate = icon::DEVICE_ROTATE;
    if theme::icon_button(ui, can_rotate, can_rotate && current.landscape, rotate, label).clicked() {
        chosen = Some(Shape { landscape: !current.landscape, ..current });
    }
    chosen
}

fn handle_pointer(
    ui: &Ui,
    response: &egui::Response,
    editor: &mut crate::editor::Editor,
    to_page: impl Fn(Pos2) -> Point,
) {
    if response.drag_started_by(egui::PointerButton::Primary)
        && let Some(origin) = ui.input(|input| input.pointer.press_origin())
    {
        // Take the pointer away from fields being edited.
        ui.memory_mut(|memory| {
            if let Some(focused) = memory.focused() {
                memory.surrender_focus(focused);
            }
        });
        let extend = ui.input(|input| input.modifiers.shift || input.modifiers.command);
        if extend && editor.mode() == Mode::Select {
            editor.toggle_selected(to_page(origin));
        } else {
            editor.press(to_page(origin));
        }
    }
    if response.dragged_by(egui::PointerButton::Primary)
        && let Some(position) = response.interact_pointer_pos()
    {
        editor.drag_to(to_page(position));
    }
    if response.drag_stopped_by(egui::PointerButton::Primary) {
        editor.release();
    }
    if let Some(position) = response.hover_pos() {
        ui.ctx().set_cursor_icon(match editor.hover(to_page(position)) {
            Hover::Draw => CursorIcon::Crosshair,
            Hover::Corner(Corner::TopLeft | Corner::BottomRight) => CursorIcon::ResizeNwSe,
            Hover::Corner(Corner::TopRight | Corner::BottomLeft) => CursorIcon::ResizeNeSw,
            Hover::Area => CursorIcon::PointingHand,
            Hover::Nothing => CursorIcon::Default,
        });
    }
}

fn to_screen(area: Area, origin: Pos2, scale: Vec2) -> Rect {
    let min = origin + vec2(area.x as f32, area.y as f32) * scale;
    Rect::from_min_size(min, vec2(area.w as f32, area.h as f32) * scale)
}

fn paint_page(
    painter: &egui::Painter,
    rect: Rect,
    texture: Option<&TextureHandle>,
    is_thumbnail: bool,
) {
    painter.add(theme::page_shadow(is_thumbnail).as_shape(rect, 0.0));
    painter.rect_filled(rect, 0.0, Color32::WHITE);
    if let Some(texture) = texture {
        let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        painter.image(texture.id(), rect, whole, Color32::WHITE);
    }
    let edge = Stroke::new(1.0, Color32::from_black_alpha(40));
    painter.rect_stroke(rect, 0.0, edge, StrokeKind::Outside);
}

/// Only the main one of the selected areas has handles.
fn paint_area(
    painter: &egui::Painter,
    area: Area,
    origin: Pos2,
    index: usize,
    selected: bool,
    is_main: bool,
) {
    let rect = to_screen(area, origin, Vec2::splat(1.0));
    let color = if selected { theme::AREA_SELECTED } else { theme::AREA };
    painter.rect_filled(rect, 0.0, color.gamma_multiply(if selected { 0.2 } else { 0.16 }));
    // The light line sets the area off from dark pages.
    let light = Stroke::new(1.0, Color32::from_white_alpha(200));
    painter.rect_stroke(rect, 0.0, light, StrokeKind::Outside);
    painter.rect_stroke(rect, 0.0, Stroke::new(1.5, color), StrokeKind::Inside);

    let clipped = painter.with_clip_rect(rect.intersect(painter.clip_rect()));
    let number = (index + 1).to_string();
    let text = clipped.layout_no_wrap(number, theme::strong_font(13.0), Color32::WHITE);
    let size = vec2((text.size().x + 14.0).max(24.0), 24.0);
    let badge = Rect::from_min_size(rect.min + Vec2::splat(8.0), size);
    clipped.rect_filled(badge, 12.0, color);
    clipped.galley(badge.center() - text.size() / 2.0, text, Color32::WHITE);

    if is_main {
        let corners = [rect.left_top(), rect.right_top(), rect.right_bottom(), rect.left_bottom()];
        for corner in corners {
            painter.circle(corner, 5.0, Color32::WHITE, Stroke::new(2.0, color));
        }
    }
}

/// Lays out buttons at the lower right, the one to confirm last.
fn buttons(
    ui: &mut Ui,
    confirm: &str,
    cancel: Option<&str>,
    is_dangerous: bool,
) -> (egui::Response, Option<egui::Response>) {
    ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
        ui.spacing_mut().button_padding = theme::LARGE_PADDING;
        let confirm = match is_dangerous {
            true => theme::danger_button(ui, confirm),
            false => theme::primary_button(ui, true, confirm),
        };
        (confirm, cancel.map(|cancel| ui.button(cancel)))
    })
    .inner
}

fn message_dialog(ctx: &Context, text: &str) -> bool {
    let response = theme::modal(ctx, "message").show(ctx, |ui| {
        ui.set_width(380.0);
        ui.label(text);
        ui.add_space(12.0);
        buttons(ui, "OK", None, false).0.clicked()
    });
    let confirmed = ctx.input(|input| input.key_pressed(Key::Enter));
    !(response.inner || confirmed || response.should_close())
}

/// Returns the answer once there is one.
fn question_dialog(ctx: &Context, title: &str, question: &str, confirm: &str) -> Option<bool> {
    let response = theme::modal(ctx, "question").show(ctx, |ui| {
        ui.set_width(380.0);
        ui.heading(title);
        ui.add_space(4.0);
        ui.label(question);
        ui.add_space(12.0);
        let (confirm, cancel) = buttons(ui, confirm, Some("Cancel"), true);
        if confirm.clicked() {
            Some(true)
        } else {
            cancel.is_some_and(|cancel| cancel.clicked()).then_some(false)
        }
    });
    response.inner.or(response.should_close().then_some(false))
}

fn password_dialog(
    ctx: &Context,
    path: &Path,
    reason: &str,
    password: &mut String,
) -> Option<bool> {
    let response = theme::modal(ctx, "password").show(ctx, |ui| {
        ui.set_width(380.0);
        ui.heading(path.file_name().unwrap_or_default().to_string_lossy());
        ui.add_space(4.0);
        let label = ui.label(reason);
        let field = egui::TextEdit::singleline(password).password(true);
        let field = ui.add(field.desired_width(f32::INFINITY)).labelled_by(label.id);
        let entered = field.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter));
        if !entered && ui.memory(|memory| memory.focused().is_none()) {
            field.request_focus();
        }
        ui.add_space(12.0);
        let (confirm, cancel) = buttons(ui, "Open", Some("Cancel"), false);
        if entered || confirm.clicked() {
            Some(true)
        } else {
            cancel.is_some_and(|cancel| cancel.clicked()).then_some(false)
        }
    });
    response.inner.or(response.should_close().then_some(false))
}

fn about_dialog(ctx: &Context, icon: &TextureHandle) -> bool {
    let response = theme::modal(ctx, "about").show(ctx, |ui| {
        ui.set_width(520.0);
        ui.horizontal(|ui| {
            ui.add(egui::Image::new(icon).fit_to_exact_size(Vec2::splat(112.0)));
            ui.add_space(10.0);
            ui.vertical(|ui| {
                ui.heading(format!("Pagetrim {}", env!("CARGO_PKG_VERSION")));
                ui.weak("Crops the pages of PDF files.");
                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    ui.label("Based on the idea of the ");
                    ui.hyperlink_to("original PDF Scissors", ORIGINAL_URL);
                    ui.label(" by Abdullah Al Mazed.");
                });
                ui.add_space(8.0);
                ui.label("Free software under the GNU Affero General Public License, version 3.");
                ui.weak("Made with egui, hayro, lopdf and Phosphor icons.");
            });
        });
        ui.add_space(8.0);
        buttons(ui, "Close", None, false).0.clicked()
    });
    !(response.inner || response.should_close())
}
