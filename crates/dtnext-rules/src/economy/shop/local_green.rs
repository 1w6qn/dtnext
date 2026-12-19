use crate::calendar::{civil_from_days, days_from_civil};
use dtnext_state::PlayerState;
use serde_json::{json, Value};

// Reviewed local starter shelf: retain exact authored item, price, quantity,
// and availability. Its local product IDs never alias any official period.
const STARTER: &[(&str, &str, i64, i64, i64)] = &[
    ("1","7003",240,1,2), ("2","7001",8,1,15), ("3","4003",40,100,6),
    ("4","2003",10,4,15), ("5","4001",10,4000,15), ("6","3003",10,8,15),
    ("7","3401",40,100,5),
];
const ANCHOR: i64 = 4 * 3600;

fn window(now: i64) -> (String, i64) {
    let day = now.saturating_add(ANCHOR).div_euclid(86400);
    let (y,m,_) = civil_from_days(day);
    let (ny,nm) = if m == 12 { (y+1,1) } else { (y,m+1) };
    (format!("dtnextLocalGreen{y:04}{m:02}"), days_from_civil(ny,nm,1)*86400-ANCHOR-1)
}

pub(super) fn list(archived: &Value, now: i64) -> Value {
    let (id,end)=window(now);
    let group=format!("{id}_Group_1");
    let mut goods=Vec::new();
    if let Some(rows)=archived["goodList"].as_array() {
        for &(suffix,item,price,quantity,avail) in STARTER {
            let key=format!("LS_lggShdShopnumber91_{suffix}");
            let Some(source)=rows.iter().find(|row| row["goodId"]==key
                && row["groupId"]=="lggShdShopnumber91_Group_1" && row["item"]["id"]==item
                && row["item"]["count"]==quantity && row["price"]==price && row["availCount"]==avail)
            else { continue };
            if !super::good_window_open(source,now) { continue; }
            let mut good=source.clone();
            good["goodId"]=json!(format!("LS_{id}_{suffix}"));
            good["groupId"]=json!(group);
            if let Some(name)=source["displayName"].as_str() {
                good["displayName"]=json!(format!("本地兑换 · {name}"));
            }
            goods.push(good);
        }
    }
    json!({"goodList":goods,"groups":[group],"groupsInfo":[{"groupId":group,"lggThreshold":0}],
        "shopEndTime":end,"newFlag":[],"type":1})
}

/// Monthly ledgers are private and do not mutate (or reinterpret) historic LS.
pub(crate) fn ledger_id(now: i64) -> String { window(now).0 }

pub(crate) fn ledger(state: &mut PlayerState, now: i64) -> Value {
    let id=ledger_id(now);
    let group=format!("{id}_Group_1");
    let stored=state.get(&["dnExt","shop","localGreen",&id]);
    json!({"curShopId":id,"curGroupId":group,
        "info":stored.as_ref().and_then(|v|v.get("info")).cloned().unwrap_or_else(||json!([])),
        "lggCostTotal":stored.as_ref().and_then(|v|v.get("lggCostTotal")).and_then(Value::as_i64).unwrap_or(0)})
}

pub(super) fn wire_state(state: &mut PlayerState, now: i64) -> Value { ledger(state, now) }
