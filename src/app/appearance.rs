//! Theme and accent color, applied as CSS on top of libadwaita's stylesheet.

use super::{app, omarchy};
use crate::core::config::Theme;
use crate::core::i18n::tr;
use gtk::gdk::{self, RGBA};
use gtk::gio;
use std::cell::RefCell;

/// The brand color first; the rest mirror the iOS app's palette.
pub fn presets() -> [(&'static str, &'static str); 13] {
    [
        (tr("Terracota"), "#c2571f"),
        (tr("Rojo"), "#fa2e47"),
        (tr("Rosa"), "#ff3887"),
        (tr("Naranja"), "#ff8c1a"),
        (tr("Amarillo"), "#f5c20d"),
        (tr("Verde"), "#33bf59"),
        (tr("Menta"), "#00c2b3"),
        (tr("Turquesa"), "#30b0d9"),
        (tr("Azul"), "#0a7aff"),
        (tr("Índigo"), "#5957d6"),
        (tr("Morado"), "#b052de"),
        (tr("Marrón"), "#a3855e"),
        (tr("Grafito"), "#808087"),
    ]
}

thread_local! {
    static PROVIDER: RefCell<Option<gtk::CssProvider>> = const { RefCell::new(None) };
    static MONITOR: RefCell<Option<gio::FileMonitor>> = const { RefCell::new(None) };
}

pub fn start() {
    let Some(display) = gdk::Display::default() else { return };
    // Without a desktop that says how big text is, libadwaita takes it for zero and squeezes every page.
    if let Some(settings) = gtk::Settings::default().filter(|settings| settings.gtk_xft_dpi() <= 0) {
        settings.set_gtk_xft_dpi(96 * 1024);
    }
    let base = gtk::CssProvider::new();
    base.load_from_resource("/com/luisrioja/Dromedary/style.css");
    gtk::style_context_add_provider_for_display(&display, &base, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
    let dynamic = gtk::CssProvider::new();
    gtk::style_context_add_provider_for_display(&display, &dynamic, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 1);
    PROVIDER.replace(Some(dynamic));
    apply();
    MONITOR.replace(omarchy::watch(apply));
}

pub fn apply() {
    let (theme, accent) = {
        let config = app().config.borrow();
        (config.theme, config.accent.clone())
    };
    let palette = (theme == Theme::Omarchy).then(omarchy::palette).flatten();
    let scheme = match (theme, &palette) {
        (_, Some(palette)) if palette.light => adw::ColorScheme::ForceLight,
        (_, Some(_)) | (Theme::Dark, _) => adw::ColorScheme::ForceDark,
        (Theme::Light, _) => adw::ColorScheme::ForceLight,
        _ => adw::ColorScheme::Default,
    };
    adw::StyleManager::default().set_color_scheme(scheme);
    let accent = palette.as_ref().map(|palette| palette.accent)
        .or_else(|| RGBA::parse(accent).ok())
        .unwrap_or_else(|| RGBA::new(0.761, 0.341, 0.122, 1.0));
    let mut colors = vec![
        ("accent_color", accent),
        ("accent_bg_color", accent),
        ("accent_fg_color", readable_on(&accent)),
    ];
    if let Some(Palette { background, foreground, .. }) = palette {
        let raised = |amount| mix(&background, &foreground, amount);
        colors.extend([
            ("window_bg_color", background), ("window_fg_color", foreground),
            ("view_bg_color", background), ("view_fg_color", foreground),
            ("headerbar_bg_color", background), ("headerbar_fg_color", foreground), ("headerbar_backdrop_color", background),
            ("sidebar_bg_color", raised(0.05)), ("sidebar_fg_color", foreground), ("sidebar_backdrop_color", raised(0.05)),
            ("card_bg_color", raised(0.07)), ("card_fg_color", foreground),
            ("dialog_bg_color", raised(0.04)), ("dialog_fg_color", foreground),
            ("popover_bg_color", raised(0.07)), ("popover_fg_color", foreground),
        ]);
    }
    PROVIDER.with_borrow(|provider| {
        if let Some(provider) = provider {
            provider.load_from_string(&stylesheet(&colors));
        }
    });
}

use omarchy::Palette;

fn stylesheet(colors: &[(&str, RGBA)]) -> String {
    let mut css: String = colors.iter().map(|(name, color)| format!("@define-color {name} {color};\n")).collect();
    // libadwaita 1.6 and later read custom properties, which older GTK versions can't parse.
    if (gtk::major_version(), gtk::minor_version()) >= (4, 16) {
        css.push_str(":root {\n");
        for (name, color) in colors {
            css.push_str(&format!("  --{}: {color};\n", name.replace('_', "-")));
        }
        css.push_str("}\n");
    }
    css
}

fn mix(a: &RGBA, b: &RGBA, amount: f32) -> RGBA {
    let mix = |a: f32, b: f32| a + (b - a) * amount;
    RGBA::new(mix(a.red(), b.red()), mix(a.green(), b.green()), mix(a.blue(), b.blue()), 1.0)
}

/// White or near-black, whichever contrasts more. White wins ties up to the terracotta's 4.5:1.
fn readable_on(color: &RGBA) -> RGBA {
    let linear = |value: f32| if value <= 0.04045 { value / 12.92 } else { ((value + 0.055) / 1.055).powf(2.4) };
    let luminance = 0.2126 * linear(color.red()) + 0.7152 * linear(color.green()) + 0.0722 * linear(color.blue());
    if luminance > 0.4 { RGBA::new(0.0, 0.0, 0.0, 0.85) } else { RGBA::WHITE }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_on_the_accent_stays_readable() {
        let on = |hex: &str| readable_on(&RGBA::parse(hex).unwrap());
        assert_eq!(on("#c2571f"), RGBA::WHITE);
        assert_eq!(on("#0a7aff"), RGBA::WHITE);
        assert_ne!(on("#f5c20d"), RGBA::WHITE);
        assert_ne!(on("#b9f27c"), RGBA::WHITE);
    }

    #[test]
    fn mixes_colors() {
        assert_eq!(mix(&RGBA::BLACK, &RGBA::WHITE, 0.5), RGBA::new(0.5, 0.5, 0.5, 1.0));
    }
}
