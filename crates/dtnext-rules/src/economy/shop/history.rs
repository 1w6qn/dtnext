use super::*;

/// 分组商店没有直属 info。读取时取各组同一商品的最大值，写入只改指定账本。
pub(crate) enum PurchaseHistory {
    Direct(Vec<Value>),
    Grouped(Vec<Value>),
}

impl PurchaseHistory {
    pub(crate) fn load(state: &mut PlayerState, store: &str) -> Self {
        if let Some(Value::Array(rows)) = state.get(&["shop", store, "info"]) {
            return Self::Direct(rows);
        }
        let mut rows = Vec::new();
        if let Some(groups) = state.object_rows(&["shop", store]) {
            for (_, group) in groups {
                if let Some(Value::Array(group_rows)) = group.get_value("info") {
                    rows.extend(group_rows);
                }
            }
        }
        Self::Grouped(rows)
    }

    fn rows(&self) -> &[Value] {
        match self {
            Self::Direct(rows) | Self::Grouped(rows) => rows,
        }
    }

    pub(crate) fn contains_direct(&self, id: &str) -> bool {
        matches!(self, Self::Direct(rows) if rows.iter().any(|row| row.field_str("id") == Some(id)))
    }

    pub(crate) fn count(&self, id: &str) -> i64 {
        self.rows().iter()
            .filter(|row| row.field_str("id") == Some(id))
            .map(|row| row["count"].i64_or_zero())
            .fold(0, i64::max)
    }

    // 有 ID 就保留记录，count 缺失或非正时也需区分“从未购买”。
    pub(super) fn counts(&self) -> HashMap<&str, i64> {
        let mut counts = HashMap::new();
        for row in self.rows() {
            if let Some(id) = row.field_str("id") {
                let count = counts.entry(id).or_insert(0);
                *count = (*count).max(row["count"].i64_or_zero());
            }
        }
        counts
    }

    pub(crate) fn exceeds(&self, id: &str, count: i64, limit: i64) -> bool {
        limit >= 0 && self.count(id).checked_add(count).is_none_or(|total| total > limit)
    }

    pub(crate) fn add(&mut self, id: &str, count: i64) -> RuleResult {
        match self {
            Self::Direct(rows) => increment(rows, id, count),
            Self::Grouped(_) => {
                *self = Self::Direct(vec![json!({ "id": id, "count": count })]);
                Ok(())
            }
        }
    }

    pub(crate) fn save(self, state: &mut PlayerState, store: &str) -> RuleResult {
        if let Self::Direct(rows) = self {
            state.set_value(&["shop", store, "info"], Value::Array(rows))?;
        }
        Ok(())
    }

    pub(crate) fn record_pack(state: &mut PlayerState, group: &str, id: &str) -> RuleResult {
        let path = ["shop", "GP", group, "info"];
        let mut rows = match state.get(&path) {
            Some(Value::Array(rows)) => rows,
            _ => Vec::new(),
        };
        increment(&mut rows, id, 1)?;
        state.set_value(&path, Value::Array(rows))?;
        Ok(())
    }
}

fn increment(rows: &mut Vec<Value>, id: &str, count: i64) -> RuleResult {
    if let Some(row) = rows.iter_mut().find(|row| row.field_str("id") == Some(id)) {
        let previous = row.get("count").and_then(value_i64).unwrap_or(0);
        row["count"] = json!(previous.checked_add(count).or_internal("商店购买记录溢出")?);
    } else {
        rows.push(json!({ "id": id, "count": count }));
    }
    Ok(())
}
