//! 基建资源点生产端（B 第十三切片）：产出分支、转化、池汇总。
//!
//! 真实存档或内容包缺失时跳过（与其它 rules 测试一致）。
use std::collections::{BTreeMap, HashMap};

use dtnext_data::Package;
use dtnext_rules::{
    apply_resource_point_projection, apply_transformations, resource_point_produce,
    resource_pool_from_state, stationed_chars, ActiveBuff, ResourcePointCtx,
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
        ..Default::default()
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
fn consumption_and_uncounted_faction_clauses_produce_nothing() {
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

/// 真实存档：房间投影 0 写入（slot_25 已是 {bd_malist:64}，其余空）。
#[test]
fn room_projection_matches_the_official_save() {
    let Some(package) = open_pkg() else {
        eprintln!("skip: content package not built");
        return;
    };
    let Some(mut state) = real_state() else {
        eprintln!("skip: real save not found");
        return;
    };
    let changed = apply_resource_point_projection(&mut state, Some(&package)).expect("project");
    assert_eq!(changed, 0, "官方值已一致，不应写盘");
    assert_eq!(
        state.get_i64(&["building", "rooms", "MANUFACTURE", "slot_25", "buff", "point", "bd_malist"]),
        Some(64)
    );
    // 非产出的房间保持空对象。
    assert_eq!(
        state.object_keys(&["building", "rooms", "MANUFACTURE", "slot_15", "buff", "point"]),
        Some(Vec::new())
    );
}

/// 把 ml 从 slot_25 挪走后，投影归零；放回后恢复 64（换班会触发）。
#[test]
fn room_projection_follows_the_stationed_robot_holder() {
    let Some(package) = open_pkg() else {
        eprintln!("skip: content package not built");
        return;
    };
    let Some(mut state) = real_state() else {
        eprintln!("skip: real save not found");
        return;
    };
    // 移出 char_4054_malist（inst 198）。
    state
        .set_value(
            &["building", "roomSlots", "slot_25", "charInstIds"],
            serde_json::json!([249, 295, -1]),
        )
        .expect("set members");
    let changed = apply_resource_point_projection(&mut state, Some(&package)).expect("project");
    assert_eq!(changed, 1, "唯一的一条 point 被归零");
    assert_eq!(
        state.get_i64(&["building", "rooms", "MANUFACTURE", "slot_25", "buff", "point", "bd_malist"]),
        Some(0)
    );
    // 放回后恢复到 64。
    state
        .set_value(
            &["building", "roomSlots", "slot_25", "charInstIds"],
            serde_json::json!([249, 198, 295]),
        )
        .expect("set members");
    let changed = apply_resource_point_projection(&mut state, Some(&package)).expect("project");
    assert_eq!(changed, 1);
    assert_eq!(
        state.get_i64(&["building", "rooms", "MANUFACTURE", "slot_25", "buff", "point", "bd_malist"]),
        Some(64)
    );
}

/// 没有内容包或 slot 无 buff 对象时不写（不凭空创建房间 buff）。
#[test]
fn room_projection_without_package_or_buff_writes_nothing() {
    let Some(package) = open_pkg() else {
        eprintln!("skip: content package not built");
        return;
    };
    let Some(mut state) = real_state() else {
        eprintln!("skip: real save not found");
        return;
    };
    assert_eq!(apply_resource_point_projection(&mut state, None).expect("none"), 0);
    // TRAINING slot_13 的 buff 没有 point 字段；但 malist 在不同房间，投影不创建。
    let _ = &package;
    let before = state.object_keys(&["building", "rooms", "TRAINING", "slot_13", "buff"]);
    assert!(before.is_some());
    assert!(state
        .object_keys(&["building", "rooms", "TRAINING", "slot_13", "buff", "point"])
        .map_or(true, |keys| keys.is_empty()));
}

/// 中枢派系计数：人数 × 每名数值 / 步长，且没有派系命中时不产出。
#[test]
fn central_hall_faction_count_multiplies_the_tag_value() {
    let mh = "进驻控制中枢时，控制中枢内每有1名<$cc.tag.mh><@cc.kw>怪物猎人小队</></>干员，则<$cc.bd_felyne><@cc.rem>木天蓼</></><@cc.vup>+2</>";
    let mh_buff = buff("control_mp_bd2[000]", mh);
    let mut ctx = ResourcePointCtx::default();
    assert!(
        resource_point_produce(std::slice::from_ref(&mh_buff), &ctx, None).is_empty(),
        "没有派系命中时不产出"
    );
    ctx.control_factions.insert("cc.tag.mh".to_string(), 3);
    let out = resource_point_produce(std::slice::from_ref(&mh_buff), &ctx, None);
    assert_eq!(out.get("bd_felyne").copied(), Some(6), "3 名 × 2");

    // 步长「每有 N 名」：3 名 / 2 = 1 组，按 1 组 × 2 点产出。
    let stepped = buff(
        "control_mp_bd2_step",
        "控制中枢内每有2名<$cc.tag.mh>怪物猎人小队</>干员，则<$cc.bd_felyne><@cc.vup>+2</>",
    );
    let out = resource_point_produce(&[stepped], &ctx, None);
    assert_eq!(out.get("bd_felyne").copied(), Some(2), "floor(3/2) 组 × 2");
}

/// 真实存档：灰烬（P2，技能激活）+ 战车（P1，技能未激活但占派系人数）→ 情报储备 2 点，
/// 并投影到控制中枢房间的 buff.point；撤下灰烬后归零。
#[test]
fn real_save_central_hall_counts_r6_members() {
    let Some(package) = open_pkg() else {
        eprintln!("skip: content package not built");
        return;
    };
    let Some(mut state) = real_state() else {
        eprintln!("skip: real save not found");
        return;
    };
    let baseline = resource_pool_from_state(&mut state, &package);
    assert_eq!(baseline.get("bd_ash").copied(), None, "真实存档中枢无 R6 干员");

    state
        .set_value(
            &["building", "roomSlots", "slot_34", "charInstIds"],
            serde_json::json!([134, 132, 170, 307, 190]),
        )
        .expect("station ash and tachak");
    let pool = resource_pool_from_state(&mut state, &package);
    assert_eq!(
        pool.get("bd_ash").copied(),
        Some(2),
        "灰烬+战车两名彩虹小队 → 情报储备 2"
    );
    let changed = apply_resource_point_projection(&mut state, Some(&package)).expect("project");
    assert_eq!(changed, 1, "中枢房间的 point 新增一条");
    assert_eq!(
        state.get_i64(&["building", "rooms", "CONTROL", "slot_34", "buff", "point", "bd_ash"]),
        Some(2)
    );

    // 只留战车：技能未激活（P1），没有产出。
    state
        .set_value(
            &["building", "roomSlots", "slot_34", "charInstIds"],
            serde_json::json!([132, 170, 307, 190, 128]),
        )
        .expect("remove ash");
    let pool = resource_pool_from_state(&mut state, &package);
    assert_eq!(pool.get("bd_ash").copied(), None, "战车 P1 的技能不激活");
}

/// 真实存档：火龙S黑角（L1P0 即生效）进驻中枢 → 怪物猎人小队 1 名 → 木天蓼 2 点。
#[test]
fn real_save_central_hall_counts_monster_hunter_members() {
    let Some(package) = open_pkg() else {
        eprintln!("skip: content package not built");
        return;
    };
    let Some(mut state) = real_state() else {
        eprintln!("skip: real save not found");
        return;
    };
    let baseline = resource_pool_from_state(&mut state, &package);
    assert_eq!(baseline.get("bd_felyne").copied(), None);
    state
        .set_value(
            &["building", "roomSlots", "slot_34", "charInstIds"],
            serde_json::json!([225, 170, 307, 190, 128]),
        )
        .expect("station noirc2");
    let pool = resource_pool_from_state(&mut state, &package);
    assert_eq!(
        pool.get("bd_felyne").copied(),
        Some(2),
        "1 名怪物猎人小队 × 2 点"
    );
}
