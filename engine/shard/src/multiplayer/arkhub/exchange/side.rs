use dtnext_state::PlayerState;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct FieldResult {
    path: Vec<String>,
    object_parents: usize,
    before: FieldValue,
    after: FieldValue,
}

// 字段缺失与显式 null 在游戏状态中含义不同。
#[derive(Clone, PartialEq, Serialize, Deserialize)]
enum FieldValue {
    Absent,
    Present(Value),
}

impl FieldValue {
    fn from_ref(value: Option<&Value>) -> Self {
        value.cloned().map_or(Self::Absent, Self::Present)
    }
    fn matches(&self, value: Option<&Value>) -> bool {
        match self {
            Self::Absent => value.is_none(),
            Self::Present(expected) => Some(expected) == value,
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PreparedSide {
    fields: Vec<FieldResult>,
    pub(super) result: Map<String, Value>,
}

impl PreparedSide {
    pub(super) fn capture(
        current: &mut PlayerState,
        next: &mut PlayerState,
        result: Map<String, Value>,
    ) -> anyhow::Result<Self> {
        let parts = next.changed_partitions(current, crate::storage::partitions::PARTITION_DEPTH)?;
        let mut raw = Vec::new();
        parts.append_json(&mut raw, &mut Default::default())?;
        let actual: Map<String, Value> = dtnext_json::from_slice(&raw)?;
        let mut fields = Vec::new();
        for (key, value) in actual {
            let old = current.get(&[&key]);
            diff(&mut vec![key], old.as_ref(), Some(&value), 0, &mut fields);
        }
        Ok(Self { fields, result })
    }

    pub(super) fn compatible(&self, changes: &Map<String, Value>, full: bool) -> bool {
        self.fields.iter().all(|field| {
            let mut node = changes.get(&field.path[0]);
            if node.is_none() && !full {
                return true;
            }
            for (depth, key) in field.path[1..].iter().enumerate() {
                node = match node {
                    Some(Value::Object(map)) => map.get(key),
                    Some(_) => return false,
                    None if depth < field.object_parents => return false,
                    None => None,
                };
            }
            field.before.matches(node)
        })
    }

    pub(super) fn install(&self, player: &mut PlayerState) -> anyhow::Result<()> {
        let mut current = Map::new();
        for field in &self.fields {
            let key = &field.path[0];
            if !current.contains_key(key) {
                if let Some(value) = player.get(&[key]) {
                    current.insert(key.clone(), value);
                }
            }
        }
        anyhow::ensure!(
            self.compatible(&current, true),
            "committed ArkHub exchange fields no longer match player baseline"
        );
        for field in &self.fields {
            let path: Vec<_> = field.path.iter().map(String::as_str).collect();
            match &field.after {
                FieldValue::Present(value) => {
                    player.set_value(&path, value)?;
                }
                FieldValue::Absent => {
                    player.remove_value_with_delta(&path)?;
                }
            }
        }
        Ok(())
    }

    pub(super) fn validate(&self) -> anyhow::Result<()> {
        for field in &self.fields {
            anyhow::ensure!(
                !field.path.is_empty()
                    && field.object_parents < field.path.len()
                    && field.path.len() <= crate::storage::partitions::PARTITION_DEPTH
                    && field
                        .path
                        .iter()
                        .all(|key| !key.is_empty() && !key.chars().any(char::is_control))
                    && field.before != field.after,
                "invalid ArkHub exchange result field"
            );
        }
        Ok(())
    }
}

fn diff(
    path: &mut Vec<String>,
    old: Option<&Value>,
    new: Option<&Value>,
    object_parents: usize,
    out: &mut Vec<FieldResult>,
) {
    if old == new {
        return;
    }
    // 新对象按子字段记录，保留其他请求写入的同级字段。
    if let Some(Value::Object(b)) = new {
        let a = old.and_then(Value::as_object);
        if a.is_some() || (old.is_none() && !b.is_empty()) {
            let parents = object_parents + usize::from(a.is_some());
            for (key, child) in b {
                path.push(key.clone());
                diff(path, a.and_then(|a| a.get(key)), Some(child), parents, out);
                path.pop();
            }
            if let Some(a) = a {
                for (key, child) in a.iter().filter(|(key, _)| !b.contains_key(*key)) {
                    path.push(key.clone());
                    diff(path, Some(child), None, parents, out);
                    path.pop();
                }
            }
            return;
        }
    }
    out.push(FieldResult {
        path: path.clone(),
        object_parents,
        before: FieldValue::from_ref(old),
        after: FieldValue::from_ref(new),
    });
}
