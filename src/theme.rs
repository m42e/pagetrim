//! Colors, fonts and widgets that make up the look of the application.

use std::sync::Arc;

use eframe::egui::{
    self, Align2, Button, Color32, Context, CornerRadius, FontData, FontDefinitions, FontFamily,
    FontId, FontTweak, Frame, Id, Margin, Modal, Pos2, Response, RichText, Role, Shadow, Stroke,
    TextStyle, Theme, Ui, Vec2, Visuals, WidgetInfo, vec2,
};
pub use egui_phosphor::regular as icon;

/// Emphasized text.
const STRONG: &str = "strong";

pub const ICON_BUTTON: Vec2 = vec2(36.0, 32.0);
/// The padding of buttons that stand out.
pub const LARGE_PADDING: Vec2 = vec2(14.0, 6.0);

const WHITE: Color32 = Color32::WHITE;

/// Pages are white in the dark theme as well, and so these are the same in both.
pub const AREA_SELECTED: Color32 = Color32::from_rgb(0x25, 0x63, 0xeb);
pub const AREA: Color32 = Color32::from_rgb(0x5b, 0x67, 0x7a);
pub const NOTICE: Color32 = Color32::from_rgb(0x5b, 0x67, 0x7a);

#[derive(Clone, Copy)]
pub struct Palette {
    pub accent: Color32,
    accent_hovered: Color32,
    /// The background of what is selected.
    pub accent_soft: Color32,
    /// Text on `accent_soft`.
    pub accent_text: Color32,
    danger: Color32,
    danger_hovered: Color32,
    /// The background of the page.
    pub canvas: Color32,
    pub panel: Color32,
    /// Dialogs and menus.
    surface: Color32,
    control: Color32,
    pub hovered: Color32,
    pressed: Color32,
    pub border: Color32,
    pub text: Color32,
    pub weak_text: Color32,
}

const LIGHT: Palette = Palette {
    accent: Color32::from_rgb(0x25, 0x63, 0xeb),
    accent_hovered: Color32::from_rgb(0x1d, 0x4f, 0xd0),
    accent_soft: Color32::from_rgb(0xe0, 0xea, 0xfe),
    accent_text: Color32::from_rgb(0x1d, 0x4e, 0xc9),
    danger: Color32::from_rgb(0xd0, 0x2b, 0x2b),
    danger_hovered: Color32::from_rgb(0xb0, 0x1f, 0x1f),
    canvas: Color32::from_rgb(0xec, 0xee, 0xf2),
    panel: Color32::from_rgb(0xfb, 0xfb, 0xfd),
    surface: WHITE,
    control: Color32::from_rgb(0xee, 0xf0, 0xf4),
    hovered: Color32::from_rgb(0xe5, 0xe8, 0xee),
    pressed: Color32::from_rgb(0xd8, 0xdc, 0xe4),
    border: Color32::from_rgb(0xdd, 0xe0, 0xe7),
    text: Color32::from_rgb(0x1d, 0x23, 0x2e),
    weak_text: Color32::from_rgb(0x5f, 0x69, 0x7a),
};

const DARK: Palette = Palette {
    accent: Color32::from_rgb(0x2f, 0x6b, 0xea),
    accent_hovered: Color32::from_rgb(0x45, 0x7c, 0xf0),
    accent_soft: Color32::from_rgb(0x22, 0x35, 0x5c),
    accent_text: Color32::from_rgb(0xa9, 0xc7, 0xff),
    danger: Color32::from_rgb(0xcf, 0x36, 0x36),
    danger_hovered: Color32::from_rgb(0xdd, 0x4a, 0x4a),
    canvas: Color32::from_rgb(0x14, 0x16, 0x1a),
    panel: Color32::from_rgb(0x1e, 0x20, 0x26),
    surface: Color32::from_rgb(0x26, 0x29, 0x30),
    control: Color32::from_rgb(0x30, 0x34, 0x3d),
    hovered: Color32::from_rgb(0x38, 0x3d, 0x48),
    pressed: Color32::from_rgb(0x45, 0x4b, 0x58),
    border: Color32::from_rgb(0x34, 0x38, 0x42),
    text: Color32::from_rgb(0xe7, 0xe9, 0xee),
    weak_text: Color32::from_rgb(0x9c, 0xa4, 0xb3),
};

pub fn palette(ui: &Ui) -> Palette {
    if ui.visuals().dark_mode { DARK } else { LIGHT }
}

