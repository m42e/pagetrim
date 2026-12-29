//! Drives the whole application except for the file dialogs of the system.

mod common;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use common::{Page, a4, bytes, document};
use eframe::egui::{Event, Key, Modifiers, PointerButton, Pos2, Theme, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use pagetrim::app::{App, Startup};
use pagetrim::geometry::Area;
use pagetrim::page_group::GroupType;
use pagetrim::pdf::SourcePdf;
use pagetrim::settings::{OpenOptions, Settings};

struct Test {
    harness: Harness<'static, App>,
    directory: PathBuf,
}

fn start(theme: Theme, settings: Settings, startup: Startup) -> Harness<'static, App> {
    let builder = Harness::builder().with_size(vec2(1100.0, 1000.0)).with_theme(theme).wgpu();
    builder.build_eframe(|cc| {
        let mut app = App::new(&cc.egui_ctx, settings, startup);
        app.open_saved_files = false;
        app
    })
}

impl Test {
    fn new(name: &str) -> Self {
        Self::with_theme(name, Theme::Light)
    }

    fn with_theme(name: &str, theme: Theme) -> Self {
        let directory =
            std::env::temp_dir().join(format!("pagetrim-ui-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let harness = start(theme, Settings::in_memory(), Startup::default());
        Self { harness, directory }
    }

    fn open(&mut self, pages: &[Page], group_type: GroupType) -> PathBuf {
        let path = self.directory.join("in.pdf");
        std::fs::write(&path, bytes(document(pages))).unwrap();
        let options = OpenOptions { group_type, stacked_view: true };
        let ctx = self.harness.ctx.clone();
        self.harness.state_mut().open(&ctx, path.clone(), options, None);
        self.wait();
        assert_eq!(self.harness.state().document_path(), Some(path.as_path()));
        path
    }

    /// Waits for files to be read or written, and for images to be rendered.
    fn wait(&mut self) {
        let start = Instant::now();
        while self.harness.state().is_busy() {
            assert!(start.elapsed() < Duration::from_secs(20), "timeout");
            std::thread::sleep(Duration::from_millis(5));
            self.harness.step();
        }
        for _ in 0..15 {
            std::thread::sleep(Duration::from_millis(10));
            self.harness.step();
        }
    }

    fn click(&mut self, label: &str) {
        self.harness.get_by_label(label).click();
        self.harness.run_steps(3);
    }

    fn click_menu(&mut self, menu: &str, item: &str) {
        self.click(menu);
        self.harness.get_by_label_contains(item).click();
        self.harness.run_steps(3);
    }

    /// The position of a point of the page on screen.
    fn on_page(&self, x: f32, y: f32) -> Pos2 {
        // Six points around the page are sensitive, too.
        self.harness.get_by_label("Page with crop areas").rect().min + vec2(x + 6.0, y + 6.0)
    }

    fn drag(&mut self, from: (f32, f32), to: (f32, f32)) {
        let (from, to) = (self.on_page(from.0, from.1), self.on_page(to.0, to.1));
        self.harness.hover_at(from);
        self.harness.step();
        self.harness.drag_at(from);
        self.harness.step();
        self.harness.hover_at(from + (to - from) / 2.0);
        self.harness.step();
        self.harness.hover_at(to);
        self.harness.step();
        self.harness.drop_at(to);
        self.harness.run_steps(2);
    }

    /// Closes the application and starts it again with settings that are kept in files.
    fn restart(&mut self, startup: Startup) {
        eframe::App::on_exit(self.harness.state_mut());
        let settings = Settings::load(self.directory.join("settings").join("x.properties"));
        self.harness = start(Theme::Light, settings, startup);
        self.wait();
    }

    fn areas(&self) -> Vec<Area> {
        self.harness.state().areas().to_vec()
    }

    fn save(&mut self, name: &str, selection_only: bool) -> SourcePdf {
        let path = self.directory.join(name);
        let ctx = self.harness.ctx.clone();
        let app = self.harness.state_mut();
        let pages = app.pages_to_save(selection_only);
        app.save(&ctx, path.clone(), pages, false);
        self.wait();
        SourcePdf::load(&path, None).unwrap()
    }

    /// Stores an image of the window if the environment asks for it.
    fn screenshot(&mut self, name: &str) {
        if let Some(directory) = std::env::var_os("PAGETRIM_SCREENSHOTS") {
            let image = self.harness.render().unwrap();
            image.save(PathBuf::from(directory).join(format!("{name}.png"))).unwrap();
        }
    }
}

impl Drop for Test {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.directory);
    }
}

