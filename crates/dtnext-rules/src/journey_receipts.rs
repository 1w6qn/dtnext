use dtnext_state::PlayerState;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::ext::{ext_get, ext_write};

pub(crate) const RECEIPTS: &[&str] = &["playerJourney", "receipts"];
const CAP: usize = 48;
const BYTE_CAP: usize = 80 * 1024;

pub(crate) fn short(value: &str) -> String {
    value.chars().filter(|c| !c.is_control()).take(96).collect()
}

#[derive(Deserialize, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Receipt {
    pub seq: u64,
    pub at: i64,
    pub kind: String,
    pub subject: String,
    pub action: String,
    pub amounts: Vec<(String, i64, i64)>,
    pub gifts: Vec<(String, i64)>,
    pub first: Vec<(String, i64)>,
    pub shortened: bool,
}

impl Receipt {
    fn bounded(mut self) -> Self {
        fn shorten(text: &mut String) {
            let mut remaining = 96;
            text.retain(|c| {
                if c.is_control() || remaining == 0 {
                    return false;
                }
                remaining -= 1;
                true
            });
        }
        shorten(&mut self.subject);
        shorten(&mut self.action);
        shorten(&mut self.kind);
        self.shortened |= self.gifts.len() > 24 || self.first.len() > 16 || self.amounts.len() > 8;
        self.gifts.truncate(24);
        self.first.truncate(16);
        self.amounts.truncate(8);
        for (id, _) in self.gifts.iter_mut().chain(&mut self.first) {
            shorten(id);
        }
        for (id, _, _) in &mut self.amounts {
            shorten(id);
        }
        self
    }
}

pub(crate) fn receipts(value: &Value) -> Vec<Receipt> {
    let mut rows = value
        .as_array()
        .into_iter()
        .flatten()
        .rev()
        .take(CAP)
        .filter_map(|row| Receipt::deserialize(row).ok())
        .filter(|row| matches!(row.kind.as_str(), "battle" | "draw" | "shop" | "store" | "squad"))
        .map(Receipt::bounded)
        .collect::<Vec<_>>();
    rows.reverse();
    rows
}

// 回执禁止写入随机种子、UID、原始请求或完整增量。
pub fn record(state: &mut PlayerState, mut row: Receipt) -> Result<(), crate::RuleError> {
    let mut rows = ext_get(state, RECEIPTS)
        .as_ref()
        .map(receipts)
        .unwrap_or_default();
    row.seq = rows.last().map_or(1, |prev| prev.seq.saturating_add(1));
    rows.push(row.bounded());
    let mut size = 0;
    let mut encoded = Vec::new();
    let keep = rows
        .iter()
        .rev()
        .take(CAP)
        .take_while(|row| {
            encoded.clear();
            size += serde_json::to_writer(&mut encoded, row).map_or(BYTE_CAP, |_| encoded.len() + 1);
            size <= BYTE_CAP
        })
        .count();
    rows.drain(..rows.len() - keep);
    ext_write(state, RECEIPTS, &rows)?;
    Ok(())
}