pub fn apply(ctx: &Context) {
    ctx.set_theme(egui::ThemePreference::System);
    ctx.set_fonts(fonts());
    ctx.set_visuals_of(Theme::Light, visuals(Visuals::light(), &LIGHT));
    ctx.set_visuals_of(Theme::Dark, visuals(Visuals::dark(), &DARK));
    ctx.all_styles_mut(|style| {
        style.text_styles.insert(TextStyle::Body, FontId::proportional(13.5));
        style.text_styles.insert(TextStyle::Button, FontId::proportional(13.5));
        style.text_styles.insert(TextStyle::Small, FontId::proportional(12.0));
        style.text_styles.insert(TextStyle::Heading, strong_font(18.0));
        let spacing = &mut style.spacing;
        spacing.item_spacing = vec2(8.0, 6.0);
        spacing.button_padding = vec2(10.0, 5.0);
        spacing.interact_size.y = 28.0;
        spacing.menu_margin = Margin::same(6);
    });
}

/// The font of the system, if known, along with the icons.
fn fonts() -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    let read = |path: &str| std::fs::read(path).ok();
    let faces = if cfg!(target_os = "macos") {
        // One file has all weights.
        read("/System/Library/Fonts/SFNS.ttf").map(|regular| {
            let mut strong = FontData::from_owned(regular.clone());
            let coords = egui::epaint::text::VariationCoords::new([(b"wght", 600.0)]);
            strong.tweak = FontTweak { coords, ..Default::default() };
            (FontData::from_owned(regular), strong)
        })
    } else if cfg!(windows) {
        read(r"C:\Windows\Fonts\segoeui.ttf")
            .zip(read(r"C:\Windows\Fonts\seguisb.ttf"))
            .map(|(regular, strong)| (FontData::from_owned(regular), FontData::from_owned(strong)))
    } else {
        None
    };
    let mut strong_family = fonts.families[&FontFamily::Proportional].clone();
    if let Some((regular, strong)) = faces {
        fonts.font_data.insert("system".into(), Arc::new(regular));
        fonts.font_data.insert("system strong".into(), Arc::new(strong));
        fonts.families.entry(FontFamily::Proportional).or_default().insert(0, "system".into());
        strong_family.insert(0, "system strong".into());
    }
    fonts.families.insert(FontFamily::Name(STRONG.into()), strong_family);
    egui_phosphor::add_to_fonts(&mut fonts, egui_phosphor::Variant::Regular);
    fonts
}

pub fn strong_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(STRONG.into()))
}

fn visuals(mut visuals: Visuals, palette: &Palette) -> Visuals {
    let radius = CornerRadius::same(7);
    let widgets = &mut visuals.widgets;
    for (widget, fill) in [
        (&mut widgets.noninteractive, palette.panel),
        (&mut widgets.inactive, palette.control),
        (&mut widgets.hovered, palette.hovered),
        (&mut widgets.active, palette.pressed),
        (&mut widgets.open, palette.hovered),
    ] {
        widget.bg_fill = fill;
        widget.weak_bg_fill = fill;
        widget.bg_stroke = Stroke::NONE;
        widget.fg_stroke = Stroke::new(1.0, palette.text);
        widget.corner_radius = radius;
        widget.expansion = 0.0;
    }
    // Also used for separators.
    widgets.noninteractive.bg_stroke = Stroke::new(1.0, palette.border);
    // What has the keyboard focus looks like this as well.
    widgets.hovered.bg_stroke = Stroke::new(1.0, palette.border);
    widgets.inactive.bg_fill = palette.pressed;

    visuals.selection.bg_fill = palette.accent_soft;
    visuals.selection.stroke = Stroke::new(1.0, palette.accent_text);
    visuals.hyperlink_color = palette.accent_text;
    visuals.weak_text_color = Some(palette.weak_text);
    visuals.panel_fill = palette.panel;
    visuals.window_fill = palette.surface;
    visuals.extreme_bg_color = palette.control;
    visuals.window_stroke = Stroke::new(1.0, palette.border);
    visuals.window_corner_radius = CornerRadius::same(14);
    visuals.menu_corner_radius = CornerRadius::same(10);
    visuals.popup_shadow = shadow(6, 20, 40);
    visuals.window_shadow = shadow(12, 40, 60);
    visuals
}

fn shadow(offset: i8, blur: u8, alpha: u8) -> Shadow {
    Shadow { offset: [0, offset], blur, spread: 0, color: Color32::from_black_alpha(alpha) }
}

