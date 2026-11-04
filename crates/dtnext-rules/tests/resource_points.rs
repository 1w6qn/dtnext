//! 基建资源点生产端（B 第十三切片）：产出分支、转化、池汇总。
//!
//! 真实存档或内容包缺失时跳过（与其它 rules 测试一致）。
use std::collections::{BTreeMap, HashMap};

use dtnext_data::Package;
use dtnext_rules::{
    apply_transformations, resource_point_produce, resource_pool_from_state, stationed_chars,
    ActiveBuff, ResourcePointCtx,
};
use dtnext_state::PlayerState;

const REAL_SAVE: &str = "D:/develop/DoctorateTs/data/user/databases/1.json";
const PKG_HASH: &str = "7b477ef37290279afe6453925b661b3fb9f882d5934cb8e0e3d204ed2627d793";

fn open_pkg() -> Option<Package> {
    Package::open(&format!("../../data/pkg/{PKG_HASH}")).ok()
}

fn real_state() -> Option<PlayerState> {
    let raw = std::fs::read_to_string(REAL_SAVE).ok()?;
    Some(PlayerState::from_save_str(&raw).expect("import real save"))
}

fn buff(id: &str, description: &str) -> ActiveBuff {
    ActiveBuff {
        buff_id: id.to_string(),
        description: description.to_string(),
        room_type: None,
        cond_level: 1,
        cond_phase: 0,
        targets: Vec::new(),
    }
}

/// 真实存档：工程机器人 = min(64, 设施等级和 73)，其余无人产出 ⇒ 池恰好 `{bd_malist: 64}`。
#[test]
fn real_save_pool_is_exactly_the_engineering_robots() {
    let Some(package) = open_pkg() else {
        eprintln!("skip: content package not built");
        return;
    };
    let Some(mut state) = real_state() else {
        eprintln!("skip: real save not found");
        return;
    };
    let (chars, ctx) = stationed_chars(&mut state);
    assert_eq!(chars.len(), 43, "真实存档在岗 43 人");
    assert_eq!(ctx.facility_level_sum, 73, "除通道/电梯外设施等级和");
    assert_eq!(ctx.dorm_occupants, 12);
    assert_eq!(ctx.dorm_level_sum, 15);
    let pool = resource_pool_from_state(&mut state, &package);
    let pool: BTreeMap<&str, i64> = pool.iter().map(|(k, v)| (k.as_str(), *v)).collect();
    let expected: BTreeMap<&str, i64> = BTreeMap::from([("bd_malist", 64)]);
    assert_eq!(pool, expected, "池必须恰好是工程机器人 64 点");
}

/// 宿舍人数乘算：12 名在岗 → 每 1 名 +1 就是 12 点。
#[test]
fn dorm_occupancy_multiplies_the_tag_value() {
    let ctx = ResourcePointCtx {
        dorm_occupants: 12,
        dorm_level_sum: 15,
        facility_level_sum: 73,
    };
    let out = resource_point_produce(
        &[buff(
            "dorm_bd_num[000]",
            "该宿舍内每有<@cc.vup>1</>名干员，<$cc.bd_B><@cc.vup>+1</>",
        )],
        &ctx,
        None,
    );
    assert_eq!(out.get("bd_B").copied(), Some(12));
    // 每 2 名 +1 ⇒ 12/2 = 6
    let halved = resource_point_produce(
        &[buff(
            "dorm_bd_num2",
            "该宿舍内每有<@cc.vup>2</>名干员，<$cc.bd_B><@cc.vup>+1</>",
        )],
        &ctx,
        None,
    );
    assert_eq!(halved.get("bd_B").copied(), Some(6));
}

/// 自身心情档位：`大于 12` 与 `处于 12 以下` 互斥。
#[test]
fn self_mood_threshold_picks_one_branch() {
    let ctx = ResourcePointCtx::default();
    let above = buff(
        "control_costToBD[000]",
        "当自身心情大于<@cc.kw>12</>时，<$cc.bd_b1><@cc.vup>+15</>",
    );
    let below = buff(
        "control_mp_cost&bd1[000]",
        "当自身心情处于<@cc.kw>12</>以下时，<$cc.bd_b1><@cc.vup>+15</>",
    );
    let threshold = 12 * 360_000;
    let high = resource_point_produce(&[above.clone(), below.clone()], &ctx, Some(threshold + 1));
    assert_eq!(high.get("bd_b1").copied(), Some(15), "心情高于 12 只命中「大于」分支");
    let low = resource_point_produce(&[above, below], &ctx, Some(threshold));
    assert_eq!(low.get("bd_b1").copied(), Some(15), "等于 12 命中「以下」分支");
    let none = resource_point_produce(
        &[buff(
            "control_costToBD[001]",
            "当自身心情大于<@cc.kw>12</>时，<$cc.bd_b1><@cc.vup>+15</>",
        )],
        &ctx,
        Some(threshold),
    );
    assert!(none.is_empty(), "心情未达标不产出");
}

