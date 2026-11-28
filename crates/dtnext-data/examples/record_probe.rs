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

    Ok(())
}