pub fn page_shadow(small: bool) -> Shadow {
    if small { shadow(1, 5, 50) } else { shadow(4, 20, 50) }
}

pub fn bar_frame(ui: &Ui) -> Frame {
    Frame::new().fill(palette(ui).panel).inner_margin(Margin::symmetric(10, 6))
}

/// A flat button that shows nothing but an icon. `label` tells what it does.
pub fn icon_button(ui: &mut Ui, enabled: bool, selected: bool, icon: &str, label: &str) -> Response {
    let palette = palette(ui);
    let color = if selected { palette.accent_text } else { palette.text };
    let button = Button::new(RichText::new(icon).size(19.0).color(color))
        .selected(selected)
        .frame_when_inactive(selected)
        .min_size(ICON_BUTTON);
    let response = ui
        .scope(|ui| {
            ui.spacing_mut().button_padding = vec2(8.0, 4.0);
            ui.add_enabled(enabled, button)
        })
        .inner;
    labeled(response, enabled, selected, label)
}

/// Describes a button for tooltips and assistive technologies.
pub fn labeled(response: Response, enabled: bool, selected: bool, label: &str) -> Response {
    response.widget_info(|| WidgetInfo::selected(Role::Button, enabled, selected, label));
    response.on_hover_text(label).on_disabled_hover_text(label)
}

/// The button for what is most likely wanted.
pub fn primary_button(ui: &mut Ui, enabled: bool, text: impl Into<String>) -> Response {
    let palette = palette(ui);
    filled_button(ui, enabled, text.into(), palette.accent, palette.accent_hovered)
}

/// The button for what destroys something.
pub fn danger_button(ui: &mut Ui, text: impl Into<String>) -> Response {
    let palette = palette(ui);
    filled_button(ui, true, text.into(), palette.danger, palette.danger_hovered)
}

fn filled_button(ui: &mut Ui, enabled: bool, text: String, fill: Color32, hovered: Color32) -> Response {
    ui.scope(|ui| {
        let focus = Stroke::new(1.0, palette(ui).text);
        let widgets = &mut ui.visuals_mut().widgets;
        widgets.inactive.weak_bg_fill = fill;
        widgets.hovered.weak_bg_fill = hovered;
        widgets.active.weak_bg_fill = hovered;
        widgets.hovered.bg_stroke = focus;
        ui.spacing_mut().button_padding = LARGE_PADDING;
        ui.add_enabled(enabled, Button::new(RichText::new(text).color(WHITE)))
    })
    .inner
}

pub fn modal(ctx: &Context, id: &str) -> Modal {
    let style = ctx.global_style();
    let frame = Frame::new()
        .fill(style.visuals.window_fill)
        .stroke(style.visuals.window_stroke)
        .corner_radius(style.visuals.window_corner_radius)
        .shadow(style.visuals.window_shadow)
        .inner_margin(Margin::same(22));
    Modal::new(Id::unique(id)).frame(frame).backdrop_color(Color32::from_black_alpha(90))
}

/// An option of several, with an explanation.
pub fn option_card(
    ui: &mut Ui,
    selected: bool,
    icon: &str,
    title: &str,
    explanation: &str,
) -> Response {
    let palette = palette(ui);
    let size = vec2(ui.available_width(), 58.0);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    response.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, selected, title));
    let fill = if selected {
        palette.accent_soft
    } else if response.hovered() {
        palette.hovered
    } else {
        palette.surface
    };
    let color = if selected || response.has_focus() { palette.accent } else { palette.border };
    let width = if selected || response.has_focus() { 1.5 } else { 1.0 };
    let painter = ui.painter();
    painter.rect(rect, 10.0, fill, Stroke::new(width, color), egui::StrokeKind::Inside);
    let foreground = if selected { palette.accent_text } else { palette.text };
    let text = |position: Pos2, align, text: &str, font, color| {
        painter.text(position, align, text, font, color);
    };
    let center = rect.left_center() + Vec2::X * 30.0;
    text(center, Align2::CENTER_CENTER, icon, FontId::proportional(24.0), foreground);
    let left = rect.left_center() + Vec2::X * 58.0;
    text(left - Vec2::Y * 1.0, Align2::LEFT_BOTTOM, title, strong_font(13.5), foreground);
    let small = FontId::proportional(12.0);
    text(left + Vec2::Y * 2.0, Align2::LEFT_TOP, explanation, small, palette.weak_text);
    response
}
