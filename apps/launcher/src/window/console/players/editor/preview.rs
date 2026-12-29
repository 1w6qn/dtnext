use super::tr;
use serde_json::Value;

pub(super) fn child_path(path: &str, key: &str) -> String {
    format!("{path}/{}", key.replace('~', "~0").replace('/', "~1"))
}

fn summary(value: Option<&Value>) -> String {
    match value {
        None => tr("（无）").into(),
        Some(Value::Array(items)) => tr_format!("数组（{} 项）", "Array ({} items)", items.len()),
        Some(Value::Object(items)) => tr_format!("对象（{} 项）", "Object ({} fields)", items.len()),
        Some(v) => {
            let text = v.to_string();
            if text.chars().count() > 80 {
                format!("{}…", text.chars().take(80).collect::<String>())
            } else {
                text
            }
        }
    }
}

#[derive(Default)]
struct Changes {
    count: usize,
    lines: Vec<String>,
}

impl Changes {
    fn compare(&mut self, path: &str, old: Option<&Value>, new: Option<&Value>) {
        match (old, new) {
            (Some(Value::Object(a)), Some(Value::Object(b))) => {
                for (key, from) in a {
                    self.compare(&child_path(path, key), Some(from), b.get(key));
                }
                for (key, to) in b {
                    if !a.contains_key(key) {
                        self.compare(&child_path(path, key), None, Some(to));
                    }
                }
            }
            (Some(Value::Array(a)), Some(Value::Array(b))) => {
                for i in 0..a.len().max(b.len()) {
                    self.compare(&format!("{path}/{i}"), a.get(i), b.get(i));
                }
            }
            _ if old != new => {
                self.count += 1;
                if self.lines.len() < 40 {
                    self.lines
                        .push(format!("{path}\n{}  →  {}", summary(old), summary(new)));
                }
            }
            _ => {}
        }
    }
}

pub(super) fn describe(uid: &str, key: &str, before: &Value, after: &Value) -> String {
    let mut changes = Changes::default();
    changes.compare(key, Some(before), Some(after));
    let rest = changes.count - changes.lines.len();
    if rest > 0 {
        changes
            .lines
            .push(tr_format!("另有 {rest} 处未显示，确认时将一并写入。", "{rest} more changes are hidden and will be saved on confirmation."));
    }
    tr_format!(
        "UID {uid}  ·  {} 处修改\n\n{}", "UID {uid}  ·  {} changes\n\n{}",
        changes.count,
        changes.lines.join("\n\n")
    )
}
