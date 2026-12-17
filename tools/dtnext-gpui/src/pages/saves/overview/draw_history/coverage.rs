//! Read what each source actually knows. A timestamp gap is not evidence
//! that a pull took place or that a site's guarantee counter reset.
use super::{
    DrawBatch,
    import::{Import, time},
};

pub(super) fn label(ts: i64) -> String {
    time(ts).map_or_else(
        || "时间未知".into(),
        |t| t.format("%Y-%m-%d %H:%M").to_string(),
    )
}

pub(super) fn interval(a: i64, b: i64) -> String {
    if a == b {
        label(a)
    } else {
        format!("{} 至 {}", label(a), label(b))
    }
}

pub(super) fn extent(rows: &[DrawBatch]) -> String {
    let times = rows.iter().map(|r| r.ts).filter(|ts| time(*ts).is_some());
    match (times.clone().min(), times.max()) {
        (Some(a), Some(b)) => interval(a, b),
        _ => "暂无有效时间".into(),
    }
}

pub(super) fn details(rows: &[DrawBatch], file: Option<&Import>) -> Vec<String> {
    let mut lines = vec![];
    if let Some(src) = file {
        if let Some((a, b)) = src.coverage {
            lines.push(format!("文件声明范围：{}，未经平台验证。", interval(a, b)));
            for &(lo, hi) in &src.gaps {
                lines.push(format!("文件标明缺失：{}", interval(lo, hi)));
            }
        } else {
            lines.push("文件未提供覆盖边界，不能确认是否只有 90 天。".into());
        }
        if src.uncertain_order {
            lines.push("同秒出现多批，保留原行、不去重，不假定先后。".into());
        }
        lines.push("星级按 stars 1–6 或 rarity 0–5 读取；缺失星级不按低星计。".into());
    } else {
        lines.push(
            "只保留启用记录后的本机成功寻访。超过 2,000 抽或 240 KiB 会从最早整批移除。".into(),
        );
    }
    let mut days = rows
        .iter()
        .filter_map(|r| time(r.ts).map(|d| d.date_naive()))
        .collect::<Vec<_>>();
    let unknown = rows.len() - days.len();
    if unknown > 0 {
        lines.push(format!("{unknown} 批时间未知，仅在「全部可见」展示。"));
    }
    days.sort_unstable();
    days.dedup();
    let blank = days
        .windows(2)
        .filter_map(|pair| {
            let a = pair[0].succ_opt()?;
            let b = pair[1].pred_opt()?;
            (a <= b).then_some((a, b))
        })
        .collect::<Vec<_>>();
    if blank.is_empty() {
        lines.push("未见两个记录日之间的整日空白；不能据此确认记录完整。".into());
    } else {
        lines.push(format!(
            "{} 段没有记录的日期（所有卡池）。可能没抽，也可能漏记，仅列最近 12 段。",
            blank.len()
        ));
        for (a, b) in blank.iter().rev().take(12) {
            lines.push(if a == b {
                a.to_string()
            } else {
                format!("{a} 至 {b}")
            });
        }
    }
    lines.push(
        "边界之外及没有记录的时段均不补零。卡池归属、共享规则和首六星保障以对应服务的计数为准。"
            .into(),
    );
    lines
}

/// Newest batch first; reverse the results inside each batch. Search text
/// never enters this calculation, otherwise typing a name can invent a streak.
pub(super) fn estimate(rows: &[&DrawBatch], source: Option<&Import>, now: i64) -> String {
    let Some(first) = rows.first() else {
        return "范围内没有记录，无法估算保底进度。".into();
    };
    if first.pool_id.is_empty() || rows.iter().any(|r| r.pool_id.is_empty()) {
        return "缺少卡池编号，不能仅凭池名合并估算保底。".into();
    }
    if rows.iter().any(|r| r.pool_id != first.pool_id) {
        return "选择单一卡池可查看样本中连续未出六星的抽数，不跨池合并。".into();
    }
    if source.is_some_and(|s| !s.gaps.is_empty() || s.uncertain_order) {
        return "文件有声明缺口或同秒多批，不估算连续抽数。".into();
    }
    if rows
        .iter()
        .any(|r| time(r.ts).is_none() || r.ts > now || r.chars.is_empty())
        || rows.windows(2).any(|pair| pair[0].ts < pair[1].ts)
    {
        return "记录时间或批次异常，不能推算保底进度。".into();
    }
    let mut misses = 0;
    for item in rows.iter().flat_map(|r| r.chars.iter().rev()) {
        match item.stars {
            Some(6) => return format!("本池样本距最近六星 {misses} 抽 · 非实际保底，不跨池。"),
            Some(1..=5) => misses += 1,
            _ => return "有记录缺少有效星级，不能确定距最近六星的抽数。".into(),
        }
    }
    format!("本池可见 {misses} 抽未见六星 · 起点未知，不代表实际保底。")
}
