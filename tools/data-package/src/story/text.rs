const MAX_STORY: usize = 2 * 1024 * 1024;

pub(super) fn valid_id(id: &str) -> bool {
    (1..=128).contains(&id.len())
        && id
            .bytes()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, b'_' | b'-' | b'#' | b'.'))
}

pub(super) fn story_text(asset: dtnext_unityfs::TextAsset) -> Option<(String, String)> {
    if !valid_id(&asset.name) || asset.script.len() > MAX_STORY {
        return None;
    }
    let text = String::from_utf8(asset.script).ok()?;
    let meaningful = text.trim_start_matches('\u{feff}').trim_start();
    let structured = meaningful.starts_with('[')
        && meaningful.lines().take(12).any(|line| {
            line.trim_start().strip_prefix('[').is_some_and(|cue| {
                matches!(
                    cue_key(cue).as_str(),
                    "header"
                        | "dialog"
                        | "name"
                        | "background"
                        | "charslot"
                        | "blocker"
                        | "decision"
                        | "voicewithin"
                        | "narration"
                        | "tutorial"
                        | "popupdialog"
                        | "title"
                        | "multiline"
                        | "sticker"
                        | "subtitle"
                )
            })
        });
    (structured
        && !text
            .chars()
            .any(|ch| ch.is_control() && !matches!(ch, '\r' | '\n' | '\t')))
    .then_some((asset.name, text))
}

fn cue_key(cue: &str) -> String {
    cue.split(|ch: char| matches!(ch, '(' | '=' | ']') || ch.is_whitespace())
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase()
}

pub(super) fn header_title(text: &str) -> Option<&str> {
    let line = text
        .trim_start_matches('\u{feff}')
        .trim_start()
        .lines()
        .next()?;
    let end = cue_end(line)?;
    let cue = &line[1..end];
    if cue_key(cue) != "header" {
        return None;
    }
    [
        attribute(cue, "name"),
        attribute(cue, "title"),
        Some(&line[end + 1..]),
    ]
    .into_iter()
    .flatten()
    .map(str::trim)
    .find(|s| !s.is_empty())
}

fn cue_end(line: &str) -> Option<usize> {
    let mut quote = None;
    let mut escaped = false;
    for (index, ch) in line.char_indices().skip(1) {
        if escaped {
            escaped = false;
            continue;
        }
        if let Some(q) = quote {
            if ch == '\\' {
                escaped = true;
            } else if ch == q {
                quote = None;
            }
        } else if matches!(ch, '"' | '\'') {
            quote = Some(ch);
        } else if ch == ']' {
            return Some(index);
        }
    }
    None
}

fn attribute<'a>(cue: &'a str, key: &str) -> Option<&'a str> {
    let mut quote = None;
    let mut escaped = false;
    for (i, ch) in cue.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if let Some(delimiter) = quote {
            if ch == '\\' {
                escaped = true;
            } else if ch == delimiter {
                quote = None;
            }
            continue;
        }
        if matches!(ch, '"' | '\'') {
            quote = Some(ch);
        }
        if ch != '=' {
            continue;
        }
        let lhs = cue[..i].trim_end();
        let start = lhs
            .char_indices()
            .rev()
            .find(|(_, ch)| !ch.is_ascii_alphanumeric() && *ch != '_')
            .map_or(0, |(i, ch)| i + ch.len_utf8());
        if !lhs[start..].eq_ignore_ascii_case(key) {
            continue;
        }
        let data = cue[i + 1..].trim_start();
        let q = data.chars().next()?;
        if !matches!(q, '"' | '\'') {
            continue;
        }
        let mut escaped = false;
        for (end, ch) in data[1..].char_indices() {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == q {
                return Some(&data[1..1 + end]);
            }
        }
    }
    None
}

pub(super) fn transcript(text: &str) -> String {
    let mut view = String::new();
    // Long tutorial cues continue onto the next line with a backslash.
    let joined = text.replace("\\\r\n", "").replace("\\\n", "");
    for line in joined
        .trim_start_matches('\u{feff}')
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
    {
        if let Some(end) = line.starts_with('[').then(|| cue_end(line)).flatten() {
            let cue = &line[1..end];
            let key = cue_key(cue);
            let body = line[end + 1..].trim();
            match key.as_str() {
                "name" | "multiline" => {
                    if let (Some(speaker), false) = (attribute(cue, "name"), body.is_empty()) {
                        view.push_str(speaker);
                        view.push_str("：");
                    }
                }
                "sticker" | "subtitle" => {
                    if let Some(text) = attribute(cue, "text").filter(|s| !s.trim().is_empty()) {
                        view.push_str(text);
                        view.push('\n');
                    }
                }
                "decision" => {
                    if let Some(options) = attribute(cue, "options") {
                        view.push_str("【选项】");
                        view.push_str(&options.replace(';', " / "));
                        view.push('\n');
                    }
                }
                "predicate" => {
                    if let Some(reference) =
                        attribute(cue, "references").filter(|ref_| !ref_.is_empty())
                    {
                        view.push_str("【分支 ");
                        view.push_str(reference);
                        view.push_str("】\n");
                    }
                }
                "header" => continue,
                _ => {}
            }
            if !body.is_empty() {
                view.push_str(body);
                view.push('\n');
            }
        } else if !line.starts_with("//") {
            view.push_str(line);
            view.push('\n');
        }
    }
    view
}
