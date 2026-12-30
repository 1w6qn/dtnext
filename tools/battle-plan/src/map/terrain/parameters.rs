use dtnext_data::{Package, Record, fbo};

// 字符串型参数也要保留名称，但不能按缺省数字 0 参与属性计算。
pub(super) type Field<'a> = (&'a str, Option<f32>);

pub(super) fn read<'a>(
    key: &str,
    tile: Record<'_>,
    pkg: &'a Package,
    buf: &'a [u8],
    verified: bool,
) -> Option<Vec<Field<'a>>> {
    // 已核实的 PC 资源不序列化 AdvancedBuildableMask，Blackboard 和 Effects 各前移一槽。
    // 若多个候选槽同时存在，则不能凭偏移值判断其中是否混有部署掩码。
    if tile.has("Effects") {
        return None;
    }
    let board = tile.class().field("Blackboard")?;
    if board.ty != "vec:clz_Torappu_Blackboard_DataPair" {
        return None;
    }
    let (slot, class, visual) = match (tile.has("AdvancedBuildableMask"), tile.has("Blackboard")) {
        (true, false) => {
            let mask = tile.class().field("AdvancedBuildableMask")?;
            if mask.ty != "enum" || mask.slot.checked_add(2)? != board.slot {
                return None;
            }
            (mask.slot, board, false)
        }
        (false, true) if verified => {
            let effects = tile.class().field("Effects")?;
            if effects.ty != "vec:clz_Torappu_MapEffectData"
                || board.slot.checked_add(2)? != effects.slot
            {
                return None;
            }
            (board.slot, effects, true)
        }
        (false, true) => (board.slot, board, false),
        _ => return None,
    };
    let class = pkg.class(class.class.as_deref()?)?;
    if class.field("Key")?.ty != "string"
        || !visual
            && (class.field("Value")?.ty != "float" || class.field("ValueStr")?.ty != "string")
    {
        return None;
    }
    let vector = reference(buf, tile.pos(), slot)?;
    let (len, start) = fbo::read_vec(buf, vector)?;
    let end = start.checked_add(len.checked_mul(4)?)?;
    if end > buf.len() {
        return None;
    }
    let mut values = Vec::new();
    for offset in (start..end).step_by(4) {
        let pos = fbo::read_table(buf, offset)?;
        if pos < end || pos % 4 != 0 {
            return None;
        }
        let row = Record::new(buf, pos, class, &pkg.schema)?;
        reference(buf, pos, class.field("Key")?.slot)?;
        let name = row.nonempty_str("Key")?;
        if visual {
            if !decoration(key, name, row, buf) {
                values.push((name, None));
            }
        } else if row.has("ValueStr") {
            reference(buf, pos, class.field("ValueStr")?.slot)?;
            row.str("ValueStr")?;
            values.push((name, None));
        } else {
            let amount = row.f32("Value")?;
            if !amount.is_finite() {
                return None;
            }
            values.push((name, Some(amount)));
        }
    }
    values.sort_unstable_by_key(|&(name, _)| name);
    Some(values)
}

fn decoration(key: &str, name: &str, row: Record<'_>, buf: &[u8]) -> bool {
    let known = match key {
        "tile_hole" => matches!(
            name,
            "map_sand_0010"
                | "map_sand_0011"
                | "map_sand_1010"
                | "map_sand_1011"
                | "map_sand_1111"
                | "map_sand2_0010"
                | "map_sand2_0011"
                | "map_sand2_1010"
                | "map_sand2_1011"
                | "map_sand3_0010"
                | "map_sand3_0011"
                | "mapeff_waterTernado_01"
        ),
        "tile_ristar_road_forbidden" => name == "map_038_sign_glow_02",
        "tile_deepsea" | "tile_rcm_operator" => name == "map_character_01",
        _ => false,
    };
    known
        && matches!(row.i64("Direction"), Some(0..=3))
        && row
            .class()
            .field("Offset")
            .and_then(|slot| reference(buf, row.pos(), slot.slot))
            .is_some()
        && row
            .table("Offset")
            .is_some_and(|v| ["X", "Y", "Z"].iter().all(|axis| v.f32(axis) == Some(0.)))
}

// 验证完整的四字节引用位于所属表内，且目标在表外。防止将枚举值或标量误识别为引用。
fn reference(buf: &[u8], table: usize, slot: usize) -> Option<usize> {
    let vtable = usize::try_from(
        i64::try_from(table)
            .ok()?
            .checked_sub(fbo::read_int(buf, table, 4)?)?,
    )
    .ok()?;
    let size = usize::try_from(fbo::read_int(buf, vtable.checked_add(2)?, 2)?).ok()?;
    let end = table.checked_add(size)?;
    let field = fbo::field_pos(buf, table, slot)?;
    let target = fbo::read_table(buf, field)?;
    (field % 4 == 0
        && field >= table.checked_add(4)?
        && field.checked_add(4)? <= end
        && target >= end
        && target % 4 == 0)
        .then_some(field)
}
