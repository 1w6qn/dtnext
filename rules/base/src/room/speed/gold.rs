use super::*;

/// 产线提供者不受自身新增产线加成。官服 slot_6 的效率 0.48 对应 4 条产线。
pub(super) fn gold_line_value(description: &str, gold_lines: i64) -> f64 {
    let anchor = some_or!(description.find("赤金生产线"), return 0.0);
    let before = percent_before(description, anchor);
    if description.contains("额外提供") {
        return before;
    }
    let Some(percent) = percent_after(description, anchor) else {
        // 纯提供者（「每 N 名…提供 K 条」）不直接加生产效率。
        return before;
    };
    let step = number_after(description, "每有").unwrap_or(1).max(1) as i64;
    before + percent * ((gold_lines / step) as f64)
}

pub(super) fn gold_line_provider_value(description: &str, gold_lines: i64) -> i64 {
    let step = number_after(description, "每有").unwrap_or(0);
    let extra = number_after(description, "额外提供").unwrap_or(0);
    if step <= 0 || extra <= 0 {
        return 0;
    }
    (gold_lines.max(0) / step).saturating_mul(extra)
}

const DURIN_TERM: &str = "cc.tag.durin";

pub(super) fn durin_provider_lines(buffs: &[ActiveBuff], durin_count: i64) -> i64 {
    if durin_count <= 0 {
        return 0;
    }
    let mut lines = 0;
    for buff in buffs
        .iter()
        .filter(|buff| buff.buff_id.starts_with("trade_ord_line_durin"))
    {
        let cap = number_after(&buff.description, "最多").unwrap_or(4).max(0);
        let per = number_after(&buff.description, "提供").unwrap_or(1).max(0);
        lines += durin_count.min(cap) * per;
    }
    lines
}

#[derive(Debug, Clone, Copy, Default)]
struct GoldLineProviders {
    durin: i64,
    global: i64,
}

pub(super) struct GoldContext<'a> {
    pub(super) base: i64,
    global: bool,
    global_durin_lines: i64,
    global_provider_lines: i64,
    providers: HashMap<&'a str, GoldLineProviders>,
}

impl GoldContext<'_> {
    pub(super) fn lines_for_slot(&self, slot: &str) -> i64 {
        let own = self.providers.get(slot).copied().unwrap_or_default();
        if !self.global {
            return self.base.saturating_add(own.durin);
        }
        self.base
            .saturating_add(self.global_durin_lines)
            .saturating_add(self.global_provider_lines.saturating_sub(own.global))
    }
}

pub(super) fn gold_context<'a>(
    state: &mut PlayerState,
    package: &Package,
    slots: &'a [RoomSlot],
    active: &HashMap<i64, Vec<ActiveBuff>>,
    char_ids: &HashMap<i64, String>,
    base: i64,
) -> GoldContext<'a> {
    let trading = || slots.iter().filter(|slot| slot.room_type == "TRADING");
    let mut has_provider = false;
    let mut durin_excludes_activity = false;
    for buff in trading()
        .flat_map(|slot| &slot.members)
        .filter_map(|inst| active.get(inst))
        .flatten()
        .filter(|buff| buff.buff_id.starts_with("trade_ord_line_durin"))
    {
        has_provider = true;
        if buff.description.contains("活动室") {
            durin_excludes_activity = true;
            break;
        }
    }
    let activity_room_exclusion =
        crate::skills::ACTIVITY_ROOM_EXCLUSION.enabled(state);
    let durin_count = if has_provider {
        stationed_term_count_scoped(
            slots,
            char_ids,
            package,
            DURIN_TERM,
            activity_room_exclusion && durin_excludes_activity,
        )
    } else {
        0
    };
    let global = trade_gold_line_global_enabled(state);
    let mut providers = HashMap::<&str, GoldLineProviders>::new();
    for slot in trading() {
        let mut lines = GoldLineProviders::default();
        for buffs in slot.members.iter().filter_map(|inst| active.get(inst)) {
            lines.durin = lines
                .durin
                .saturating_add(durin_provider_lines(buffs, durin_count));
        }
        providers.insert(&slot.slot_id, lines);
    }
    if global {
        let global_base = base.saturating_add(
            providers
                .values()
                .map(|provider| provider.durin)
                .fold(0_i64, i64::saturating_add),
        );
        for slot in trading() {
            let mut added = 0_i64;
            for buff in slot.members
                .iter()
                .filter_map(|inst| active.get(inst))
                .flatten()
                .filter(|buff| buff.buff_id.starts_with("trade_ord_line_gold"))
            {
                added = added
                    .saturating_add(gold_line_provider_value(&buff.description, global_base));
            }
            if let Some(lines) = providers.get_mut(slot.slot_id.as_str()) {
                lines.global = added;
            }
        }
    }
    let global_durin_lines = providers
        .values()
        .map(|provider| provider.durin)
        .fold(0_i64, i64::saturating_add);
    let global_provider_lines = providers
        .values()
        .map(|provider| provider.global)
        .fold(0_i64, i64::saturating_add);
    GoldContext {
        base,
        global,
        global_durin_lines,
        global_provider_lines,
        providers,
    }
}
