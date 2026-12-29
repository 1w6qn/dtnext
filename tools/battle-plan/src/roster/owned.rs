use super::*;

pub(super) fn favor_points(ch: &Value) -> Result<Option<u32>> {
    ch.get("favorPoint")
        .filter(|v| !v.is_null())
        .map(|v| {
            let points = v
                .as_f64()
                .filter(|n| n.is_finite() && *n >= 0. && *n <= f64::from(u32::MAX))
                .context("信赖点数不可用")?;
            Ok(points.floor() as u32)
        })
        .transpose()
}

pub(crate) struct OwnedOperator<'a> {
    pub instance: &'a str,
    pub character: &'a Value,
    pub profile: ProfileRef<'a>,
    pub favor_points: Option<u32>,
}

impl OwnedOperator<'_> {
    pub fn module(&self) -> Result<Option<Module>> {
        let profile = self.profile.data;
        let Some(id) = profile.get("currentEquip").and_then(Value::as_str).filter(|id| !id.is_empty()) else {
            return Ok(None);
        };
        let equip = profile.get("equip").and_then(|entries| entries.get(id))
            .with_context(|| format!("已选模组 {id} 不在该职业的模组列表中"))?;
        if equip["hide"] == true || equip["hide"] == 1 {
            return Ok(None);
        }
        ensure!(equip["locked"] != true && equip["locked"] != 1, "模组尚未解锁：{id}");
        let level = equip["level"].as_u64().filter(|n| (1..=3).contains(n))
            .with_context(|| format!("已选模组 {id} 缺少有效等级，请刷新存档"))?;
        Ok(Some(Module { id: id.into(), level: level as u8 }))
    }
}

pub(crate) fn owned_operators<'a>(
    pkg: &Package,
    snapshot: &'a Value,
) -> Result<BTreeMap<String, OwnedOperator<'a>>> {
    let troop = snapshot.get("troop").or_else(|| snapshot.pointer("/user/troop"))
        .context("需要 operators 列表或脱敏的 troop.chars 快照")?;
    let chars = troop["chars"].as_object().context("缺少 troop.chars")?;
    let mut entries = BTreeMap::new();
    let mut points = BTreeMap::new();
    for (instance, ch) in chars {
        let profile = ProfileRef::active(ch.as_object().context("干员数据无效")?)
            .with_context(|| format!("干员实例 {instance} 缺少 charId 或当前职业数据"))?;
        let id = profile.id().to_owned();
        let base = profile.base_id;
        ensure!(character::base_char_id(&id) == base, "干员 {base} 的当前职业 {id} 不匹配");
        ensure!(points.insert(base, favor_points(ch)?).is_none(), "干员实例不唯一：{base}");
        let owned = OwnedOperator { instance, character: ch, profile, favor_points: None };
        ensure!(entries.insert(id, owned).is_none(), "干员职业重复");
    }
    let saved = |id: &str| -> Result<Option<u32>> {
        Ok(points.get(id).copied().flatten().max(favor_points(&troop["charGroup"][id])?))
    };
    for owned in entries.values_mut() {
        let base = owned.profile.base_id;
        owned.favor_points = if let Some(members) = family(pkg, base) {
            members.iter().try_fold(None, |best: Option<u32>, id| {
                saved(id).map(|points| best.max(points))
            })?
        } else {
            saved(base)?
        };
    }
    Ok(entries)
}

impl Roster {
    pub fn read(pkg: &Package, path: Option<&Path>) -> Result<Self> {
        let Some(p) = path else {
            return Ok(Self::MaxBase);
        };
        let bytes = read_file(p, 20 * 1024 * 1024)?;
        let v: Value =
            dtnext_json::from_slice(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes))?;
        let mut selected = Vec::new();
        if let Some(ops) = v.get("operators") {
            selected =
                serde_json::from_value(ops.clone()).context("operators: 需要 id、phase、level")?;
        } else {
            for (id, owned) in owned_operators(pkg, &v)? {
                let ch = owned.character;
                let phase = ch["evolvePhase"]
                    .as_u64()
                    .context("缺少 evolvePhase")?
                    .try_into()?;
                let level = ch["level"].as_u64().context("缺少 level")?.try_into()?;
                let mut skill_level = ch
                    .get("mainSkillLvl")
                    .filter(|v| !v.is_null())
                    .map(|v| {
                        v.as_u64()
                            .filter(|rank| *rank <= 7)
                            .context("mainSkillLvl 必须为 0–7")
                    })
                    .transpose()?
                    .map(|v| v as u8);
                let index = owned.profile.data
                    .get("defaultSkillIndex")
                    .filter(|v| !v.is_null())
                    .map(|v| {
                        v.as_i64()
                            .filter(|i| (-1..=2).contains(i))
                            .context("defaultSkillIndex 必须为 -1 到 2")
                    })
                    .transpose()?
                    .unwrap_or(0);
                let mut skill = None;
                if index < 0 || owned.profile.skills().is_some_and(|slots| slots.is_empty()) {
                    skill_level = None;
                } else if skill_level.is_some_and(|l| l > 0) {
                    skill = Some((index + 1) as u8);
                    if let Some(slots) = owned.profile.skills() {
                        let slot = slots
                            .get(index as usize)
                            .context("所选技能索引不在实际技能列表中")?;
                        if matches!(slot.get("unlock"),Some(v) if v.as_bool()==Some(false)||v.as_i64()==Some(0))
                        {
                            skill = None;
                            skill_level = None;
                        } else if let Some(m) = slot.get("specializeLevel").filter(|v| !v.is_null())
                        {
                            let mastery = m
                                .as_u64()
                                .filter(|rank| *rank <= 3)
                                .context("specializeLevel 必须为 0–3")?
                                as u8;
                            ensure!(
                                mastery == 0 || skill_level == Some(7),
                                "未达到 7 级的技能不能专精"
                            );
                            skill_level = skill_level.map(|l| l + mastery);
                        }
                    }
                }
                let potential_rank = ch
                    .get("potentialRank")
                    .filter(|v| !v.is_null())
                    .map(|v| {
                        v.as_u64()
                            .filter(|n| *n <= 5)
                            .map(|n| n as u8)
                            .context("potentialRank 必须为 0–5")
                    })
                    .transpose()?;
                selected.push(Member {
                    id,
                    phase,
                    level,
                    skill_level,
                    skill,
                    potential_rank,
                    module: owned.module()?,
                    favor_points: owned.favor_points,
                });
            }
        }
        ensure!(
            !selected.is_empty() && selected.len() <= 2048,
            "编队为空或过大"
        );
        selected.sort_by(|a, b| a.id.cmp(&b.id));
        ensure!(
            selected.windows(2).all(|v| v[0].id != v[1].id),
            "重复干员 ID"
        );
        Ok(Self::Selected(selected))
    }
}
