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

    fn pack_path(group: &str) -> [&str; 4] {
        ["shop", "GP", group, "info"]
    }

    pub(crate) fn pack_count(state: &mut PlayerState, group: &str, id: &str) -> i64 {
        match state.get(&Self::pack_path(group)) {
            Some(Value::Array(rows)) => Self::Direct(rows).count(id),
            _ => 0,
        }
    }

    pub(crate) fn record_pack(state: &mut PlayerState, group: &str, id: &str) -> RuleResult {
        let path = Self::pack_path(group);
        let mut info = state.get(&path).unwrap_or_else(|| json!([]));
        increment(info.as_array_mut().or_internal("组合包购买记录不是数组")?, id, 1)?;
        state.set_value(&path, info)?;
        Ok(())
    }
}

fn increment(rows: &mut Vec<Value>, id: &str, count: i64) -> RuleResult {
    let slot = purchase_count_mut(rows, id);
    let previous = value_i64(slot).unwrap_or(0);
    *slot = json!(previous.checked_add(count).or_internal("商店购买记录溢出")?);
    Ok(())
}

fn purchase_count_mut<'a>(rows: &'a mut Vec<Value>, id: &str) -> &'a mut Value {
    let index = rows.iter().position(|row| row.field_str("id") == Some(id)).unwrap_or_else(|| {
        rows.push(json!({ "id": id }));
        rows.len() - 1
    });
    &mut rows[index]["count"]
}

// 模板商店和卫戍商店的 info 按首条记录读写，不跨分组取最大值。
pub(crate) fn bought_count(entry: &Map<String, Value>, id: &str) -> i64 {
    entry
        .field_array("info")
        .into_iter()
        .flatten()
        .find(|row| row.field_str("id") == Some(id))
        .and_then(|row| row.field_i64("count"))
        .unwrap_or(0)
}

pub(crate) fn record_bought(entry: &mut Map<String, Value>, id: &str, total: i64) {
    let rows = entry
        .get_mut("info")
        .and_then(Value::as_array_mut)
        .expect("validated purchase history");
    *purchase_count_mut(rows, id) = json!(total);
}

#[derive(Clone, Copy)]
pub(crate) struct Progress {
    pub(crate) order: i64,
    pub(crate) count: i64,
}

impl Progress {
    // 完成最后一档后仍显示该档，用 count 标记整条阶梯已兑完。
    pub(crate) fn from_order(order: i64, tiers: usize) -> Self {
        Self { order: order.min(tiers as i64), count: i64::from(order > tiers as i64) }
    }

    pub(crate) fn value(self) -> Value {
        json!({ "order": self.order, "count": self.count })
    }

    pub(crate) fn read(entry: &Map<String, Value>, id: &str) -> Self {
        let record = entry.get("progressInfo").and_then(|info| info.get(id));
        Self {
            order: record.and_then(|row| row.field_i64("order")).unwrap_or(1),
            count: record.and_then(|row| row.field_i64("count")).unwrap_or(0),
        }
    }

    pub(crate) fn for_purchase(entry: &Map<String, Value>, id: &str) -> Option<Self> {
        let Some(record) = entry.get("progressInfo").and_then(|info| info.get(id)) else {
            return Some(Self { order: 1, count: 0 });
        };
        Some(Self {
            order: record.field_i64("order")?,
            count: record.field_i64("count")?,
        })
    }

    pub(crate) fn completed_at(self, order: i64) -> bool {
        self.order == order && self.count == 1
    }

    pub(crate) fn includes(self, order: i64) -> bool {
        order < self.order || self.completed_at(order)
    }

    pub(crate) fn after_purchase(order: i64, next: Option<i64>) -> Self {
        match next {
            Some(order) => Self { order, count: 0 },
            None => Self { order, count: 1 },
        }
    }

    pub(crate) fn store(self, entry: &mut Map<String, Value>, id: &str) {
        let progress = entry.get_mut("progressInfo").expect("validated progress history");
        progress[id] = self.value();
    }
}
