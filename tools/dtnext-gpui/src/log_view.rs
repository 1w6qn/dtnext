use gpui::{Div, ParentElement, Styled, div};

use crate::appearance::Palette;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Level {
    Error,
    Warning,
    Info,
    Other,
}

fn level(line: &str) -> Level {
    let lower = line.to_ascii_lowercase();
    let has = |keys: &[&str]| keys.iter().any(|key| lower.contains(*key));
    let code = lower.split(" · ").skip(1).find_map(|part| {
        part.split_whitespace().next()?.parse::<u16>().ok().filter(|code| (100..600).contains(code))
    });
    if has(&[" error ", "[error]", "[fatal]"]) || code.is_some_and(|n| n >= 500) {
        Level::Error
    } else if has(&[" warn ", "[warn]", "[warning]"]) {
        Level::Warning
    } else if has(&["exception", "logerror", " error", "failed", "panic", "crash", "错误", "失败"])
        || lower.starts_with("error")
    {
        Level::Error
    } else if has(&["warning", "timeout", "警告", "超时"]) || code.is_some_and(|n| n >= 400) {
        Level::Warning
    } else if has(&[" info ", "[info]"]) {
        Level::Info
    } else {
        Level::Other
    }
}

pub(crate) fn is_problem(line: &str) -> bool {
    matches!(level(line), Level::Error | Level::Warning)
}

pub(crate) fn row(line: String, palette: Palette) -> Div {
    let color = match level(&line) {
        Level::Error => palette.danger,
        Level::Warning => palette.warning,
        Level::Info => palette.accent,
        Level::Other => palette.text,
    };
    div().text_sm().text_color(color).child(line)
}
