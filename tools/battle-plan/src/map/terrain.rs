use crate::{rules::pollution::PollutionTile, stage::frames};
use anyhow::{Result, ensure};
use dtnext_data::{Package, Record};
use std::collections::BTreeSet;

mod parameters;
mod reed;
use parameters::Field;
pub(crate) use reed::Reed;

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Terrain {
    pub heal_ratio: f32,
    pub volcano: Option<Volcano>,
    pub infection: Option<Infection>,
    pub defense: i32,
    pub corrosion: bool,
    pub gazebo: Option<Gazebo>,
    pub reed: Option<Reed>,
    pub pollution: Option<PollutionTile>,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Gazebo {
    pub speed: f32,
    pub air_scale: f32,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Volcano {
    pub damage: i32,
    pub min: u32,
    pub max: u32,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Infection {
    pub damage: i32,
    pub duration: u32,
    pub attack: f32,
    pub speed: f32,
}

fn positive_integer(value: f32) -> Result<i32> {
    ensure!(
        value > 0. && value < i32::MAX as f32 && value.fract() == 0.,
        "invalid_terrain_integer"
    );
    Ok(value as i32)
}

fn duration(seconds: f32) -> Result<u32> {
    let ticks = frames(seconds)?;
    ensure!(ticks > 0, "invalid_terrain_duration");
    Ok(ticks)
}

pub(crate) fn load(
    key: &str,
    tile: Record<'_>,
    pkg: &Package,
    buf: &[u8],
    warnings: &mut BTreeSet<String>,
) -> Result<Option<Terrain>> {
    let has_parameters =
        tile.has("AdvancedBuildableMask") || tile.has("Blackboard") || tile.has("Effects");
    let reed = Reed::key(key);
    let pollution = matches!(
        key,
        "tile_toxic" | "tile_toxicroad" | "tile_toxicwall" | "tile_toxichill"
    );
    if !has_parameters && reed.is_none() && !pollution {
        return Ok(None);
    }
    let verified = verified_prefabs(pkg);
    if pollution || reed.is_some() {
        if !verified {
            let reason = if pollution {
                "unverified_pollution_initial_mode"
            } else {
                "unverified_reed_initial_mode"
            };
            warnings.insert(format!("terrain:{key}:{reason}"));
            return Ok(None);
        }
        let fields = if has_parameters {
            parameters::read(key, tile, pkg, buf, verified)
        } else {
            Some(Vec::new())
        };
        let mut terrain = Terrain::default();
        if let Some(key) = reed {
            terrain.reed = Some(Reed::read(key, fields.as_deref(), warnings));
        } else {
            // 四个 DynamicBuffTile 预制体的初始模式均为 0，模式 1 启用 buff_originum[tile]。
            let initial = match fields.as_deref() {
                Some([] | [("dynamic", Some(0.))]) => false,
                Some([("dynamic", Some(1.))]) => true,
                _ => {
                    warnings.insert(format!("terrain:{key}:unresolved_pollution_mode"));
                    return Ok(None);
                }
            };
            terrain.pollution = Some(PollutionTile {
                initial,
                mutable: true,
            });
        }
        return Ok(Some(terrain));
    }
    let mut warn = |detail: &str| {
        warnings.insert(format!("terrain:{key}:unresolved_parameters:{detail}"));
    };
    let Some(mut fields) = parameters::read(key, tile, pkg, buf, verified) else {
        warn("unreadable");
        return Ok(None);
    };
    if fields.is_empty() || verified && inert_on_plain_tile(pkg, key, &fields) {
        return Ok(None);
    }
    let mut extra = Vec::new();
    if verified {
        // 关卡脚本和地块组件可共用黑板。只拆出已核对的组合，外部脚本仍报告缺口。
        fields.retain(|&(name, value)| match (key, name, value) {
            ("tile_healing", "mode", Some(_))
            | ("tile_infection", "gems_type" | "cd_min" | "cd_max", Some(_)) => {
                extra.push(name);
                false
            }
            ("tile_infection", "interval", Some(1.)) => false,
            _ => true,
        });
    }
    let terrain = effect(key, &fields, verified)?;
    if terrain.is_none() {
        if key == "tile_infection"
            && matches!(
                fields.as_slice(),
                [("atk", Some(_)), ("damage", Some(_)), ("duration", Some(_))]
            )
        {
            extra.push("missing_attack_speed");
        } else {
            extra.extend(fields.iter().map(|&(name, _)| name));
        }
        extra.sort_unstable();
    }
    if !extra.is_empty() {
        warn(&extra.join(","));
    }
    Ok(terrain)
}

// 三版的 [uc]tiles 资源一致。新版本仍按已知地块读表，不沿用预制体别名或遗留参数判据。
fn verified_prefabs(pkg: &Package) -> bool {
    pkg.release.as_ref().is_some_and(|release| {
        release.client_version.as_deref() == Some("2.8.01")
            && matches!(
                release.res_version.as_deref(),
                Some(
                    "26-12-16-17-03-02-23582173"
                        | "26-12-17-13-47-37-69677923"
                        | "26-12-23-16-38-06-15908684"
                )
            )
    })
}

fn inert_on_plain_tile(pkg: &Package, key: &str, fields: &[Field<'_>]) -> bool {
    // 这些地块只有普通 Tile（围墙另有阻挡组件），不按 DynamicBuffTile 的黑板切换污染。
    if matches!(
        (key, fields),
        ("tile_floor" | "tile_road", [("dynamic", Some(1.))])
            | ("tile_fence_bound", [("dynamic", Some(0.))])
    ) {
        return true;
    }
    // 这四种基础地块不带光环或触发器。仅排除有对应专属地块的完整参数组合，
    // 不能仅凭 IsFunctional 排除雪崩、分支、活动模式等由外部逻辑读取的标记。
    matches!(
        key,
        "tile_road" | "tile_floor" | "tile_wall" | "tile_forbidden"
    ) && matches!(
        fields,
        [(
            "HP_RECOVERY_PER_SEC_BY_MAX_HP_RATIO" | "def" | "base_force_level",
            Some(_)
        )] | [
            ("cd_max", Some(_)),
            ("cd_min", Some(_)),
            ("damage", Some(_))
        ] | [
            ("atk", Some(_)),
            ("attack_speed", Some(_)),
            ("damage", Some(_)),
            ("duration", Some(_)),
        ]
    ) && pkg
        .record("stage_table", "TileInfo", key)
        .and_then(|row| row.bool("IsFunctional"))
        == Some(false)
}

fn effect(key: &str, fields: &[Field<'_>], verified: bool) -> Result<Option<Terrain>> {
    let mut terrain = Terrain::default();
    match (key, fields) {
        ("tile_healing", [("HP_RECOVERY_PER_SEC_BY_MAX_HP_RATIO", Some(ratio))]) if *ratio > 0. => {
            terrain.heal_ratio = *ratio;
        }
        ("tile_defup", [("def", Some(defense))]) => {
            terrain.defense = positive_integer(*defense)?;
        }
        ("tile_defbreak" | "tile_corrosion" | "tile_corrosion_2", [("def", Some(0.5))])
            if key != "tile_corrosion_2" || verified =>
        {
            terrain.corrosion = true;
        }
        ("tile_gazebo", [("atk_scale", Some(scale)), ("attack_speed", Some(speed))])
            if verified && *scale > 1. && *speed < 0. =>
        {
            terrain.gazebo = Some(Gazebo {
                speed: *speed,
                air_scale: *scale,
            });
        }
        (
            "tile_volcano",
            [
                ("cd_max", Some(max)),
                ("cd_min", Some(min)),
                ("damage", Some(damage)),
            ],
        ) => {
            ensure!(min <= max, "invalid_volcano_interval");
            terrain.volcano = Some(Volcano {
                damage: positive_integer(*damage)?,
                min: duration(*min)?,
                max: duration(*max)?,
            });
        }
        (
            "tile_infection",
            [
                ("atk", Some(attack)),
                ("attack_speed", Some(speed)),
                ("damage", Some(damage)),
                ("duration", Some(seconds)),
            ],
        ) if *attack > 0. && *speed > 0. => {
            terrain.infection = Some(Infection {
                damage: positive_integer(*damage)?,
                duration: duration(*seconds)?,
                attack: *attack,
                speed: *speed,
            });
        }
        _ => return Ok(None),
    }
    Ok(Some(terrain))
}