#[test]
fn draw_edit_and_save_a_stack() {
    let mut test = Test::new("stack");
    test.screenshot("start");
    test.open(&[a4(), a4(), a4()], GroupType::OddEven);
    test.drag((50.0, 60.0), (350.0, 460.0));
    assert_eq!(test.areas(), [Area::new(50, 60, 300, 400)]);

    // Drawing ended with the first area, so this moves it.
    test.drag((200.0, 200.0), (210.0, 190.0));
    assert_eq!(test.areas(), [Area::new(60, 50, 300, 400)]);
    // This takes hold of its lower right corner.
    test.drag((360.0, 450.0), (460.0, 650.0));
    assert_eq!(test.areas(), [Area::new(60, 50, 400, 600)]);
    test.screenshot("stack");

    test.click("Split area into two equal areas side by side");
    assert_eq!(test.areas(), [Area::new(60, 50, 200, 600), Area::new(260, 50, 200, 600)]);

    // Pages one and three were split, the second one is unchanged.
    let result = test.save("out.pdf", false);
    assert_eq!(result.page_count(), 5);

    test.click("Even pages");
    assert!(test.areas().is_empty());
    test.click("Odd pages");
    assert_eq!(test.areas().len(), 2);
    test.click("Delete all crop areas");
    test.screenshot("question");
    test.click("Delete");
    assert!(test.areas().is_empty());
}

/// There is little to check but that it works, apart from looking at the images.
#[test]
fn dark_theme() {
    let mut test = Test::with_theme("dark", Theme::Dark);
    assert!(test.harness.ctx.global_style().visuals.dark_mode);
    test.screenshot("dark-start");
    test.open(&[a4(), a4(), a4()], GroupType::OddEven);
    test.drag((50.0, 60.0), (350.0, 460.0));
    test.click("Split area into two equal areas side by side");
    test.screenshot("dark");
    test.click("Open a PDF file");
    test.screenshot("dark-open");
    test.harness.key_press(Key::Escape);
    test.harness.set_size(vec2(460.0, 500.0));
    test.harness.run_steps(3);
    test.screenshot("narrow");
    // Nothing may be out of reach in a small window.
    for label in ["Delete all crop areas", "Crop and save to another PDF", "Height"] {
        for node in test.harness.get_all_by_label(label) {
            let rect = node.rect();
            assert!(rect.min.x >= 0.0 && rect.max.x <= 460.0, "{label}: {rect}");
        }
    }
}

#[test]
fn clipboard_and_keyboard() {
    let mut test = Test::new("clipboard");
    test.open(&[a4(), a4()], GroupType::Individual);
    test.drag((100.0, 100.0), (200.0, 300.0));
    let area = Area::new(100, 100, 100, 200);
    test.harness.event(Event::Copy);
    test.harness.run_steps(2);
    test.harness.key_press(Key::ArrowDown);
    test.wait();
    assert!(test.areas().is_empty());
    test.harness.event(Event::Paste("100 100 100 200".into()));
    test.harness.run_steps(2);
    assert_eq!(test.areas(), [area]);
    test.click_menu("Edit", "Paste");
    assert_eq!(test.areas(), [area, Area::new(105, 105, 100, 200)]);
    test.harness.key_press(Key::Backspace);
    test.harness.run_steps(2);
    assert_eq!(test.areas(), [area]);
    test.screenshot("individual");

    // Nothing is selected any more, so there is nothing to cut.
    test.harness.event(Event::Cut);
    test.harness.run_steps(2);
    assert_eq!(test.areas(), [area]);
}

#[test]
fn save_the_selection_only() {
    let mut test = Test::new("selection");
    test.open(&[a4(), a4(), a4()], GroupType::All);
    test.click("Forward one page");
    test.click("Forward one page");
    test.drag((100.0, 100.0), (200.0, 300.0));
    let pages = test.harness.state().pages_to_save(true);
    assert_eq!(pages, [(1, vec![Area::new(100, 100, 100, 200)])]);
    let result = test.save("page.pdf", true);
    assert_eq!(result.page_count(), 1);
    assert_eq!(result.view_size(), (100, 200));
}

#[test]
fn overwriting_the_original_needs_confirmation() {
    let mut test = Test::new("overwrite");
    let path = test.open(&[a4()], GroupType::All);
    test.drag((0.0, 0.0), (300.0, 300.0));
    let before = std::fs::read(&path).unwrap();
    for answer in ["Cancel", "Overwrite"] {
        assert_eq!(std::fs::read(&path).unwrap(), before);
        let ctx = test.harness.ctx.clone();
        let app = test.harness.state_mut();
        let pages = app.pages_to_save(false);
        app.save(&ctx, path.clone(), pages, false);
        test.harness.run_steps(3);
        assert!(!test.harness.state().is_busy());
        test.click(answer);
        test.wait();
    }
    assert_eq!(SourcePdf::load(&path, None).unwrap().view_size(), (300, 300));
}

