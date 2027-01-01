//! One interface brightness for the whole window. The Photo studio's preferences hold the choice; the host styles the
//! shared context with it and hands each other studio its own form of the same theme.

use lightcraft_ui_egui::theme::HostColors;
use photocraft_ui_egui::theme::{self, AppTheme, Tokens};
use vectorcraft_ui_egui::theme::Brightness;

/// The themes the appearance menu offers: the four neutral brightnesses, darkest first.
pub fn choices() -> [AppTheme; 4] {
    AppTheme::brightnesses()
}

pub fn label(theme: &AppTheme) -> &'static str {
    AppTheme::palette_label(theme.id().as_str(), theme.is_dark()).unwrap_or("Theme Library")
}

/// Styles the shared context. Only the host does this: the studios publish tokens and draw with them.
pub fn style(ctx: &egui::Context, theme: &AppTheme) {
    theme::apply(ctx, theme);
}

/// Illustration's brightness for `theme`. Another theme of Photo's library takes its mode's usual one.
pub fn illustration(theme: &AppTheme) -> Brightness {
    const IN_ORDER: [Brightness; 4] = [Brightness::Dark, Brightness::MediumDark, Brightness::MediumLight, Brightness::Light];
    match choices().iter().position(|choice| choice == theme) {
        Some(at) => IN_ORDER[at],
        None if theme.is_dark() => Brightness::MediumDark,
        None => Brightness::Light,
    }
}

/// Develop RAW's chrome colours for `theme`.
pub fn develop(theme: &AppTheme) -> HostColors {
    let t: Tokens = theme.tokens();
    HostColors {
        dark: theme.is_dark(),
        chrome: t.chrome,
        canvas: t.canvas,
        dock: t.dock,
        field: t.field,
        field_border: t.field_border,
        hover: t.hover,
        pressed: t.pressed,
        selected: t.row_selected,
        separator: t.separator,
        text: t.text,
        text_dim: t.text_dim,
        text_faint: t.text_faint,
        icon: t.icon,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_studio_gets_the_same_brightness() {
        for theme in choices() {
            let develop = develop(&theme);
            assert_eq!(develop.dark, theme.is_dark());
            assert_eq!(develop.chrome, theme.tokens().chrome);
        }
        assert_eq!(illustration(&AppTheme::pro()), Brightness::Dark);
        assert_eq!(illustration(&AppTheme::pro_medium()), Brightness::MediumDark);
        assert_eq!(illustration(&AppTheme::pro_light_gray()), Brightness::MediumLight);
        assert_eq!(illustration(&AppTheme::pro_light()), Brightness::Light);
    }
}
