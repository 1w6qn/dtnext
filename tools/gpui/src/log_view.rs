use gpui::{Div, ParentElement, Styled, div};

use crate::appearance::Palette;

use dtnext_log::Level;
pub(crate) fn is_problem(line: &str) -> bool {
    matches!(dtnext_log::level(line), Some(Level::Error | Level::Warn))
}

pub(crate) fn row(line: String, palette: Palette) -> Div {
    let color = match dtnext_log::level(&line) {
        Some(Level::Error) => palette.danger,
        Some(Level::Warn) => palette.warning,
        Some(Level::Info) => palette.accent,
        _ => palette.text,
    };
    div().text_sm().text_color(color).child(line)
}
