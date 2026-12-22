//! Small shared UI pieces.

use std::path::Path;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::*;

use crate::{icons, settings::Settings};

/// A file's badge: a compact colored type tag ("PY", "REACT", "CONF"), or
/// the icon artwork when the user prefers icons (Settings → File badges).
pub fn file_badge(path: &Path, icon_size: f32, cx: &App) -> AnyElement {
    if Settings::get(cx).file_icons == "icons" {
        return img(icons::file_icon(path)).size(px(icon_size)).flex_shrink_0().into_any_element();
    }
    let (label, hue) = icons::type_tag(path);
    let dark = cx.theme().is_dark();
    let neutral = matches!(label.as_str(), "TXT" | "FILE");
    let (sat, light) = if neutral { (0.0, if dark { 0.70 } else { 0.40 }) } else if dark { (0.70, 0.70) } else { (0.62, 0.42) };
    let fg = hsla(hue, sat, light, 1.0);
    div()
        .flex_shrink_0()
        .min_w(px(30.))
        .h(px(15.))
        .px(px(4.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(4.))
        .bg(fg.opacity(if dark { 0.14 } else { 0.12 }))
        .text_color(fg)
        .text_size(px(8.5))
        .font_weight(FontWeight::BOLD)
        .child(label)
        .into_any_element()
}
