use super::*;

impl EffectState {
    pub fn apply_bond_packet(
        &mut self,
        season: &Value,
        economy: &mut Economy,
        source: i32,
        sequence: i16,
        changes: &[BondLayerChange],
    ) -> RuleResult<bool> {
        RuleError::reject_if(
            sequence <= 0 || changes.is_empty(),
            "卫戍协议盟约回报序号或内容无效",
        )?;
        let receipt = BondReceipt {
            source,
            changes: changes.to_vec(),
        };
        if let Some(previous) = self.bond_receipts.get(&sequence) {
            return if previous == &receipt {
                Ok(false)
            } else {
                Err(RuleError::bad_request("卫戍协议盟约回报与已接收内容冲突"))
            };
        }
        let mut bonds = economy.bonds.clone();
        apply_bond_changes(season, economy, &mut bonds, source, changes)?;
        self.bond_receipts.insert(sequence, receipt);
        economy.bonds = bonds;
        Ok(true)
    }
}

pub fn active_bond_layers(economy: &Economy) -> i32 {
    economy
        .bonds
        .values()
        .filter(|bond| bond.is_active)
        .map(|bond| (bond.stack_persist_cnt + bond.stack_tmp_cnt).clamp(0, MAX_BOND_LAYERS))
        .sum()
}

pub(in super::super) fn apply_bond_changes(
    season: &Value,
    economy: &Economy,
    bonds: &mut BTreeMap<String, BondStatus>,
    source: i32,
    changes: &[BondLayerChange],
) -> RuleResult {
    if !economy.characters.contains_key(&source) {
        return Err(invalid_bond());
    }
    for change in changes {
        let (id, status) = bonds
            .iter_mut()
            .find(|(_, row)| row.bond_identifier == i32::from(change.bond_identifier))
            .ok_or_else(invalid_bond)?;
        if !status.is_active || no_stack(season, id) {
            return Err(invalid_bond());
        }
        let bucket = if change.temporary {
            &mut status.stack_tmp_cnt
        } else {
            &mut status.stack_persist_cnt
        };
        // 客户端回报的是所改分组的层数，已按上下限截断。
        let total = (*bucket + i32::from(change.add_count)).clamp(0, MAX_BOND_LAYERS);
        if change.add_count == 0 || total == *bucket || total != i32::from(change.total_count) {
            return Err(invalid_bond());
        }
        *bucket = total;
    }
    Ok(())
}

fn invalid_bond() -> RuleError {
    RuleError::bad_request("卫戍协议盟约叠层回报无效")
}

pub(super) fn no_stack(season: &Value, id: &str) -> bool {
    season["bondInfoDict"][id]["noStack"] == true
}

pub(super) fn add_activated_bond_layer(
    season: &Value,
    id: &str,
    status: &mut BondStatus,
    layer: i32,
) {
    if status.is_active && !no_stack(season, id) {
        status.stack_persist_cnt = status
            .stack_persist_cnt
            .saturating_add(layer)
            .clamp(0, MAX_BOND_LAYERS);
    }
}
