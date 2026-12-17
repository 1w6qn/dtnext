//! Read-only player views. Never seed an inbox, refresh a shop or settle a battle here.
use crate::{ControlError, ControlReply, ControlResult, ShardWorker};
use dtnext_ops::read_timing::Phase;
use dtnext_rules::battle::journey;
use serde_json::json;

impl ShardWorker {
    pub(super) fn read_player_journey(
        &mut self, uid: &str, key: &str, now: i64, database: Option<&mut Phase>, rules: Option<&mut Phase>,
    ) -> ControlResult {
        let resources = self.resources.clone();
        let package = resources.package.clone();
        let catalog = package.as_deref();
        let data = if let Some(selection) = key.strip_prefix("journeyShop") {
            if resources.shop_release_match == Some(false) {
                json!({"serverTime":now,"contentHash":catalog.map(|p| &p.content_hash),"shopReleaseMatch":false})
            } else {
                let mut result = {
                    let tables = resources.template_shop.as_deref().ok_or_else(|| ControlError::new("shop unavailable"))?;
                    let catalog = catalog.ok_or_else(|| ControlError::new("missing content package"))?;
                    let state = self.player_mut(uid).map_err(|_| ControlError::new("player unavailable"))?.player.fork();
                    tables.player_exchange(&state,catalog,now,selection,|good| {
                        self.require_purchase_allowed(uid,good,false).is_ok()
                    }).ok_or_else(|| ControlError::new("shop closed or unavailable"))?
                };
                result["shopReleaseMatch"] = json!(resources.shop_release_match);
                result
            }
        } else if let Some(offset) = key.strip_prefix("journeyInbox") {
            let offset = offset.parse::<usize>().ok().filter(|i| *i <= 999_999)
                .ok_or_else(|| ControlError::new("invalid inbox offset"))?;
            let list = self.mail_row(uid).map_err(|_| ControlError::new("mailbox unavailable"))?;
            let batch = dtnext_rules::ext::ext_get(&mut self.player_mut(uid)
                .map_err(|_| ControlError::new("player unavailable"))?.player, &["playerJourney", "mailBatch"])
                .unwrap_or_default();
            let mut rows = vec![];
            for mail in list.iter().flatten().rev().filter(|m| m.uid == uid && !m.is_survey())
                .skip(offset).take(8)
            {
                let from = if mail.ty == dtnext_rules::mail::TYPE_FROM_SYSTEM {
                    crate::mail::system_sender(catalog, &mail.from)
                } else { mail.from.as_str() };
                let deadline = mail.claim_deadline(catalog);
                let expired = mail.expired(now)
                    || matches!(deadline, Ok(Some(end)) if now >= end);
                let ty = dtnext_rules::mail::normalize_type(&mail.ty);
                let outcome = batch["rows"].as_array().into_iter().flatten().take(1000)
                    .find(|row| row[0] == ty && row[1] == mail.mail_id)
                    .and_then(|row| row[2].as_str())
                    .filter(|s| matches!(*s, "already" | "expired" | "credited"));
                rows.push(json!({
                    "batch": outcome,
                    "id":mail.mail_id, "subject":mail.subject.chars().take(160).collect::<String>(),
                    "from":from.chars().take(96).collect::<String>(),
                    "body":mail.content.chars().take(2200).collect::<String>(),
                    "shortened":mail.content.chars().count() > 2200 || mail.items.len() > 24,
                    "received":(mail.receive_at >= 0).then_some(mail.receive_at), "expired":expired,
                    "verified":deadline.is_ok() && catalog.is_some(), "deadline":deadline.ok().flatten(),
                    "items":mail.items.iter().take(24).map(|item| {
                        json!([item.id.chars().take(96).collect::<String>(),item.count])
                    }).collect::<Vec<_>>(),
                }));
            }
            json!({"serverTime":now,"offset":offset,"batchAt":batch["at"].as_i64(),"rows":rows,"total":list.as_ref().map(|items| {
                items.iter().filter(|m| m.uid == uid && !m.is_survey()).count()
            })})
        } else {
            let player = self.player_mut_timed(uid, database)
                .map_err(|_| ControlError::new("player unavailable"))?;
            let state = &mut player.player;
            match key {
                "journeyOverview" => Phase::observe(rules, || journey::live(state, catalog, now)),
                _ if key.starts_with("journeyTarget") => {
                    let instance = key["journeyTarget".len()..].parse::<i64>().ok().filter(|i| *i>0)
                        .ok_or_else(|| ControlError::new("invalid operator"))?;
                    let catalog = catalog.ok_or_else(|| ControlError::new("missing content package"))?;
                    journey::target(state,catalog,now,instance,&resources.workshop_formulas)
                        .ok_or_else(|| ControlError::new("operator not available"))?
                }
                _ if key.starts_with("journeyGate") => {
                    let stage = key["journeyGate".len()..].replace('~', "#");
                    if !dtnext_rules::battle::archive::valid_stage(&stage) {
                        return Err(ControlError::new("invalid stage"));
                    }
                    let catalog = catalog.ok_or_else(|| ControlError::new("missing content package"))?;
                    journey::gate(state, catalog, now, &stage)
                }
                _ => return Ok(ControlReply::Partition(None)),
            }
        };
        let bytes = serde_json::to_vec(&data).map_err(|_| ControlError::new("invalid player view"))?;
        if bytes.len() > 240 * 1024 {
            return Err(ControlError::new("player view too large"));
        }
        Ok(ControlReply::Partition(Some(bytes)))
    }
}