#[test]
fn arranging_areas() {
    let mut test = Test::new("arrange");
    test.open(&[a4()], GroupType::All);
    let areas =
        [Area::new(50, 60, 200, 200), Area::new(320, 80, 220, 180), Area::new(70, 400, 200, 200)];
    for Area { x, y, w, h } in areas {
        test.click("Draw an area for cropping");
        let (x, y, w, h) = (x as f32, y as f32, w as f32, h as f32);
        test.drag((x, y), (x + w, y + h));
    }
    assert_eq!(test.areas(), areas);

    // The first two only, by clicking the second one with Shift held down.
    let click = |test: &mut Test, x: f32, y: f32, modifiers: Modifiers| {
        let pos = test.on_page(x, y);
        test.harness.hover_at(pos);
        test.harness.step();
        test.harness.event(Event::ModifiersChanged(modifiers));
        for pressed in [true, false] {
            let button = PointerButton::Primary;
            test.harness.event_modifiers(Event::PointerButton { pos, button, pressed, modifiers }, modifiers);
            test.harness.step();
        }
        test.harness.event(Event::ModifiersChanged(Modifiers::NONE));
        test.harness.run_steps(2);
    };
    click(&mut test, 150.0, 150.0, Modifiers::NONE);
    click(&mut test, 400.0, 150.0, Modifiers::SHIFT);
    test.click("Align areas or make them the same size");
    test.screenshot("arrange");
    test.harness.get_by_label_contains("Align Top").click();
    test.harness.run_steps(3);
    let row = [Area::new(50, 60, 200, 200), Area::new(320, 60, 220, 180)];
    assert_eq!(test.areas(), [row[0], row[1], areas[2]]);
    test.click("Arrange");
    test.click("Same Width and Height");
    let row = [Area::new(50, 60, 220, 200), Area::new(320, 60, 220, 200)];
    assert_eq!(test.areas(), [row[0], row[1], areas[2]]);
    test.screenshot("arranged");

    // Without several selected, it applies to all.
    click(&mut test, 150.0, 150.0, Modifiers::NONE);
    test.click("Arrange");
    test.click("Align Left");
    assert!(test.areas().iter().all(|area| area.x == 50));
}

#[test]
fn numeric_fields() {
    let mut test = Test::new("fields");
    test.open(&[a4()], GroupType::All);
    test.drag((100.0, 100.0), (200.0, 300.0));
    let field = test.harness.get_all_by_label("Width").find(|n| n.accesskit_node().role() != eframe::egui::accesskit::Role::Label).unwrap();
    field.click();
    test.harness.run_steps(3);
    test.harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
    test.harness.step();
    test.harness.event(Event::Text("550".into()));
    test.harness.step();
    // While typing, this must not delete the area.
    test.harness.key_press(Key::Backspace);
    test.harness.step();
    assert_eq!(test.areas(), [Area::new(100, 100, 100, 200)]);
    test.harness.event(Event::Text("0".into()));
    test.harness.key_press(Key::Enter);
    test.harness.run_steps(3);
    // The page is 600 points wide, hence the area had to move.
    assert_eq!(test.areas(), [Area::new(50, 100, 550, 200)]);
}

#[test]
fn shapes() {
    let mut test = Test::new("shapes");
    test.open(&[a4(), a4()], GroupType::All);
    test.click("Shape of crop areas");
    test.screenshot("shapes");
    // The list shows everything without scrolling.
    for label in ["iPhone", "9:16"] {
        let row = test.harness.get_by_label_contains(label).rect();
        assert!(row.max.y < 960.0 && row.min.y > 500.0, "{label}: {row}");
    }
    test.harness.get_by_label_contains("Kindle Paperwhite").click();
    test.harness.run_steps(3);
    test.drag((100.0, 100.0), (400.0, 200.0));
    assert_eq!(test.areas(), [Area::new(100, 100, 300, 400)]);
    test.screenshot("shape");
    test.click("Switch between portrait and landscape");
    // It still covers what was selected, and turning it back restores that.
    assert_eq!(test.areas(), [Area::new(0, 100, 533, 400)]);
    test.click("Switch between portrait and landscape");
    assert_eq!(test.areas(), [Area::new(100, 100, 300, 400)]);
    test.click("Switch between portrait and landscape");
    // The next file is cropped for the same device.
    test.open(&[a4()], GroupType::All);
    test.drag((100.0, 100.0), (500.0, 200.0));
    assert_eq!(test.areas(), [Area::new(100, 100, 400, 300)]);
}

