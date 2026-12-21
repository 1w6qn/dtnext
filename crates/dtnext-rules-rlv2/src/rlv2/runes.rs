use dtnext_rules_core::prelude::*;

pub(super) struct Runes {
    theme: &'static str,
    pub entries: Vec<Value>,
}

impl Runes {
    pub(super) fn new(theme: &'static str) -> Self {
        Self { theme, entries: Vec::new() }
    }

    pub(super) fn emit(&mut self, key: &str, numbers: &[(&str, f64)], labels: &[(&str, &str)]) {
        self.entries.push(encode(self.theme, key, labels, numbers));
    }

    pub(super) fn attr(&mut self, key: &str, numbers: &[(&str, f64)]) {
        self.emit(key, numbers, &[]);
    }

    pub(super) fn prefab(&mut self, key: &str, prefab: &str, numbers: &[(&str, f64)]) {
        self.emit(key, numbers, &[("key", prefab)]);
    }

    pub(super) fn global(&mut self, prefab: &str, numbers: &[(&str, f64)]) {
        self.prefab("global_buff_normal", prefab, numbers);
    }

    pub(super) fn targeted(&mut self, prefab: &str, numbers: &[(&str, f64)], selectors: &[(&str, &str)]) {
        let mut labels = vec![("key", prefab)];
        labels.extend_from_slice(selectors);
        self.emit("global_buff_normal", numbers, &labels);
    }
}

pub(super) fn encode(theme: &str, key: &str, labels: &[(&str, &str)], numbers: &[(&str, f64)]) -> Value {
    let texts = labels.iter().map(|(key, text)| json!({"key":key,"value":0,"valueStr":text}));
    let values = numbers.iter().map(|(key, value)| match theme {
        "rogue_1" => json!({"key":key,"value":value}),
        _ => json!({"key":key,"value":value,"valueStr":null}),
    });
    let blackboard: Vec<_> = if theme == "rogue_5" {
        values.chain(texts).collect()
    } else {
        texts.chain(values).collect()
    };
    json!({"key":key,"blackboard":blackboard})
}
