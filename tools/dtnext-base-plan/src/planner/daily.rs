//! 日常排班偏好。默认空值不改变旧配置的序列化，也不进入最优性核验的决策空间。
use super::*;

#[derive(Default, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DailyOptions {
    /// 当前所在岗位不动；空闲干员保持空闲。
    pub locked_staff: BTreeSet<i64>,
    /// 固定贸易策略。制造配方由 room_production.keep 控制。
    pub fixed_trades: BTreeSet<String>,
    /// 使用者给每次调一间房估的操作代价；单位为当前收益目标，不是游戏消耗。
    pub cost_per_room: u32,
    pub reserve_drones: i64,
    pub timeline: bool,
    pub material_floor: BTreeMap<String, i64>,
    pub compare_regular: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub until: Option<i64>,
}

impl DailyOptions {
    pub(super) fn is_empty(&self) -> bool {
        self == &Self::default()
    }

    pub(super) fn validate(&self, rooms: &[Room], state: &mut PlayerState) -> Result<()> {
        for id in &self.locked_staff {
            ensure!(
                *id > 0 && state.contains(&["building", "chars", &id.to_string()]),
                "存档里找不到锁定干员 #{id}，请刷新后重新选择"
            );
        }
        for slot in &self.fixed_trades {
            ensure!(
                rooms.iter().any(|r| &r.id == slot && r.kind == "TRADING"),
                "锁定的贸易站 {slot} 已不存在"
            );
        }
        ensure!(self.reserve_drones >= 0, "无人机保留量不能为负");
        Ok(())
    }

    pub(super) fn funds_available(&self, state: &mut PlayerState) -> bool {
        self.material_floor
            .iter()
            .all(|(id, floor)| state.inventory_count(id) >= *floor)
    }

    pub(super) fn preserves_staff(
        &self,
        before: &BTreeMap<String, Vec<i64>>,
        after: &BTreeMap<String, Vec<i64>>,
    ) -> bool {
        if self.locked_staff.is_empty() {
            return true;
        }
        let pins = |rooms: &BTreeMap<String, Vec<i64>>| {
            let mut positions = BTreeMap::new();
            for (room, ids) in rooms {
                for (position, id) in ids.iter().enumerate() {
                    if self.locked_staff.contains(id) {
                        positions.insert(*id, (room.to_owned(), position));
                    }
                }
            }
            positions
        };
        pins(before) == pins(after)
    }
}
