use dtnext_rules_core::prelude::*;

use super::{Grant, RunRewards};
use crate::rlv2::{
    add_inventory_relic, content, push,
    random::{active_pool_config, pool_index},
    rng_below, rogue_2_archive, rogue_2_modes, rogue_3_chaos, rogue_4_mechanics, rogue_6,
    rogue_6_relics, roguelike_item_type, PoolKind, RandomSource, SeededRng,
};

// 原包没有给出池成员和权重。沿用黑流树海档案 2026-10-25 的观测名单，
// 按 2.7.91 各主题 Items 中名称、描述均唯一匹配的 legacy 编号等权抽取。
pub(in crate::rlv2) fn draw_small_gift(
    state: &mut PlayerState,
    pkg: &Package,
    theme: &str,
    detail: &Record<'_>,
    current: &Value,
    rng: &mut SeededRng,
) -> RuleResult<String> {
    let numbers: &[u16] = match theme {
        "rogue_3" => &[
            31, 61, 67, 71, 73, 76, 79, 85, 88, 91, 94, 95, 96, 97, 107, 111, 113, 117, 121, 129,
            141, 147, 154, 159,
        ],
        "rogue_4" => &[
            30, 56, 62, 66, 68, 71, 74, 80, 83, 86, 89, 90, 91, 92, 102, 106, 109, 113, 117, 125,
            131, 137, 143, 147, 179,
        ],
        "rogue_6" => &[
            107, 108, 84, 87, 12, 15, 18, 5, 8, 81, 128, 129, 130, 33, 66, 68, 70, 72, 78, 76, 2,
            114, 92, 61, 105,
        ],
        _ => return Err(RuleError::internal(format!("{theme} 未配置古地树实奖励池"))),
    };
    let available =
        (theme == "rogue_6").then(|| rogue_6_relics::random_pool(state, detail, current));
    let candidates = numbers
        .iter()
        .map(|number| format!("{theme}_relic_legacy_{number}"))
        .filter(|id| roguelike_item_type(detail, id) == Some("RELIC"))
        .filter(|id| {
            available.as_ref().map_or_else(
                || !content::has_relic_family(pkg, current, id),
                |pool| pool.contains(id),
            )
        })
        .collect::<Vec<_>>();
    candidates
        .get(rng_below(rng, candidates.len()))
        .cloned()
        .or_internal("古地树实的奖励池中没有可发放的收藏品")
}

impl Grant<'_, '_> {
    pub(super) fn award_pool(&mut self, pool: &str, count: i64, rng: &mut SeededRng) -> RuleResult {
        let RunRewards {
            pkg,
            theme,
            detail,
            now,
            ..
        } = self.run;
        if count < 0 {
            return Err(RuleError::internal(format!("奖励池 {pool} 不能作为消耗项")));
        }
        // 前一件的即时效果可能改变下一次抽取的资格。
        for _ in 0..count {
            let id = match (theme, pool) {
                (_, "pool_small_gift") => {
                    draw_small_gift(self.state, pkg, theme, detail, self.current, rng)?
                }
                ("rogue_2", "pool_meide" | "pool_meide_challenge") => {
                    // 原包只给出随机收藏品数量，沿用本局解锁资格与收藏品池权重。
                    let mut candidates =
                        rogue_2_archive::pool(self.state, pkg, detail, self.current, "relic");
                    let config = active_pool_config(self.state, theme)?;
                    let index = pool_index(rng, &candidates, config.as_ref(), PoolKind::ItemRelic)
                        .or_internal("萨尔贡的慷慨没有可发放的收藏品")?;
                    candidates.swap_remove(index)
                }
                ("rogue_6", _) => {
                    rogue_6::reward_pools::draw(self.state, pkg, detail, self.current, pool, rng)?
                }
                ("rogue_3", "pool_all_totem") => rogue_3_chaos::random_totem(
                    self.current,
                    pkg,
                    &format!("reward|{}", rng.next_f64()),
                )
                .or_internal("密文板奖励池为空")?,
                ("rogue_4", "pool_sacrifice_n" | "pool_sacrifice_r") => {
                    let rarity = if pool.ends_with("_r") { 3 } else { 2 };
                    let items =
                        rogue_4_mechanics::reward_candidates(pkg, self.current, rarity, 1, rng)?;
                    let Some(item) = items.first() else { break };
                    item.field_str("id")
                        .or_internal("献祭奖励缺少藏品编号")?
                        .to_owned()
                }
                ("rogue_4", "pool_fragment_3" | "pool_fragment_4" | "pool_fragment_5") => {
                    let kind = match pool {
                        "pool_fragment_3" => rogue_4_mechanics::INSPIRATION,
                        "pool_fragment_4" => rogue_4_mechanics::WISH,
                        _ => rogue_4_mechanics::IDEA_TYPE,
                    };
                    rogue_4_mechanics::random_fragment(pkg, Some(kind), rng)
                        .or_internal("藏品奖励的思绪池为空")?
                }
                ("rogue_4", "pool_remix_band") => {
                    let variants = detail
                        .records("Relics")
                        .filter_map(|row| row.str("Key"))
                        .filter(|id| id.starts_with("rogue_4_band_22_"))
                        .collect::<Vec<_>>();
                    let id = variants
                        .get(rng_below(rng, variants.len()))
                        .or_internal("组合分队奖励池为空")?;
                    add_inventory_relic(self.state, self.current, id, now)?;
                    self.activate_relic(id)?;
                    continue;
                }
                // 诡谲断章的魂灵之谜由隐区入口发放。
                ("rogue_4", "pool_portal_relic") => break,
                _ => {
                    return Err(RuleError::internal(format!(
                        "{theme} 缺少奖励池 {pool} 的抽取规则"
                    )))
                }
            };
            self.secondary(&id, 1)?;
            if matches!(
                pool,
                "pool_meide" | "pool_meide_challenge" | "pool_small_gift"
            ) {
                // 官服 268/270：开局启示发出的四件收藏品计入任务，固定藏品不计入。
                if theme == "rogue_2" && self.player["state"] == "INIT" {
                    rogue_2_modes::progress(pkg, self.current, self.player, "ITEM_GET", "RELIC", 1);
                }
                let variant = content::effective_relic_id(pkg, self.current, &id);
                self.pushes.push(push::random_relic(variant));
            }
        }
        Ok(())
    }
}