#[test]
fn crops_are_remembered() {
    let mut test = Test::new("remembered");
    test.restart(Startup::default());
    let path = test.open(&[a4(), a4()], GroupType::All);
    test.drag((100.0, 100.0), (200.0, 300.0));
    let all = [Area::new(100, 100, 100, 200)];

    // The same document at once, with the pages grouped in another way.
    test.open(&[a4(), a4()], GroupType::Individual);
    assert!(test.areas().is_empty());
    test.drag((0.0, 0.0), (300.0, 300.0));
    let individual = [Area::new(0, 0, 300, 300)];
    test.open(&[a4(), a4()], GroupType::All);
    assert_eq!(test.areas(), all);
    // Another document in the same place.
    test.open(&[a4()], GroupType::All);
    assert!(test.areas().is_empty());

    // Files of the command line are grouped as before, wherever they are now.
    test.open(&[a4(), a4()], GroupType::All);
    test.drag((150.0, 150.0), (160.0, 160.0));
    let all = [Area::new(110, 110, 100, 200)];
    let moved = path.with_file_name("moved.pdf");
    std::fs::rename(&path, &moved).unwrap();
    let startup = || Startup { file: Some(moved.clone()), show_open_dialog: false };
    test.restart(startup());
    assert_eq!(test.areas(), all);

    // This is saved without any further action.
    test.drag((150.0, 150.0), (160.0, 160.0));
    std::thread::sleep(Duration::from_millis(600));
    test.wait();
    let directory = test.directory.join("settings").join("crops");
    let files: Vec<_> = std::fs::read_dir(&directory).unwrap().map(|f| f.unwrap().path()).collect();
    assert_eq!(files.len(), 2);
    let contains = |text| files.iter().any(|f| std::fs::read_to_string(f).unwrap().contains(text));
    assert!(contains("area 1 120 120 100 200"));

    // What was deleted does not come back.
    test.click("Delete all crop areas");
    test.click("Delete");
    test.restart(startup());
    assert_eq!(test.areas(), individual);
    assert_eq!(std::fs::read_dir(&directory).unwrap().count(), 1);
}

#[test]
fn saving_and_restoring_crops() {
    let mut test = Test::new("crops");
    test.open(&[a4(), a4(), a4()], GroupType::OddEven);
    test.drag((100.0, 100.0), (200.0, 300.0));
    test.click("Even pages");
    test.drag((50.0, 50.0), (550.0, 750.0));
    let file = test.directory.join("my.crops");
    test.harness.state_mut().save_crops(&file);
    test.click("Odd pages");
    let saved = [Area::new(100, 100, 100, 200)];
    let changed = [Area::new(110, 90, 100, 200)];
    test.drag((150.0, 150.0), (160.0, 140.0));
    assert_eq!(test.areas(), changed);

    // Nothing is replaced without asking.
    let ctx = test.harness.ctx.clone();
    for (answer, expected) in [("Cancel", changed), ("Replace", saved)] {
        test.harness.state_mut().restore_crops(&ctx, &file);
        test.harness.run_steps(3);
        test.screenshot("restore");
        assert_eq!(test.areas(), changed);
        test.click(answer);
        assert_eq!(test.areas(), expected);
    }

    // Another document with fewer pages, which are grouped in another way at first.
    test.open(&[a4()], GroupType::All);
    test.harness.state_mut().restore_crops(&ctx, &file);
    test.wait();
    assert_eq!(test.areas(), saved);
    test.harness.get_by_label_contains("1 crop area is left out");
    test.click("OK");
    let result = test.save("cropped.pdf", false);
    assert_eq!(result.view_size(), (100, 200));

    let ctx = test.harness.ctx.clone();
    std::fs::write(&file, "nonsense").unwrap();
    test.harness.state_mut().restore_crops(&ctx, &file);
    test.harness.run_steps(3);
    test.harness.get_by_label_contains("Failed to read");
    assert_eq!(test.areas(), saved);
    test.click("OK");
    test.click("File");
    test.screenshot("menu-crops");
}

#[test]
fn problems_are_reported_and_keep_the_document() {
    let mut test = Test::new("problems");
    let path = test.open(&[a4()], GroupType::All);
    let broken = test.directory.join("broken.pdf");
    std::fs::write(&broken, "nonsense").unwrap();
    let ctx = test.harness.ctx.clone();
    let options = OpenOptions { group_type: GroupType::All, stacked_view: true };
    test.harness.state_mut().open(&ctx, broken, options, None);
    test.wait();
    assert_eq!(test.harness.state().document_path(), Some(path.as_path()));
    test.harness.get_by_label_contains("Failed to load");
    test.click("OK");
    assert!(test.harness.query_by_label_contains("Failed to load").is_none());
}

#[test]
fn dialogs() {
    let mut test = Test::new("dialogs");
    test.click("Open a PDF file");
    test.click("Show advanced options");
    test.screenshot("open");
    test.harness.get_by_label("Every page separately");
    test.harness.key_press(Key::Escape);
    test.harness.run_steps(3);
    assert!(test.harness.query_by_label("Every page separately").is_none());
    test.click_menu("Help", "About");
    test.screenshot("about");
    test.click("Close");
    test.click("File");
    test.screenshot("menu");
}
