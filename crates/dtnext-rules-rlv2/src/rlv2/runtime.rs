use dtnext_rules_core::{ext, prelude::*, tables::RLV2_TABLE};

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub(super) enum Theme {
    Phantom,
    Mizuki,
    Sami,
    Sarkaz,
    Sui,
    Black,
}
impl Theme {
    pub fn parse(id: &str) -> RuleResult<Self> {
        Ok(match id {
            "rogue_1" => Self::Phantom,
            "rogue_2" => Self::Mizuki,
            "rogue_3" => Self::Sami,
            "rogue_4" => Self::Sarkaz,
            "rogue_5" => Self::Sui,
            "rogue_6" => Self::Black,
            _ => return Err(RuleError::bad_request(format!("未知集成战略主题 {id}"))),
        })
    }
}
pub(super) fn theme(s: &mut PlayerState) -> RuleResult<String> {
    s.get_str(&["rlv2", "current", "game", "theme"])
        .filter(|v| !v.is_empty())
        .or_bad_request("当前没有探索")
}

pub(super) struct ActionContext<'s, 'p> {
    pub s: &'s mut PlayerState,
    pub p: &'p Package,
    pub now: i64,
    pub theme: String,
    pub detail: Record<'p>,
}
impl<'s, 'p> ActionContext<'s, 'p> {
    pub fn new(s: &'s mut PlayerState, p: &'p Package, now: i64) -> RuleResult<Self> {
        let theme = theme(s)?;
        let detail = p
            .record(RLV2_TABLE, "Details", &theme)
            .or_internal("探索主题缺少 Details")?;
        Ok(Self {
            s,
            p,
            now,
            theme,
            detail,
        })
    }
    pub fn modules(&self) -> RuleResult<Record<'p>> {
        self.p
            .record(RLV2_TABLE, "Modules", &self.theme)
            .or_internal("探索主题缺少 Modules")
    }
}
pub(super) fn count(s: &mut PlayerState, key: &str, delta: i64) -> RuleResult {
    let path = ["rlv2", "run", "record", key];
    let n = ext::ext_get_i64(s, &path)
        .unwrap_or(0)
        .checked_add(delta)
        .or_internal("探索计数溢出")?;
    ext::ext_set_i64(s, &path, n)?;
    Ok(())
}
