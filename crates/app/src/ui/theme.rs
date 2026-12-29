//! Colours and spacing. Greys are neutral on purpose: tinted ones would skew how pictures look.

use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, Stroke, TextStyle, vec2,
};

pub const BACKDROP: Color32 = Color32::from_rgb(16, 16, 17);
pub const PANEL: Color32 = Color32::from_rgb(28, 28, 30);
pub const SUNKEN: Color32 = Color32::from_rgb(20, 20, 21);
pub const RAISED: Color32 = Color32::from_rgb(46, 46, 49);
pub const HOVER: Color32 = Color32::from_rgb(60, 60, 64);
pub const CHOSEN: Color32 = Color32::from_rgb(92, 64, 16);
pub const LINE: Color32 = Color32::from_rgb(52, 52, 55);
pub const TEXT: Color32 = Color32::from_rgb(222, 222, 224);
pub const WEAK: Color32 = Color32::from_rgb(174, 174, 180);
pub const ACCENT: Color32 = Color32::from_rgb(255, 176, 46);
pub const ON_ACCENT: Color32 = Color32::from_rgb(32, 22, 4);
pub const LIVE: Color32 = Color32::from_rgb(255, 82, 72);
pub const EARLIER: Color32 = Color32::from_rgb(255, 186, 110);
pub const LATER: Color32 = Color32::from_rgb(140, 190, 255);

pub fn apply(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    // The system's own font looks at home; without it egui's built-in one is used.
    if let Ok(bytes) = std::fs::read("/System/Library/Fonts/SFNS.ttf") {
        fonts.font_data.insert("system".into(), FontData::from_owned(bytes).into());
        fonts.families.entry(FontFamily::Proportional).or_default().insert(0, "system".into());
    }
    // For names in other scripts: those that the fonts above lack, in this order.
    for (name, file, index) in [
        ("arabic", "SFArabic.ttf", 0),
        ("hebrew", "SFHebrew.ttf", 0),
        ("korean", "AppleSDGothicNeo.ttc", 0),
        ("chinese", "Hiragino Sans GB.ttc", 0),
        ("hindi", "Kohinoor.ttc", 0),
        ("thai", "ThonburiUI.ttc", 0),
    ] {
        if let Ok(bytes) = std::fs::read(std::path::Path::new("/System/Library/Fonts").join(file)) {
            let data = FontData { index, ..FontData::from_owned(bytes) };
            fonts.font_data.insert(name.into(), data.into());
            fonts.families.entry(FontFamily::Proportional).or_default().push(name.into());
        }
    }
    egui_phosphor::add_to_fonts(&mut fonts, egui_phosphor::Variant::Regular);
    ctx.set_fonts(fonts);
    ctx.set_theme(egui::Theme::Dark);

    ctx.all_styles_mut(|style| {
        style.text_styles = [
            (TextStyle::Small, FontId::proportional(11.0)),
            (TextStyle::Body, FontId::proportional(13.0)),
            (TextStyle::Button, FontId::proportional(13.0)),
            (TextStyle::Heading, FontId::proportional(17.0)),
            (TextStyle::Monospace, FontId::monospace(11.5)),
        ]
        .into();
        let s = &mut style.spacing;
        s.item_spacing = vec2(8.0, 7.0);
        s.button_padding = vec2(9.0, 4.0);
        s.interact_size.y = 24.0;
        s.slider_width = 118.0;
        s.combo_height = 340.0;
        s.tooltip_width = 270.0;
        s.window_margin = Margin::same(16);
        s.menu_margin = Margin::same(6);
        // A plain mouse wheel should scroll the timeline.
        style.always_scroll_the_only_direction = true;
        style.interaction.selectable_labels = false;
        style.interaction.tooltip_delay = 0.4;

        let v = &mut style.visuals;
        v.panel_fill = PANEL;
        v.window_fill = PANEL;
        v.window_stroke = Stroke::new(1.0, LINE);
        v.window_corner_radius = CornerRadius::same(10);
        v.menu_corner_radius = CornerRadius::same(8);
        v.extreme_bg_color = SUNKEN;
        v.faint_bg_color = Color32::from_rgb(33, 33, 35);
        v.weak_text_color = Some(WEAK);
        v.hyperlink_color = ACCENT;
        v.selection.bg_fill = Color32::from_rgb(120, 80, 14);
        v.selection.stroke = Stroke::new(1.0, Color32::from_rgb(255, 226, 170));
        v.slider_trailing_fill = true;
        v.interact_cursor = Some(egui::CursorIcon::PointingHand);
        let radius = CornerRadius::same(6);
        for (widget, fill, text) in [
            (&mut v.widgets.noninteractive, PANEL, TEXT),
            (&mut v.widgets.inactive, RAISED, TEXT),
            (&mut v.widgets.hovered, HOVER, Color32::WHITE),
            (&mut v.widgets.active, HOVER, Color32::WHITE),
            (&mut v.widgets.open, HOVER, Color32::WHITE),
        ] {
            widget.bg_fill = fill;
            widget.weak_bg_fill = fill;
            widget.bg_stroke = Stroke::NONE;
            widget.fg_stroke = Stroke::new(1.0, text);
            widget.corner_radius = radius;
            widget.expansion = 0.0;
        }
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, LINE);
    });
}

/// An icon-only button that says what it is on hover and to screen readers.
pub fn icon_button(ui: &mut egui::Ui, icon: &str, name: &str, on: bool, enabled: bool) -> egui::Response {
    let color = if on { ACCENT } else { TEXT };
    let button = egui::Button::new(egui::RichText::new(icon).size(17.0).color(color))
        .min_size(vec2(30.0, 28.0))
        .fill(if on { Color32::from_rgb(62, 48, 22) } else { Color32::TRANSPARENT });
    ui.add_enabled(enabled, button).on_hover_text(name).accessible_name(name)
}

/// The one button in a dialog that does the thing.
pub fn primary_button(ui: &mut egui::Ui, text: &str, enabled: bool) -> egui::Response {
    let text = egui::RichText::new(text).color(ON_ACCENT).strong();
    ui.add_enabled(enabled, egui::Button::new(text).fill(ACCENT).min_size(vec2(84.0, 28.0)))
}
