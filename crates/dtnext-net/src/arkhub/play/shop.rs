use super::super::pheromone;
use super::*;

const COIN_NOT_ENOUGH: u64 = 601;
const ITEM_INVALID: u64 = 602;
const ITEM_UNUSABLE: u64 = 603;
const ITEM_BAG_FULL: u64 = 604;
const SHOP_STOCK_NOT_ENOUGH: u64 = 605;
const SHOP_ITEM_MISSING: u64 = 606;
const SHOP_EXPIRED: u64 = 607;

pub(super) async fn dispatch(
    session: &Session,
    context: &Context,
    frame: &Frame,
) -> io::Result<Vec<Packet>> {
    let (sequence, request) = with_sequence(&frame.body)?;
    let (action, response_id, args, fallback) = match frame.sub_id {
        GET_SHOP_INFO_REQ => (
            "getShopInfo",
            GET_SHOP_INFO_RESP,
            json!({"shopId": request.string(1).unwrap_or_default()}),
            SHOP_EXPIRED,
        ),
        // 官方抓包 08 03 10 01 对应第 3 格购买 1 件。
        BUY_ITEM_REQ => (
            "buyItem",
            BUY_ITEM_RESP,
            json!({"index": request.num(1).unwrap_or_default(), "count": request.num(2).unwrap_or(1)}),
            SHOP_ITEM_MISSING,
        ),
        USE_ITEM_REQ => (
            "useItem",
            USE_ITEM_RESP,
            json!({
                "itemId": request.num(1).unwrap_or_default(),
                "count": request.num(2).unwrap_or(1), "mapId": session.map_id,
                "spawnId": pheromone::new_id(),
                "expiresAt": context.clock.server_time_seconds().saturating_add(pheromone::LIFETIME.as_secs() as i64),
            }),
            if request.num(1).unwrap_or_default() == 0 {
                ITEM_INVALID
            } else {
                ITEM_UNUSABLE
            },
        ),
        _ => unreachable!(),
    };
    let result = command(context, &session.uid, action, args).await;

    let code = reply_code(frame.sub_id, result.as_ref(), fallback);
    let Some(info) = result.as_ref().filter(|_| code == OK) else {
        return Ok(vec![
            sequenced(response_id, sequence, code_body(code)),
            error_packet(code),
        ]);
    };
    let mut body = code_body(OK);
    let mut notifications = Vec::new();
    match frame.sub_id {
        GET_SHOP_INFO_REQ => write_stock(&mut body, info),
        BUY_ITEM_REQ => notifications.push(write_purchase(&mut body, info)),
        USE_ITEM_REQ => {
            let id = number(info, "itemId");
            if let Some(count) = info["itemCount"].as_u64() {
                notifications.push(player_alter(None, info["coin"].as_u64(), Some((id, count))));
            }
            notifications.extend(lure_alter(info));
            pheromone::publish(context, session, &info["pheromone"]);
        }
        _ => unreachable!(),
    }
    let mut packets = vec![sequenced(response_id, sequence, body)];
    packets.extend(notifications);
    Ok(packets)
}

fn reply_code(sub_id: u64, result: Option<&Value>, fallback: u64) -> u64 {
    let mut code = result_code(result, fallback);
    let valid = result.is_some_and(|info| match sub_id {
        GET_SHOP_INFO_REQ => info.get("shopInfo").unwrap_or(info)["items"].is_array(),
        BUY_ITEM_REQ => info["itemId"].as_u64().is_some() && info["count"].as_u64().is_some(),
        USE_ITEM_REQ => true,
        _ => unreachable!(),
    });
    if code == OK && !valid {
        code = fallback;
    }

    // 规则层的货架错误码与客户端 ActArkhubErrorCode 的编号不同。
    match (sub_id, code) {
        (BUY_ITEM_REQ, 602) => SHOP_ITEM_MISSING,
        (BUY_ITEM_REQ, 603) => COIN_NOT_ENOUGH,
        (BUY_ITEM_REQ, 604) => SHOP_STOCK_NOT_ENOUGH,
        (BUY_ITEM_REQ, 605) => ITEM_BAG_FULL,

        (USE_ITEM_REQ, 606) => fallback,
        _ => code,
    }
}

fn write_stock(body: &mut ProtoBuilder, info: &Value) {
    let shop = info.get("shopInfo").unwrap_or(info);
    let mut stock = code_body(number(shop, "nextRefreshTs"));
    for item in rows(shop, "items") {
        let mut entry = int_pair(number(item, "index"), number(item, "itemId"));
        entry
            .varint(3, number(item, "price"))
            .varint(4, number(item, "count"));
        stock.bytes(2, entry.as_slice());
    }
    if let Some(id) = info["shopId"].as_str().filter(|id| !id.is_empty()) {
        body.string(2, id);
    }
    body.bytes(3, stock.as_slice());
}

fn write_purchase(body: &mut ProtoBuilder, info: &Value) -> Packet {
    let item_id = number(info, "itemId");
    let count = number(info, "count");
    let coin = info["currentCoin"]
        .as_u64()
        .or_else(|| info["coin"].as_u64());
    body.varint(2, number(info, "index"))
        .varint(3, item_id)
        .varint(4, count)
        .varint(5, number(info, "price"))
        .varint(6, coin.unwrap_or_default());
    let owned = info["itemCount"].as_u64();
    player_alter(None, coin, owned.map(|count| (item_id, count)))
}
