use std::collections::BTreeMap;

use dtnext_data::{Package, Record};

use crate::RuleError;
use crate::grant::RewardBundle;

const ACTIVITY_TABLE: &str = "activity_table";
const ACTIVITY_CLASS: &str = "clz_Torappu_ActivityTable";

pub(super) struct Content<'a> {
    pub areas: BTreeMap<&'a str, Area<'a>>,
    pub points: BTreeMap<&'a str, &'a str>,
    pub cards: BTreeMap<&'a str, Card<'a>>,
    pub rings: BTreeMap<&'a str, Ring<'a>>,
    pub tasks: BTreeMap<&'a str, Task<'a>>,
    pub item_cards: BTreeMap<&'a str, ItemCard<'a>>,
    pub options: BTreeMap<&'a str, OptionInfo<'a>>,
    pub operas: BTreeMap<&'a str, Opera>,
    pub comments: BTreeMap<&'a str, Comment<'a>>,
    pub opera_daily_num: i64,
    pub opera_all_unlock_time: i64,
}

pub(super) struct Area<'a> {
    pub unlock: Unlock,
    pub stage: Option<&'a str>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Unlock {
    Stage,
    Task,
}

pub(super) struct Card<'a> {
    pub gain: Gain,
    pub params: Vec<&'a str>,
    pub rings: Vec<&'a str>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Gain {
    Stage,
    Task,
    Ring,
}

pub(super) struct Ring<'a> {
    pub card: &'a str,
    pub logic: Logic,
    pub tasks: Vec<&'a str>,
    pub reward: RewardBundle,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Logic {
    Linear,
    And,
    Or,
}

pub(super) struct Task<'a> {
    pub ring: &'a str,
    pub point: &'a str,
    pub kind: TaskKind<'a>,
}

pub(super) enum TaskKind<'a> {
    Avg { script: &'a str },
    Battle { stage: &'a str },
}

pub(super) struct ItemCard<'a> {
    pub script: &'a str,
}

pub(super) struct OptionInfo<'a> {
    pub script: &'a str,
    pub next_script: Option<&'a str>,
    pub leave: bool,
    pub need_comment_like: bool,
    pub require_card: Option<&'a str>,
}

pub(super) struct Opera {
    pub unlock_time: i64,
}

pub(super) struct Comment<'a> {
    pub opera: &'a str,
    pub card: &'a str,
}

pub(super) fn load(package: &Package) -> Result<Content<'_>, RuleError> {
    let detail = package
        .root_record(ACTIVITY_TABLE, ACTIVITY_CLASS)
        .and_then(|root| root.table("SiracusaData"))
        .ok_or_else(|| invalid_content("SiracusaData"))?;
    let constants = detail
        .table("ConstData")
        .ok_or_else(|| invalid_content("ConstData"))?;
    let avg = records(detail, "AvgTaskMap", |_, row| required(row, "TaskAvg"))?;
    let battle = records(detail, "BattleTaskMap", |_, row| required(row, "StageId"))?;
    let tasks = records(detail, "TaskInfoMap", |id, row| {
        let kind = match row.i64("TaskType")? {
            1 => TaskKind::Battle {
                stage: battle.get(id)?,
            },
            2 => TaskKind::Avg {
                script: avg.get(id)?,
            },
            _ => return None,
        };
        Some(Task {
            ring: required(row, "TaskRingId")?,
            point: required(row, "PlaceId")?,
            kind,
        })
    })?;
    let content = Content {
        areas: records(detail, "AreaDataMap", |_, row| {
            let unlock = match row.i64("UnlockType")? {
                1 => Unlock::Stage,
                2 => Unlock::Task,
                _ => return None,
            };
            Some(Area {
                unlock,
                stage: required(row, "UnlockStage"),
            })
        })?,
        points: records(detail, "PointDataMap", |_, row| required(row, "AreaId"))?,
        cards: records(detail, "CharCardMap", read_card)?,
        rings: records(detail, "TaskRingMap", |_, row| {
            let logic = match row.i64("LogicType")? {
                1 => Logic::Linear,
                2 => Logic::And,
                3 => Logic::Or,
                _ => return None,
            };
            let reward = RewardBundle::from_record(package, row.table("Item")?);
            (!reward.id.is_empty() && reward.count > 0).then_some(Ring {
                card: required(row, "CharCardId")?,
                logic,
                tasks: strings(row, "TaskIdList")?,
                reward,
            })
        })?,
        tasks,
        item_cards: records(detail, "ItemCardInfoMap", |_, row| {
            Some(ItemCard {
                script: required(row, "OptionScript")?,
            })
        })?,
        options: records(detail, "OptionInfoMap", |_, row| {
            Some(OptionInfo {
                script: required(row, "OptionScript")?,
                next_script: required(row, "OptionGoToScript"),
                leave: row.bool("IsLeaveOption").unwrap_or_default(),
                need_comment_like: row.bool("NeedCommentLike").unwrap_or_default(),
                require_card: required(row, "RequireCardId"),
            })
        })?,
        operas: records(detail, "OperaInfoMap", |_, row| {
            Some(Opera {
                unlock_time: row.i64("UnlockTime")?,
            })
        })?,
        comments: records(detail, "OperaCommentInfoMap", |_, row| {
            Some(Comment {
                opera: required(row, "ReferenceOperaId")?,
                card: required(row, "CommentCharId")?,
            })
        })?,
        opera_daily_num: constants
            .i64("OperaDailyNum")
            .ok_or_else(|| invalid_content("OperaDailyNum"))?,
        opera_all_unlock_time: constants
            .i64("OperaAllUnlockTime")
            .ok_or_else(|| invalid_content("OperaAllUnlockTime"))?,
    };
    validate_references(&content)?;
    Ok(content)
}

