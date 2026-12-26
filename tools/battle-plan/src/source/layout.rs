use super::{LevelBlob, record};
use anyhow::{Context, Result, ensure};
use dtnext_data::{Package, Record, fbo};
use std::collections::BTreeMap;

const ACTION: &str = "clz_Torappu_LevelData_WaveData_FragmentData_ActionData";

#[derive(Debug, Copy, Clone)]
pub(crate) struct ActionLayout {
    route: usize,
    extra: Option<usize>,
    flags: SpawnLayout,
}

#[derive(Debug, Copy, Clone)]
struct SpawnLayout {
    hidden: usize,
    group: usize,
    pack: usize,
    dont_block: usize,
    weight: usize,
    unharmful: usize,
    block: usize,
    not_count: Option<usize>,
}

pub(crate) struct ActionFlags<'a> {
    pub hidden: Option<&'a str>,
    pub group: Option<&'a str>,
    pub pack: Option<&'a str>,
    pub random: bool,
    pub gate: bool,
    pub unharmful: bool,
    pub nonstandard: bool,
    pub block: bool,
}

impl SpawnLayout {
    fn read<'a>(self, buf: &'a [u8], a: Record<'_>) -> Result<ActionFlags<'a>> {
        let field = |k| fbo::field_pos(buf, a.pos(), k);
        let word = |k| -> Result<Option<&'a str>> {
            field(k)
                .map(|p| -> Result<&'a str> {
                    ensure!(p % 4 == 0, "unaligned_action_group");
                    let raw = fbo::string_bytes(buf, p).context("invalid_action_group")?;
                    ensure!(raw.len() <= 4096 && !raw.contains(&0), "invalid_action_tag");
                    Ok(std::str::from_utf8(raw)?)
                })
                .transpose()
                .map(|s| s.filter(|v| !v.is_empty()))
        };
        let flag = |k| -> Result<bool> {
            let v = field(k).map_or(0, |p| buf[p]);
            ensure!(v <= 1, "invalid_action_flag");
            Ok(v == 1)
        };
        let hidden = word(self.hidden)?;
        let group = word(self.group)?;
        let pack = word(self.pack)?;
        let random = group.is_some() || pack.is_some();
        let gate = !flag(self.dont_block)?;
        let unharmful = flag(self.unharmful)?;
        let nonstandard = match self.not_count {
            Some(k) => flag(k)?,
            None => false,
        };
        let block = flag(self.block)?;
        Ok(ActionFlags {
            hidden,
            group,
            pack,
            random,
            gate,
            nonstandard,
            unharmful,
            block,
        })
    }
}

impl ActionLayout {
    pub fn flags<'a>(self, buf: &'a [u8], a: Record<'_>) -> Result<ActionFlags<'a>> {
        self.flags.read(buf, a)
    }
    pub fn weight(self, buf: &[u8], a: Record<'_>) -> Result<i64> {
        let Some(offset) = fbo::field_pos(buf, a.pos(), self.flags.weight) else {
            return Ok(0);
        };
        fbo::read_int(buf, offset, 4)
            .filter(|n| *n >= 0)
            .context("invalid_choice_weight")
    }
    pub fn route(self, buf: &[u8], a: Record<'_>) -> Result<(usize, bool)> {
        let index = fbo::field_pos(buf, a.pos(), self.route)
            .map(|p| {
                fbo::read_int(buf, p, 4)
                    .and_then(|x| usize::try_from(x).ok())
                    .context("路径索引不是非负整数")
            })
            .transpose()?
            .unwrap_or_default();
        let ext = self
            .extra
            .and_then(|k| fbo::field_pos(buf, a.pos(), k))
            .map(|p| buf.get(p).copied().context("路径类型字段截断"))
            .transpose()?
            .unwrap_or_default();
        ensure!(ext <= 1, "路径类型字段不是布尔值");
        Ok((index, ext == 1))
    }
}

