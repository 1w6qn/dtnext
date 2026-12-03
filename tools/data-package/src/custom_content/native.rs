use std::fmt::Write;

use super::Entry;

pub(super) const PAGE_SIZE: usize = 128;

pub(super) fn probe(records: &[Entry]) -> String {
    assert!(records.len() <= PAGE_SIZE);
    let mut script = String::from("local records = {\n");
    for entry in records {
        script.push_str("  {");
        lua_string(&mut script, &entry.table);
        script.push_str(", ");
        lua_string(&mut script, &entry.container);
        script.push_str(", ");
        lua_string(&mut script, &entry.id);
        script.push_str("},\n");
    }
    script.push_str("}\n");
    script.push_str(include_str!("../../custom-content/check-native.lua"));
    script
}

fn lua_string(script: &mut String, value: &str) {
    script.push('"');
    for byte in value.bytes() {
        match byte {
            b'"' => script.push_str("\\\""),
            b'\\' => script.push_str("\\\\"),
            b' '..=b'~' => script.push(char::from(byte)),
            _ => write!(script, "\\{byte:03}").unwrap(),
        }
    }
    script.push('"');
}
