use super::{ClassSpecs, FieldSpec};
use crate::{fbo, tables};

/// 2.8.01 勋章表扩展后的字段布局。
const MEDAL_LAYOUT_OVERLAY: &[(&str, &[(&str, &str, usize)])] = &[
    (
        "clz_Torappu_MedalData",
        &[
            ("MedalList", "vec:clz_Torappu_MedalPerData", 4),
            (
                "MedalTypeData",
                "vec:dict__string__clz_Torappu_MedalTypeData",
                6,
            ),
            (
                "MedalLinkData",
                "vec:dict__string__clz_Torappu_MedalLinkData",
                8,
            ),
            (
                "MedalGroupTypeData",
                "vec:dict__int__clz_Torappu_MedalGroupTypeData",
                10,
            ),
            ("ConstData", "clz_Torappu_MedalConstData", 12),
        ],
    ),
    (
        "clz_Torappu_MedalTypeData",
        &[
            ("TypeId", "string", 4),
            ("SortId", "enum", 6),
            ("MedalName", "string", 8),
            ("SubTypeDatas", "vec:clz_Torappu_MedalSubTypeData", 10),
            ("GroupData", "vec:clz_Torappu_MedalGroupData", 12),
        ],
    ),
    (
        "clz_Torappu_MedalGroupData",
        &[
            ("GroupId", "string", 4),
            ("GroupName", "string", 6),
            ("GroupDesc", "string", 8),
            ("GroupType", "enum", 10),
            ("MedalId", "vec:string", 12),
            ("SortId", "enum", 14),
            ("GroupBackColor", "string", 16),
            ("GroupGetTime", "long", 18),
            ("SharedExpireTimes", "vec:clz_Torappu_MedalExpireTime", 20),
            ("LinkedActIds", "vec:string", 22),
        ],
    ),
    (
        "clz_Torappu_MedalPerData",
        &[
            ("MedalId", "string", 4),
            ("MedalName", "string", 6),
            ("MedalType", "string", 8),
            ("MedalSubType", "string", 10),
            ("LinkId", "string", 12),
            ("SlotId", "enum", 14),
            ("PreMedalIdList", "vec:string", 16),
            ("Rarity", "enum", 18),
            ("Template", "string", 20),
            ("UnlockParam", "vec:string", 22),
            ("GetMethod", "string", 24),
            ("Description", "string", 26),
            ("AdvancedMedal", "string", 28),
            ("OriginMedal", "string", 30),
            ("DisplayTime", "long", 32),
            ("ExpireTimes", "vec:clz_Torappu_MedalExpireTime", 34),
            (
                "MedalRewardGroup",
                "vec:clz_Torappu_MedalRewardGroupData",
                36,
            ),
            ("IsHidden", "bool", 38),
        ],
    ),
    (
        "clz_Torappu_MedalSubTypeData",
        &[
            ("MedalSubType", "string", 4),
            ("SortId", "int", 6),
            ("MedalSubTypeName", "string", 8),
            ("MedalParentType", "string", 10),
            ("MedalIds", "vec:string", 12),
        ],
    ),
    (
        "clz_Torappu_MedalLinkData",
        &[("LinkId", "string", 4), ("MedalIds", "vec:string", 6)],
    ),
    (
        "clz_Torappu_MedalGroupTypeData",
        &[
            ("GroupType", "enum", 4),
            ("GroupTypeName", "string", 6),
            ("SortId", "int", 8),
        ],
    ),
    (
        "clz_Torappu_MedalConstData",
        &[("MedalRemakeCountDownTime", "int", 4)],
    ),
    (
        "dict__string__clz_Torappu_MedalLinkData",
        &[
            ("Key", "string", 4),
            ("Value", "clz_Torappu_MedalLinkData", 6),
        ],
    ),
    (
        "dict__int__clz_Torappu_MedalGroupTypeData",
        &[
            ("Key", "int", 4),
            ("Value", "clz_Torappu_MedalGroupTypeData", 6),
        ],
    ),
    (
        "dict__string__clz_Torappu_MedalTypeData",
        &[
            ("Key", "string", 4),
            ("Value", "clz_Torappu_MedalTypeData", 6),
        ],
    ),
];

const GAME_DATA_CONSTS_OLD_TAIL: &[(&str, &str)] = &[
    ("DefaultMinMultipleBattleTimes", "enum"),
    ("DefaultMaxMultipleBattleTimes", "enum"),
    ("MultipleActionOpen", "bool"),
    ("SubProfessionDamageTypePairs", "vec:dict__string__enum"),
    ("ClassicProtectChar", "vec:string"),
    ("FeverGameData", "clz_Torappu_GameDataConsts_FeverGameData"),
    ("BirthdaySettingDesc", "string"),
    ("BirthdaySettingConfirmDesc", "string"),
    ("BirthdaySettingLeapConfirmDesc", "string"),
    ("LeapBirthdayRewardMonth", "enum"),
    ("LeapBirthdayRewardDay", "enum"),
    ("BirthdaySettingShowStageId", "string"),
    ("IsBirthdayFuncEnabled", "bool"),
    ("IsSoCharEnabled", "bool"),
    (
        "AvgReaderModeDefaultSetting",
        "clz_Torappu_GameDataConsts_AVGReaderModeDefaultSetting",
    ),
    ("FriendAddUidLimit", "int"),
    ("FriendUrlFormat", "string"),
];