fn candidates(pkg: &Package) -> Result<[ActionLayout; 2]> {
    let c = pkg.class(ACTION).context("缺少波次 schema")?;
    let slot = |name| {
        c.field(name)
            .map(|x| x.slot)
            .context("missing_action_field")
    };
    let route = slot("RouteIndex")?;
    let extra = c.field("UseExtraRoute").map(|v| v.slot);
    // UseExtraRoute 和 NotCountInTotal 可能只在内存声明中存在。
    // 前者省略会使后续字段整体前移一个槽，需用整批资源验证两种布局。
    let offset = usize::from(extra.is_some()) * 2;
    ensure!(
        extra.is_none_or(|n| n + offset == route),
        "unsupported_action_layout"
    );
    let candidate = |compact: bool| -> Result<ActionLayout> {
        let field = |name| {
            slot(name)?
                .checked_sub(if compact { offset } else { 0 })
                .context("bad_action_offset")
        };
        Ok(ActionLayout {
            route: field("RouteIndex")?,
            extra: if compact { None } else { extra },
            flags: SpawnLayout {
                hidden: field("HiddenGroup")?,
                group: field("RandomSpawnGroupKey")?,
                pack: field("RandomSpawnGroupPackKey")?,
                dont_block: field("DontBlockWave")?,
                weight: field("Weight")?,
                unharmful: field("IsUnharmfulAndAlwaysCountAsKilled")?,
                block: field("BlockFragment")?,
                not_count: if compact {
                    None
                } else {
                    c.field("NotCountInTotal").map(|k| k.slot)
                },
            },
        })
    };
    Ok([candidate(false)?, candidate(true)?])
}

impl ActionLayout {
    fn valid_flags<'a>(
        self,
        data: &'a [u8],
        action: Record<'_>,
        capacity: [usize; 2],
    ) -> Option<ActionFlags<'a>> {
        if fbo::field_pos(data, action.pos(), self.route).is_some_and(|p| p % 4 != 0) {
            return None;
        }
        let (index, extra) = self.route(data, action).ok()?;
        if index >= capacity[extra as usize] {
            return None;
        }
        self.flags(data, action).ok()
    }
}

pub(super) fn detect(
    pkg: &Package,
    levels: &BTreeMap<String, LevelBlob>,
) -> Result<(ActionLayout, String)> {
    let layouts = candidates(pkg)?;
    let extra = layouts[0].extra;
    let mut votes = [0u64; 2];
    let mut tags = [0usize; 2];
    for level in levels.values() {
        let data = level.data();
        let Some(row) = record(pkg, data) else {
            continue;
        };
        let cap = [
            row.list("Routes").map_or(0, |v| v.len()),
            row.list("ExtraRoutes").map_or(0, |v| v.len()),
        ];
        for a in row
            .records("Waves")
            .flat_map(|w| w.records("Fragments"))
            .flat_map(|f| f.records("Actions"))
        {
            if a.i64("ActionType").unwrap_or_default() != 0 {
                continue;
            }
            let mut valid = [false; 2];
            for (i, layout) in layouts.iter().enumerate() {
                if let Some(flags) = layout.valid_flags(data, a, cap) {
                    valid[i] = true;
                    tags[i] += usize::from(flags.hidden.is_some())
                }
            }
            match valid {
                [true, false] => votes[0] += 1,
                [false, true] => votes[1] += 1,
                _ => {}
            }
        }
    }
    ensure!(
        votes[0] == 0 || votes[1] == 0,
        "资源包中的波次二进制布局不一致: {votes:?}"
    );
    ensure!(extra.is_none() || votes != [0; 2], "无法区分关卡动作布局");
    let i = usize::from(extra.is_none() || votes[1] != 0);
    let layout = layouts[i];
    let name = if i == 0 {
        "declared"
    } else {
        "serialized-only"
    };
    Ok((
        layout,
        format!(
            "{name} ({} unambiguous actions); hidden slot {} ({} UTF-8 group tags)",
            votes[i], layout.flags.hidden, tags[i]
        ),
    ))
}
