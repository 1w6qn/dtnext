use super::PlayerWorker;
use crate::{ShardError, ShardReply, ShardResult};
use dtnext_contract::response;
use dtnext_data::Package;

impl PlayerWorker {
    pub(crate) fn use_item_response(
        &mut self,
        now: i64,
        item_id: &str,
        inst_id: Option<&str>,
        count: i64,
    ) -> ShardResult {
        let package = self.package.as_deref()
            .ok_or_else(|| ShardError::unavailable("内容包未加载"))?;
        let req = dtnext_rules::UseItemRequest::new(item_id, inst_id.map(str::to_owned), count);
        let outcome = dtnext_rules::use_item(package, &mut self.player, now, &req)?;
        self.json_delta_reply(&outcome.items, response::use_item_body)
    }

    pub(crate) fn set_card_show_medal_response(
        &mut self,
        boards: &[dtnext_rules::MedalBoardChoice],
        package: Option<&Package>,
    ) -> ShardResult {
        let previous = self.player.version();
        dtnext_rules::set_card_show_medals(&mut self.player, package, boards)?;
        let view = (self.player.version() != previous)
            .then(|| self.own_medal_boards_wire_view())
            .flatten();
        let part = if let Some(mut view) = view {
            let part = view.take_delta_fields(&[]);
            self.player.clear_dirty();
            part
        } else {
            self.take_delta_part()
        };
        Ok(ShardReply::plain(response::set_card_show_medal_body(part.as_bytes())))
    }

    pub(crate) fn receive_social_point_response(&mut self) -> ShardResult {
        let outcome = dtnext_rules::receive_social_point(&mut self.player, self.package.as_deref())?;
        tracing::info!(point = outcome.point, "receiveSocialPoint");
        self.social_point_reply(outcome.point, response::receive_social_point_body)
    }

    pub(super) fn social_point_reply(
        &mut self,
        count: i64,
        encode: fn(&[u8], &[u8]) -> Vec<u8>,
    ) -> ShardResult {
        let rewards = if count > 0 {
            serde_json::json!([{"id": "SOCIAL_PT", "type": "SOCIAL_PT", "count": count}])
        } else {
            serde_json::json!([])
        };
        self.json_delta_reply(&rewards, encode)
    }

    pub(crate) fn use_items_response(
        &mut self,
        items: &serde_json::Value,
        now: i64,
        package: Option<&Package>,
    ) -> ShardResult {
        let package = package.ok_or_else(|| ShardError::internal("内容包未加载，无法使用物品"))?;
        let requests = parse_use_item_requests(items)
            .ok_or_else(|| dtnext_rules::RuleError::bad_request("非法参数"))?;
        let outcome = dtnext_rules::use_items(package, &mut self.player, now, &requests)?;
        tracing::info!(count = outcome.items.len(), "useItems");
        self.json_delta_reply(&outcome.items, response::use_items_body)
    }

    pub(crate) fn json_delta_reply(
        &mut self,
        field: &(impl serde::Serialize + ?Sized),
        encode: fn(&[u8], &[u8]) -> Vec<u8>,
    ) -> ShardResult {
        let json = serde_json::to_vec(field)?;
        Ok(ShardReply::plain(encode(&json, self.take_delta_part().as_bytes())))
    }
}

fn parse_use_item_requests(items: &serde_json::Value) -> Option<Vec<dtnext_rules::UseItemRequest>> {
    let array = items.as_array()?;
    let mut out = Vec::with_capacity(array.len());
    for entry in array {
        let item_id = entry.get("itemId")?.as_str()?.to_string();
        let count = entry.get("cnt")?.as_i64()?;
        let inst_id = match entry.get("instId") {
            None | Some(serde_json::Value::Null) => None,
            Some(serde_json::Value::String(text)) => Some(text.parse::<i32>().ok()?.to_string()),
            Some(serde_json::Value::Number(number)) => {
                Some(i32::try_from(number.as_i64()?).ok()?.to_string())
            }
            _ => return None,
        };
        out.push(dtnext_rules::UseItemRequest::new(item_id, inst_id, count));
    }
    Some(out)
}
