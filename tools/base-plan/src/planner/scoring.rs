use super::*;

impl Model<'_> {
    pub(super) fn experience_quantum(&self) -> i64 {
        self.exp_items.values().fold(0_i64, |mut gcd, &value| {
            let mut remaining = value;
            while remaining != 0 {
                (gcd, remaining) = (remaining, gcd % remaining);
            }
            gcd
        })
    }

    pub(super) fn balances(&self, state: &mut PlayerState) -> Result<[i64; 3]> {
        let exp = self
            .exp_items
            .iter()
            .try_fold(0_i64, |sum, (id, value)| {
                sum.checked_add(state.inventory_count(id).checked_mul(*value)?)
            })
            .ok_or_else(|| anyhow::anyhow!("经验库存超出精确验证的数值范围"))?;
        Ok([
            state.wallet_balance(WalletCurrency::Gold),
            exp,
            state.wallet_balance(WalletCurrency::DiamondShard),
        ])
    }

    pub(super) fn score(&self, lmd: i64, exp: i64) -> (i128, i64, i64) {
        match self.options.objective {
            Objective::Lmd => (
                i128::from(lmd),
                if self.options.min_exp == 0 { 0 } else { exp },
                0,
            ),
            Objective::Experience => (i128::from(exp), lmd, 0),
            Objective::Balanced => (
                i128::from(lmd) * i128::from(self.options.lmd_weight)
                    + i128::from(exp) * i128::from(self.options.exp_weight),
                lmd,
                exp,
            ),
        }
    }

    fn drone_rank(&self, drones: i64) -> i64 {
        if self.drain_natural_drones {
            drones
        } else {
            -drones
        }
    }

    pub(super) fn terminal_rank(
        &self,
        lmd: i64,
        exp: i64,
        drones: i64,
        changes: usize,
        bars: i64,
    ) -> candidates::Rank {
        let (main, secondary, tertiary) = self.score(lmd, exp);
        (
            main,
            secondary,
            tertiary,
            self.drone_rank(drones),
            -(changes as i128),
            bars,
            0,
        )
    }

    pub(super) fn rank(&self, node: &Node, terminal: bool) -> candidates::Rank {
        let effort = i128::from(self.options.daily.cost_per_room) * node.staff_room_changes as i128;
        if terminal {
            let mut rank =
                self.terminal_rank(node.lmd, node.exp, node.drones, node.changes, node.bars);
            rank.0 -= effort;
            return rank;
        }
        let (main, secondary, tertiary) = self.score(node.lmd, node.exp);
        let main = main - effort;
        // 相同目标收益时，仍优先缩小最低收益缺口。
        let remaining = -i128::from(self.options.min_exp.saturating_sub(node.exp).max(0))
            - i128::from(self.options.min_lmd.saturating_sub(node.lmd).max(0));
        (
            main,
            secondary,
            tertiary,
            node.bars,
            remaining,
            self.drone_rank(node.drones),
            -(node.changes as i128),
        )
    }
}
