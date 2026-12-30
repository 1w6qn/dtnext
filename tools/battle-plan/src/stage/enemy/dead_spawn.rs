use super::{Definition, faction};
use anyhow::{Context, Result, ensure};
use dtnext_data::Package;
use serde::Serialize;

#[derive(Clone, Copy, Debug, Serialize)]
pub(crate) struct DeadSpawn {
    pub child: &'static str,
    pub count: u32,
    pub decrement: u32,
    pub offset_bound: f32,
    pub random_delay: f32,
    pub walk_only: bool,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub(crate) struct Fragment {
    pub arts_or_true_only: bool,
}

// enm_pfb_9 的父体挂载 enemy_dead_spawn，子体均为 PropLikeEnemy。
// 19061/19062 虽有同名黑板但没有天赋，15085 的 [dqji] 模板没有死亡动作。
const PAIRS: &[(&str, &str)] = &[
    ("enemy_1195_sfyin", "enemy_1196_msfyin"),
    ("enemy_1195_sfyin_2", "enemy_1196_msfyin_2"),
    ("enemy_1197_sfshu", "enemy_1198_msfshu"),
    ("enemy_1197_sfshu_2", "enemy_1198_msfshu_2"),
    ("enemy_1199_sfjin", "enemy_1200_msfjin"),
    ("enemy_1199_sfjin_2", "enemy_1200_msfjin_2"),
    ("enemy_1201_sfzhi", "enemy_1202_msfzhi"),
    ("enemy_1201_sfzhi_2", "enemy_1202_msfzhi_2"),
    ("enemy_1203_sfhu", "enemy_1204_msfhu"),
    ("enemy_1203_sfhu_2", "enemy_1204_msfhu_2"),
    ("enemy_1205_sfpin", "enemy_1206_msfpin"),
    ("enemy_1205_sfpin_2", "enemy_1206_msfpin_2"),
    ("enemy_1207_sfji", "enemy_1208_msfji"),
    ("enemy_1207_sfji_2", "enemy_1208_msfji_2"),
    ("enemy_1209_sfden", "enemy_1210_msfden"),
    ("enemy_1209_sfden_2", "enemy_1210_msfden_2"),
];

pub(super) fn parse(pkg: &Package, id: &str, f: &Definition<'_>) -> Result<Option<DeadSpawn>> {
    let Some(&(_, child)) = PAIRS.iter().find(|&&(parent, _)| parent == id) else {
        return Ok(None);
    };
    if !faction::verified_release(pkg) {
        return Ok(None);
    }
    let blades = matches!(id, "enemy_1207_sfji" | "enemy_1207_sfji_2");
    let count = f
        .talent("DeadSpawn.cnt")
        .context("missing_dead_spawn_count")?;
    ensure!(
        f.outer("PrefabKey").and_then(|r| r.str("MValue")) == Some(id)
            && f.outer_integer("Motion", -1) == 0
            && f.entry("TalentBlackboard", "Key", "DeadSpawn.enemy_key")
                .and_then(|r| r.str("ValueStr"))
                == Some(child)
            && count > 0.
            && count < u32::MAX as f32
            && count.fract() == 0.
            && f.layers
                .iter()
                .flat_map(|r| r.records("TalentBlackboard"))
                .all(|r| {
                    match r.str("Key").and_then(|k| k.strip_prefix("DeadSpawn.")) {
                        None | Some("enemy_key" | "cnt") => true,
                        Some("cnt_add") => blades,
                        _ => false,
                    }
                }),
        "unsupported_dead_spawn_override"
    );
    // [sfji] 在输出攻击时修改剩余数量，死亡回调把非正数量补至 1。
    let decrement = if blades {
        let delta = f
            .talent("DeadSpawn.cnt_add")
            .context("missing_dead_spawn_delta")?;
        ensure!(delta == -1., "unsupported_dead_spawn_delta");
        (-delta) as u32
    } else {
        0
    };
    // 两种死亡模板都排除坠落，使用死亡位置并沿原路线推进，不跳过检查点。
    // randomDelayRange 为秒，只有 [sfji] 的 passableMask 是 NONE。
    Ok(Some(DeadSpawn {
        child,
        count: count as u32,
        decrement,
        offset_bound: 0.5,
        random_delay: 0.7,
        walk_only: !blades,
    }))
}

pub(super) fn fragment(pkg: &Package, id: &str, f: &Definition<'_>) -> Result<Option<Fragment>> {
    if !PAIRS.iter().any(|&(_, child)| child == id) || !faction::verified_release(pkg) {
        return Ok(None);
    }
    let arts_or_true_only = matches!(
        id,
        "enemy_1204_msfhu" | "enemy_1204_msfhu_2" | "enemy_1206_msfpin" | "enemy_1206_msfpin_2"
    );
    // _acceptSpecificDamageType=1、_acceptDamageType=2 的两类仍接受真实伤害。
    let damage = if arts_or_true_only {
        "法术或真实"
    } else {
        ""
    };
    let hp = f.int("MaxHp", 0);
    let hits = format!("需要{hp}次{damage}伤害击倒");
    let book = f.handbook(pkg, id).context("missing_fragment_handbook")?;
    let listed = |text: &str| {
        book.records("AbilityList")
            .any(|r| r.str("Text") == Some(text))
    };
    ensure!(
        f.outer("PrefabKey").and_then(|r| r.str("MValue")) == Some(id)
            && f.outer_integer("Motion", -1) == 0
            && f.outer_integer("ApplyWay", -1) == 0
            && f.outer_integer("LifePointReduce", -1) == 1
            && f.int("Atk", -1) == 0
            && hp > 0
            && listed("无法被阻挡")
            && listed(&hits),
        "unsupported_dead_spawn_fragment"
    );
    Ok(Some(Fragment { arts_or_true_only }))
}
