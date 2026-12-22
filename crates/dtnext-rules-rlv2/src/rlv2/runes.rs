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
    // Only wire ordering/optional fields vary by client theme. Values, labels
    // and the actual encode all belong to the shared collectible Buff type.
    let texts = labels.iter().map(|(key,text)| ((*key).to_owned(),None,Some((*text).to_owned())));
    let values = numbers.iter().map(|(key,n)| ((*key).to_owned(),Some(*n),None));
    let entries = if theme == "rogue_5" { values.chain(texts).collect() } else { texts.chain(values).collect() };
    super::RelicBuff { key:key.to_owned(),entries }.into_theme_rune(theme)
}