/// 工程机器人受上限钳制；宿舍等级乘算；无条件产出跳过百分比加成。
#[test]
fn robot_cap_dorm_level_and_plain_tag_outputs() {
    let robot = buff(
        "manu_constrLv[000]",
        "基建内除活动室外每间设施每级提供<@cc.vup>1</>个工程机器人，上限<@cc.vup>64</>个",
    );
    let small = ResourcePointCtx { facility_level_sum: 10, ..Default::default() };
    let out = resource_point_produce(&[robot.clone()], &small, None);
    assert_eq!(out.get("bd_malist").copied(), Some(10));
    let big = ResourcePointCtx { facility_level_sum: 73, ..Default::default() };
    assert_eq!(resource_point_produce(&[robot], &big, None).get("bd_malist").copied(), Some(64));

    let level = buff(
        "dorm_rec_bd_dungeon[000]",
        "当前宿舍每级提供<@cc.vup>1</>层<$cc.bd_dungeon>",
    );
    let ctx = ResourcePointCtx { dorm_level_sum: 15, ..Default::default() };
    assert_eq!(resource_point_produce(&[level], &ctx, None).get("bd_dungeon").copied(), Some(15));

    let plain = buff("control_mp_cost&bd2[010]", "自身心情每小时消耗<@cc.vdown>+0.5</>，<$cc.bd_felyne><@cc.vup>+8</>");
    assert_eq!(resource_point_produce(&[plain], &ResourcePointCtx::default(), None).get("bd_felyne").copied(), Some(8));
}

/// 消费子句（每 N 点 X +Y%）与派系计数不产出。
#[test]
fn consumption_and_faction_counting_clauses_produce_nothing() {
    let ctx = ResourcePointCtx { dorm_occupants: 12, ..Default::default() };
    let consume = buff(
        "manu_prod_spd_bd[000]",
        "每<@cc.vup>1</>点<$cc.bd_ash>，制造站生产力<@cc.vup>+5%</>",
    );
    assert!(resource_point_produce(&[consume], &ctx, None).is_empty());
    let faction = buff(
        "control_mp_bd[000]",
        "控制中枢内每有<@cc.vup>1</>名<$cc.tag.mh>干员，<$cc.bd_ash><@cc.vup>+1</>",
    );
    assert!(resource_point_produce(&[faction], &ctx, None).is_empty());
    let recruit = buff(
        "control_mp_bd_up",
        "每个招募位（不含初始招募位），<$cc.bd_a2><@cc.vup>+1</>",
    );
    assert!(resource_point_produce(&[recruit], &ctx, None).is_empty());
}

/// 转化：每 5 点 bd_b1 → 1 点 bd_C（链式最多 4 轮）。
#[test]
fn transformations_convert_and_chain() {
    let rule = buff(
        "manu_bd_to_bd[000]",
        "每<@cc.vup>5</>点<$cc.bd_b1>转化为<@cc.vup>1</>点<$cc.bd_C>",
    );
    let mut pool: HashMap<String, i64> = HashMap::from([("bd_b1".to_string(), 12)]);
    apply_transformations(&mut pool, &[rule]);
    assert_eq!(pool.get("bd_b1").copied(), Some(2));
    assert_eq!(pool.get("bd_C").copied(), Some(2));

    // 链式：bd_C 再转 bd_D，一次调用套到稳定。
    let second = buff("chain", "每<@cc.vup>2</>点<$cc.bd_C>转化为<@cc.vup>1</>点<$cc.bd_D>");
    apply_transformations(&mut pool, &[second]);
    assert_eq!(pool.get("bd_C").copied(), Some(0));
    assert_eq!(pool.get("bd_D").copied(), Some(1));
}

/// 不满足条件的空技能表：池为空。
#[test]
fn empty_buffs_produce_an_empty_pool() {
    let out = resource_point_produce(&[], &ResourcePointCtx::default(), None);
    assert!(out.is_empty());
}