fn validate_references(content: &Content<'_>) -> Result<(), RuleError> {
    for (id, card) in &content.cards {
        if card.rings.is_empty()
            || card
                .rings
                .iter()
                .any(|ring| content.rings.get(ring).is_none_or(|ring| ring.card != *id))
        {
            return Err(invalid_content(id));
        }
        let known_requirement = match card.gain {
            Gain::Stage => !card.params.is_empty(),
            Gain::Task => {
                !card.params.is_empty()
                    && card
                        .params
                        .iter()
                        .all(|task| content.tasks.contains_key(task))
            }
            Gain::Ring => {
                !card.params.is_empty()
                    && card
                        .params
                        .iter()
                        .all(|ring| content.rings.contains_key(ring))
            }
        };
        if !known_requirement {
            return Err(invalid_content(id));
        }
    }
    for (id, ring) in &content.rings {
        if content
            .cards
            .get(ring.card)
            .is_none_or(|card| !card.rings.contains(id))
            || ring.tasks.is_empty()
            || ring
                .tasks
                .iter()
                .any(|task| content.tasks.get(task).is_none_or(|task| task.ring != *id))
        {
            return Err(invalid_content(id));
        }
    }
    for (id, task) in &content.tasks {
        if content
            .rings
            .get(task.ring)
            .is_none_or(|ring| !ring.tasks.contains(id))
            || !content.points.contains_key(task.point)
        {
            return Err(invalid_content(id));
        }
    }
    for (id, area) in &content.points {
        if !content.areas.contains_key(area) {
            return Err(invalid_content(id));
        }
    }
    for (id, comment) in &content.comments {
        if !content.cards.contains_key(comment.card) || !content.operas.contains_key(comment.opera)
        {
            return Err(invalid_content(id));
        }
    }
    Ok(())
}

fn read_card<'a>(id: &'a str, row: Record<'a>) -> Option<Card<'a>> {
    let (gain, params) = match row.i64("GainType").unwrap_or_default() {
        0 => {
            // 首发与 2.7.91 内容包都只提供解锁说明。关卡见 PRTS「叙拉古人」，
            // 人物事项按 2023 复刻实测流程，并与首发事项脚本交叉核对。
            let (gain, param) = match id {
                "char_card_Texas" => (Gain::Stage, "act21side_01"),
                "char_card_Lavinia" => (Gain::Stage, "act21side_03"),
                "char_card_Leontuzzo" => (Gain::Stage, "act21side_04"),
                "char_card_Lappland" => (Gain::Stage, "act21side_st02"),
                "char_card_Giovanna" => (Gain::Stage, "act21side_08"),
                "char_card_Agenir" => (Gain::Stage, "act21side_09"),
                "char_card_Sora" => (Gain::Ring, "taskRing_Texas_4"),
                "char_card_Demetri" => (Gain::Ring, "taskRing_Leontuzzo_2"),
                "char_card_Danbrown" => (Gain::Ring, "taskRing_Lappland_1"),
                "char_card_Ben" => (Gain::Ring, "taskRing_Agenir_1"),
                _ => return None,
            };
            (gain, vec![param])
        }
        1 => (Gain::Stage, strings(row, "GainParamList")?),
        2 => (Gain::Task, strings(row, "GainParamList")?),
        _ => return None,
    };
    Some(Card {
        gain,
        params,
        rings: strings(row, "TaskRingList")?,
    })
}

fn records<'a, T>(
    row: Record<'a>,
    field: &str,
    read: impl Fn(&'a str, Record<'a>) -> Option<T>,
) -> Result<BTreeMap<&'a str, T>, RuleError> {
    let list = row.list(field).ok_or_else(|| invalid_content(field))?;
    (0..list.len())
        .map(|index| {
            (|| {
                let entry = list.table(index)?;
                let key = required(entry, "Key")?;
                Some((key, read(key, entry.table("Value")?)?))
            })()
            .ok_or_else(|| invalid_content(field))
        })
        .collect()
}

fn strings<'a>(row: Record<'a>, field: &str) -> Option<Vec<&'a str>> {
    let Some(list) = row.list(field) else {
        return Some(Vec::new());
    };
    (0..list.len()).map(|index| list.str(index)).collect()
}

fn required<'a>(row: Record<'a>, field: &str) -> Option<&'a str> {
    row.str(field).filter(|value| !value.is_empty())
}

fn invalid_content(field: &str) -> RuleError {
    RuleError::internal(format!("invalid SiracusaMap content field: {field}"))
}
