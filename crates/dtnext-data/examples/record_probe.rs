//! 真实内容包上的记录解码探针：验证 schema + index + Record 三层打通。

use dtnext_data::Package;

fn main() -> anyhow::Result<()> {
    let pkg = std::env::args().nth(1).unwrap_or_else(|| {
        "data/pkg/7b477ef37290279afe6453925b661b3fb9f882d5934cb8e0e3d204ed2627d793".to_string()
    });
    let t0 = std::time::Instant::now();
    let p = Package::open(&pkg)?;
    let (classes, enums) = p.schema_stats();
    println!(
        "open: {} tables, schema {} classes / {} enums, {:?}",
        p.table_count(),
        classes,
        enums,
        t0.elapsed()
    );

    for (id, _want) in [("30011", "源石"), ("30012", "?"), ("2001", "?")] {
        match p.record("item_table", "Items", id) {
            Some(rec) => {
                let ty = rec.i64("ItemType").unwrap_or(-1);
                println!(
                    "item {}: id={:?} name={:?} type={:?}/{:?} rarity={:?} sort={:?} hide={:?}",
                    id,
                    rec.str("ItemId"),
                    rec.str("Name"),
                    ty,
                    p.enum_name("enum__Torappu_ItemType", ty),
                    rec.i64("Rarity"),
                    rec.i64("SortId"),
                    rec.bool("HideInItemGet"),
                );
            }
            None => println!("item {}: miss", id),
        }
    }

    // 礼包：遍历几个常见礼包 id，打印内容物
    for id in ["3001", "3002", "3003", "6001", "7001", "9001"] {
        let Some(pack) = p.record("item_table", "ItemPackInfos", id) else {
            continue;
        };
        let mut items = Vec::new();
        if let Some(list) = pack.list("Content") {
            for i in 0..list.len() {
                if let Some(b) = list.table(i) {
                    let ty = b.i64("Type").unwrap_or(-1);
                    items.push(format!(
                        "{}x{} ({:?})",
                        b.str("Id").unwrap_or("?"),
                        b.i64("Count").unwrap_or(0),
                        p.enum_name("enum__Torappu_ItemType", ty)
                    ));
                }
            }
        }
        println!("pack {}: content [{}]", id, items.join(", "));
    }

    if let Some(c) = p.record("character_table", "Characters", "char_002_amiya") {
        println!(
            "char amiya: name={:?} rarity={:?} appellation={:?}",
            c.str("Name"),
            c.str("Rarity"),
            c.str("Appellation")
        );
    }
    if let Some(s) = p.record("stage_table", "Stages", "main_01-07") {
        println!(
            "stage main_01-07: code={:?} name={:?} apCost={:?}",
            s.str("Code"),
            s.str("Name"),
            s.i64("ApCost")
        );
    }

    // 顶层标量（FBO 根表）：基建常数 + 房间相位表
    if let Some(bd) = p.root_record("building_data", "clz_Torappu_BuildingData") {
        println!(
            "building_data root: laborRecoverTime={:?} basicFavorPerDay={:?} initMaxLabor={:?} manufactInputCapacity={:?} meetingSlot={:?} controlSlot={:?} assistFavorReport={:?}",
            bd.i64("LaborRecoverTime"),
            bd.i64("BasicFavorPerDay"),
            bd.i64("InitMaxLabor"),
            bd.i64("ManufactInputCapacity"),
            bd.str("MeetingSlotId"),
            bd.str("ControlSlotId"),
            bd.i64("AssistFavorReport"),
        );
        if let Some(md) = bd.table("MeetingData") {
            let phases = md.list("Phases");
            println!(
                "  meeting: basicSpeedBuff={:?} phases={:?}",
                md.f32("BasicSpeedBuff"),
                phases.map(|l| l.len())
            );
            if let Some(l) = phases {
                for i in 0..l.len() {
                    if let Some(ph) = l.table(i) {
                        let g = ph.i64("GatheringSpeed").unwrap_or(-1);
                        println!(
                            "    phase[{}]: friendSlotInc={:?} maxVisitorNum={:?} gatheringSpeed={:?}",
                            i + 1,
                            ph.i64("FriendSlotInc"),
                            ph.i64("MaxVisitorNum"),
                            g,
                        );
                    }
                }
            }
        }
        if let Some(hd) = bd.table("HireData") {
            let phases = hd.list("Phases");
            println!("  hire: phases={:?}", phases.map(|l| l.len()));
            if let Some(l) = phases {
                for i in 0..l.len() {
                    if let Some(ph) = l.table(i) {
                        println!(
                            "    hirePhase[{}]: economizeRate={:?} resSpeed={:?} refreshTimes={:?}",
                            i + 1,
                            ph.f32("EconomizeRate"),
                            ph.i64("ResSpeed"),
                            ph.i64("RefreshTimes"),
                        );
                    }
                }
            }
        }
        if let Some(dd) = bd.table("DormData") {
            let phases = dd.list("Phases");
            println!("  dorm: phases={:?}", phases.map(|l| l.len()));
            if let Some(l) = phases {
                for i in 0..l.len() {
                    if let Some(ph) = l.table(i) {
                        println!(
                            "    dormPhase[{}]: manpowerRecover={:?} decorationLimit={:?}",
                            i + 1,
                            ph.i64("ManpowerRecover"),
                            ph.i64("DecorationLimit"),
                        );
                    }
                }
            }
        }
    }
    Ok(())
}