/// 已发行的国服 2.8.01 表在抽卡日志通道和连战字段之间插入一个字符串，
/// 但旧版内容包的 schema 可能未更新。运行期读取和生成索引必须用同一布局判定。
fn game_data_consts_channel_layout<'a>(
    bytes: &[u8],
    fields: impl Iterator<Item = (&'a str, &'a str, usize)> + Clone,
) -> Option<(usize, Option<std::ops::RangeInclusive<usize>>)> {
    let insertion = 224;
    let tail = insertion..=insertion + (GAME_DATA_CONSTS_OLD_TAIL.len() - 1) * 2;
    if !fields
        .clone()
        .any(|field| field == ("GachaLogBusType", "string", insertion - 2))
        || fields
            .clone()
            .filter(|field| (insertion..=*tail.end() + 2).contains(&field.2))
            .count()
            != GAME_DATA_CONSTS_OLD_TAIL.len()
    {
        return None;
    }
    // Some complete native layouts already have the two-byte gap, but omit its string name.
    let matches_tail = |shift: usize| {
        GAME_DATA_CONSTS_OLD_TAIL
            .iter()
            .enumerate()
            .all(|(i, &(name, ty))| {
                fields
                    .clone()
                    .any(|field| field == (name, ty, insertion + 2 * i + shift))
            })
    };
    let shift_tail = if matches_tail(0) {
        true
    } else if matches_tail(2) {
        false
    } else {
        return None;
    };

    let root = fbo::root_table(bytes)?;
    if fbo::vtable(bytes, root)?.len() != 264 {
        return None;
    }
    let string = |slot| fbo::string_bytes(bytes, fbo::field_pos(bytes, root, slot)?);
    if string(insertion - 2)? != b"ak_gacha_log" || string(insertion)? != b"communication_channel" {
        return None;
    }

    // 逐字段检查已核对尾段的编码。bool 的零值可按 FlatBuffers 规则省略；
    // 不通过则保留原布局/失败关闭，而非猜测一个可用的连战区间。
    for (i, &(_, ty)) in GAME_DATA_CONSTS_OLD_TAIL.iter().enumerate() {
        let pos = fbo::field_pos(bytes, root, insertion + 2 * (i + 1));
        if ty == "bool" {
            if pos.is_some_and(|pos| !matches!(bytes.get(pos), Some(0 | 1))) {
                return None;
            }
            continue;
        }
        let pos = pos?;
        match ty {
            "enum" | "int" => {
                fbo::read_int(bytes, pos, 4)?;
            }
            "string" => {
                std::str::from_utf8(fbo::string_bytes(bytes, pos)?).ok()?;
            }
            ty if ty.starts_with("vec:") => {
                let (count, start) = fbo::read_vec(bytes, pos)?;
                bytes.get(start..start.checked_add(count.checked_mul(4)?)?)?;
            }
            _ => {
                fbo::vtable(bytes, fbo::read_table(bytes, pos)?)?;
            }
        }
    }
    Some((insertion, shift_tail.then_some(tail)))
}

/// 编制索引与加载已发行包必须在解析字段前采用相同的布局。
pub fn resolve_table_layout(name: &str, bytes: &[u8], classes: &mut ClassSpecs) {
    let Some(root) = tables::root_class(name) else {
        return;
    };
    let Some(fields) = classes.get_mut(root) else {
        return;
    };
    match name {
        tables::GAME_DATA_TABLE => {
            let Some((slot, shift)) = game_data_consts_channel_layout(
                bytes,
                fields
                    .iter()
                    .map(|field| (field.name.as_str(), field.ty.as_str(), field.slot)),
            ) else {
                return;
            };
            for field in fields.iter_mut() {
                if shift
                    .as_ref()
                    .is_some_and(|tail| tail.contains(&field.slot))
                {
                    field.slot += 2;
                }
            }
            fields.push(FieldSpec {
                name: "CommunicationChannelBusType".into(),
                ty: "string".into(),
                slot,
            });
            fields.sort_by_key(|field| field.slot);
        }
        // 早期 V080 包可能仍用 V079 的嵌套布局。两者共用 MedalList 索引，须从根表识别。
        tables::MEDAL_TABLE
            if fields.iter().any(|f| f.name == "MedalTypeData")
                && !fields.iter().any(|f| f.name == "MedalLinkData")
                && has_medal_groups(bytes) =>
        {
            for &(name, entries) in MEDAL_LAYOUT_OVERLAY {
                let fields = entries
                    .iter()
                    .map(|&(name, ty, slot)| FieldSpec {
                        name: name.into(),
                        ty: ty.into(),
                        slot,
                    })
                    .collect();
                classes.insert(name.into(), fields);
            }
        }
        _ => {}
    }
}

fn has_medal_groups(bytes: &[u8]) -> bool {
    let Some(root) = fbo::root_table(bytes) else {
        return false;
    };
    let field = |slot| fbo::field_pos(bytes, root, slot);
    [8, 10, 12].into_iter().all(|slot| field(slot).is_some())
        && field(6)
            .and_then(|pos| fbo::read_table(bytes, pos))
            .and_then(|pos| fbo::vector_layout(bytes, pos, 4))
            .is_some()
}
