use std::collections::BTreeSet;

use dtnext_rules_core::character::{
    CHARACTER_TABLE, CHARS_CONTAINER, CHAR_PATCH_TABLE, PATCH_CHARS_CONTAINER,
};
use super::*;

const CHAR_GOODS: &str = "charGoods";
const ITEM_GOODS: &str = "trapGoods";

impl Run {
    pub(super) fn operate(
        &mut self,
        catalog: &Catalog,
        package: &Package,
        now: i64,
        action: &str,
        args: &Value,
    ) -> Result<Value, RuleError> {
        if action == "chooseTalent" {
            let id = text(args, "effectId");
            if self.phase != CHOOSE_TALENT || !self.choices.iter().any(|choice| choice == id) {
                return Err(RuleError::bad_request("无效的卫戍协议策略强化"));
            }
            self.add_talent(id, now);
            self.choices.clear();
            self.phase = SHOP;
            let mut message = json!({});
            match id {
                "aceffect_ally_4" => {
                    self.buff["slotAdd"] = json!(number(&self.buff, "slotAdd") + 1);
                }
                "aceffect_ally_10" => {
                    self.credit(4);
                    self.store["refreshPrice"] = json!(0);
                }
                "aceffect_ally_13" => self.credit(4),
                _ => {
                    if let Some(gear) = tactics::talent_gear(catalog, id) {
                        self.deliver_item(catalog, gear, &mut message, true)?;
                    }
                }
            }
            return Ok(json!({"message": message}));
        }
        if self.phase != SHOP {
            return Err(RuleError::bad_request("当前阶段不能操作卫戍补给"));
        }
        let mut message = json!({});
        match action {
            "buy" => {
                self.update_board(args.get("gameInfo"))?;
                let slot = arg(args, "slotId")?;
                match arg(args, "storeSlotType")? {
                    0 | 1 => {
                        let kind = if args["storeSlotType"] == 0 {
                            CHAR_GOODS
                        } else {
                            ITEM_GOODS
                        };
                        let key = slot.to_string();
                        let row = self.store[kind]
                            .get(&key)
                            .ok_or_else(|| RuleError::bad_request("卫戍补给货位为空"))?
                            .clone();
                        self.spend(number(&row, "price"))?;
                        let id = text(&row, "id");
                        if kind == CHAR_GOODS {
                            self.gain_char(catalog, package, id, &mut message)?;
                            let (profession, faction) = self.char_tags(catalog, package, id);
                            if self.band_id == "band_sophia" && faction == "kazimierz" {
                                self.credit(if self.has_talent("aceffect_band_12_2") {
                                    2
                                } else {
                                    1
                                });
                            }
                            if profession == "CASTER" && self.has_talent("aceffect_band_5_2") {
                                self.store["refreshPrice"] = json!(0);
                            }
                        } else {
                            self.gain_item(catalog, id, &mut message)?;
                        }
                        self.store[kind]
                            .as_object_mut()
                            .expect("shop slots")
                            .remove(&key);
                    }
                    2 => {
                        let option =
                            usize::try_from(slot).map_err(|_| RuleError::bad_request("无效的临时调配"))?;
                        let row = self.table["recruitCard"]["effect"]
                            .get(option)
                            .ok_or_else(|| RuleError::bad_request("无效的临时调配"))?
                            .clone();
                        self.spend(number(&row, "price"))?;
                        self.gain_char(catalog, package, text(&row, "id"), &mut message)?;
                        self.table["recruitCard"] = Value::Null;
                    }
                    _ => return Err(RuleError::bad_request("无效的卫戍补给货位类型")),
                }
            }
            "sale" => self.sell(catalog, arg(args, "instId")?)?,
            "freezeStore" => {
                self.store["isForzen"] = match arg(args, "opt")? {
                    0 => json!(false),
                    1 => json!(true),
                    _ => return Err(RuleError::bad_request("无效的补给冻结状态")),
                };
            }
            "refreshStore" => {
                if self.store["isForzen"] == true {
                    return Err(RuleError::bad_request("卫戍补给处于冻结状态"));
                }
                self.spend(number(&self.store, "refreshPrice"))?;
                self.refreshes += 1;
                self.roll_shop(catalog, self.refreshes)?;
                self.special_refresh(catalog);
                self.store["refreshPrice"] = json!(self.refresh_price(catalog));
            }
            "updateStore" => {
                let lv = number(&self.store, "lv");
                let next = shop_level(catalog, &self.mode, lv + 1)
                    .map_err(|_| RuleError::bad_request("卫戍补给已达到最高等级"))?;
                self.spend(number(&self.store, "upgradePrice"))?;
                self.store["lv"] = json!(lv + 1);
                self.store["upgradePrice"] = json!(upgrade_price(catalog, &self.mode, lv + 1));
                self.shield = self.shield.max(number(next, "baseShieldValue"));
                if self.band_id == "band_svrash" {
                    self.reward_char(catalog, package, lv + 1, Some("karlan"), &mut message)?;
                }
            }
            "wearEquipment" => self.wear(catalog, args)?,
            "useSpell" => self.use_spell(catalog, package, args, &mut message)?,
            _ => return Err(RuleError::bad_request("未知的卫戍操作")),
        }
        Ok(json!({"message": message}))
    }

    fn instance(&mut self) -> i64 {
        let id = self.next_instance;
        self.next_instance += 1;
        id
    }

    fn spend(&mut self, amount: i64) -> Result<(), RuleError> {
        let coin = number(&self.store, "coin");
        if amount < 0 || coin < amount {
            return Err(RuleError::bad_request("卫戍补给资金不足"));
        }
        self.store["coin"] = json!(coin - amount);
        if self.band_id == "band_kirara" {
            let previous = number(&self.buff["gainCoinCounter"]["band_kirara"], "process");
            let reduction = 6 * ["aceffect_band_3_1", "aceffect_band_3_2"]
                .iter()
                .filter(|id| self.has_talent(id))
                .count() as i64;
            self.buff["gainCoinCounter"]["band_kirara"] =
                json!({"baseNum":18,"reduce":reduction,"process":previous + amount});
        }
        Ok(())
    }

    pub(super) fn grant_spend_reward(
        &mut self,
        catalog: &Catalog,
        package: &Package,
        response: &mut Value,
    ) -> Result<(), RuleError> {
        if self.band_id == "band_kirara" {
            let counter = &self.buff["gainCoinCounter"]["band_kirara"];
            let process = number(counter, "process");
            let threshold = (18 - number(counter, "reduce")).max(1);
            if process >= threshold {
                self.buff["gainCoinCounter"]["band_kirara"]["process"] = json!(process % threshold);
                for _ in 0..process / threshold {
                    self.reward_char(
                        catalog,
                        package,
                        number(&self.store, "lv"),
                        None,
                        &mut response["message"],
                    )?;
                }
            }
        }
        Ok(())
    }

    pub(super) fn credit(&mut self, amount: i64) {
        self.store["coin"] = json!(number(&self.store, "coin").saturating_add(amount));
    }

    pub(super) fn has_talent(&self, id: &str) -> bool {
        self.talents.iter().any(|effect| effect["effectId"] == id)
    }

    pub(super) fn refresh_price(&self, catalog: &Catalog) -> i64 {
        if self.has_talent("aceffect_ally_10")
            && self.talents.iter().any(|effect| {
                effect["effectId"] == "aceffect_ally_10" && effect["startRound"] == self.round
            })
            || self.has_talent("aceffect_band_6_1") && self.buff["specialRefresh"]["cnt"] == 1
            || self.free_refreshes > 0
        {
            return 0;
        }
        number(catalog.constants(), "shopRefreshPrice") + i64::from(self.band_id == "band_logos")
    }

    fn special_refresh(&mut self, catalog: &Catalog) {
        self.free_refreshes = self.free_refreshes.saturating_sub(1);
        if self.band_id != "band_heyak" {
            return;
        }
        let mut rng = self.rng(self.refreshes + 0x3100);
        if self.buff["specialRefresh"]["cnt"] == 1 {
            let grade = (number(&self.store, "lv") + 1).min(6);
            let candidates = self.char_candidates(catalog, grade, grade);
            let count = if self.has_talent("aceffect_band_6_1") {
                2
            } else {
                1
            };
            if !candidates.is_empty() {
                let goods = self.store[CHAR_GOODS].as_object_mut().expect("shop slots");
                for row in goods.values_mut().take(count) {
                    let id = candidates[rng.gen_range(0..candidates.len())];
                    let cost = number(&catalog.activity["charChessDataDict"][id], "purchasePrice");
                    *row = json!({"id":id,"price":cost});
                }
            }
        }
        self.buff["specialRefresh"]["cnt"] = json!(i64::from(
            self.has_talent("aceffect_band_6_2") && rng.gen_bool(0.3)
        ));
    }

    fn hand_count(&self) -> i64 {
        let deployed = self.table["gameInfo"]["chessInstMap"]
            .as_object()
            .into_iter()
            .flat_map(|rows| rows.values())
            .filter(|cell| cell["isToken"] == false)
            .map(|cell| number(cell, "instId"))
            .collect::<BTreeSet<_>>();
        let in_hand = self
            .chars()
            .iter()
            .filter(|item| !deployed.contains(&number(item, "instId")))
            .count();
        (in_hand + self.table["trap"].as_array().map_or(0, Vec::len)) as i64
    }

    pub(super) fn chars(&self) -> &[Value] {
        self.table["chars"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
    }

    pub(super) fn char_tags(
        &self,
        catalog: &Catalog,
        package: &Package,
        id: &str,
    ) -> (String, String) {
        let normal = catalog.activity["chessNormalIdLookupDict"][id]
            .as_str()
            .unwrap_or(id);
        let row = &catalog.activity["charShopChessDatas"][normal];
        let (actual, template) = if self.mode == TRAINING {
            (text(row, "backupCharId"), "")
        } else {
            pool::character(catalog, &self.chess_pool[normal])
                .unwrap_or((text(row, "charId"), text(row, "tmplId")))
        };
        let record = if !template.is_empty() && template != actual {
            package.record(CHAR_PATCH_TABLE, PATCH_CHARS_CONTAINER, template)
        } else {
            package.record(CHARACTER_TABLE, CHARS_CONTAINER, actual)
        };
        let profession = record
            .and_then(|row| {
                row.str("Profession").or_else(|| {
                    package.enum_name("enum__Torappu_ProfessionCategory", row.i64("Profession")?)
                })
            })
            .unwrap_or_default();
        let original = if text(row, "charId").is_empty() {
            actual
        } else {
            text(row, "charId")
        };
        let faction = catalog.activity["charFactionDict"][original]
            .as_str()
            .unwrap_or("default");
        (profession.to_owned(), faction.to_owned())
    }

    fn gain_char(
        &mut self,
        catalog: &Catalog,
        package: &Package,
        id: &str,
        message: &mut Value,
    ) -> Result<(), RuleError> {
        let row = &catalog.activity["charChessDataDict"][id];
        if row.is_null() {
            return Err(RuleError::internal("卫戍补给干员不存在"));
        }
        let mut required = number(row, "upgradeNum");
        let grade = number(&catalog.activity["charShopChessDatas"][id], "chessLevel");
        if self.band_id == "band_doberm"
            && (grade == 1 || (2..=3).contains(&grade) && self.has_talent("aceffect_band_2_1"))
        {
            required = required.min(2);
        }
        let mut copies: Vec<_> = self
            .chars()
            .iter()
            .filter(|item| item["chessId"] == id)
            .map(|item| number(item, "instId"))
            .collect();
        let upgrade = required >= 2 && (copies.len() as i64) + 1 >= required;
        if !upgrade
            && (self.chars().len() as i64 >= number(catalog.constants(), "maxChessCnt")
                || self.hand_count() >= number(catalog.constants(), "maxDeckCnt"))
        {
            return Err(RuleError::bad_request("卫戍调配干员已满"));
        }
        let inst = if upgrade {
            let on_board: BTreeSet<_> = self.table["gameInfo"]["chessInstMap"]
                .as_object()
                .into_iter()
                .flat_map(|map| map.values())
                .map(|entry| number(entry, "instId"))
                .collect();
            copies.sort_by_key(|id| (!on_board.contains(id), *id));
            let retained = copies[0];
            let removed = &copies[1..required as usize - 1];
            let mut recovered = Vec::new();
            let chars = self.table["chars"].as_array_mut().expect("character table");
            chars.retain_mut(|item| {
                let inst = number(item, "instId");
                if removed.contains(&inst) {
                    if let Some(equips) = item["equip"].as_object() {
                        recovered.extend(equips.values().cloned());
                    }
                    return false;
                }
                if inst == retained {
                    let upgraded = text(row, "upgradeChessId");
                    if let Some(equips) = item["equip"].as_object_mut() {
                        recovered.extend(std::mem::take(equips).into_values());
                    }
                    item["chessId"] = json!(upgraded);
                    item["damage"] =
                        catalog.activity["charChessDataDict"][upgraded]["damage"].clone();
                }
                true
            });
            self.table["trap"]
                .as_array_mut()
                .expect("equipment table")
                .extend(recovered);
            for inst in removed {
                self.remove_position(*inst);
            }
            self.remove_position(retained);
            self.promotions += 1;
            if required == 2 && self.band_id == "band_doberm" {
                self.credit(if self.has_talent("aceffect_band_2_2") {
                    2
                } else {
                    1
                });
            }
            let license_index = (number(&self.store, "lv") - 1).clamp(0, 4) as usize;
            if let Some(license) = catalog.constants()["specialRescuitIds"][license_index].as_str()
            {
                self.gain_item(catalog, license, message)?;
            }
            notify(message, "charChessUpgrade", json!({"instId":retained}));
            notify(
                message,
                "gainCharChess",
                json!({"getInst":retained,"delInstList":removed}),
            );
            retained
        } else {
            let inst = self.instance();
            self.table["chars"].as_array_mut().expect("character table").push(json!({
                "instId": inst, "chessId":id, "overrideChessId":"", "equip":{}, "damage":number(row,"damage"),
            }));
            notify(
                message,
                "gainCharChess",
                json!({"getInst":inst,"delInstList":[]}),
            );
            inst
        };
        let (profession, faction) = self.char_tags(catalog, package, id);
        for tag in [profession, faction] {
            if !tag.is_empty() {
                *self.acquired.entry(tag).or_default() += 1;
            }
        }
        let purchased = self.buff["chessPurchase"][id].as_i64().unwrap_or(0);
        if inst > 0 {
            self.buff["chessPurchase"][id] = json!(purchased + 1);
        }
        Ok(())
    }

    fn reward_char(
        &mut self,
        catalog: &Catalog,
        package: &Package,
        lv: i64,
        tag: Option<&str>,
        message: &mut Value,
    ) -> Result<(), RuleError> {
        if self.chars().len() as i64 >= number(catalog.constants(), "maxChessCnt")
            || self.hand_count() >= number(catalog.constants(), "maxDeckCnt")
        {
            return Ok(());
        }
        let eligible = self.char_candidates(catalog, 1, lv);
        if eligible.is_empty() {
            return Err(RuleError::internal("卫戍补给没有奖励候选"));
        }
        let mut rng = self.rng(self.next_instance as u64 + self.refreshes + 0x2000);
        let matching = if let Some(tag) = tag {
            eligible
                .iter()
                .copied()
                .filter(|id| {
                    let (profession, faction) = self.char_tags(catalog, package, id);
                    tag == profession || tag == faction
                })
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        let choices = if matching.is_empty() {
            &eligible
        } else {
            &matching
        };
        self.gain_char(
            catalog,
            package,
            choices[rng.gen_range(0..choices.len())],
            message,
        )
    }

    fn char_candidates<'a>(&self, catalog: &'a Catalog, low: i64, high: i64) -> Vec<&'a str> {
        catalog.activity["charShopChessDatas"]
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(id, row)| {
                (low..=high).contains(&number(row, "chessLevel"))
                    && (row["isDiyChessSlot"] != true
                        || self.mode != TRAINING && self.chess_pool.get(*id).is_some())
            })
            .map(|(id, _)| id.as_str())
            .collect()
    }

    fn gain_item(
        &mut self,
        catalog: &Catalog,
        id: &str,
        message: &mut Value,
    ) -> Result<(), RuleError> {
        self.deliver_item(catalog, id, message, false)
    }

    fn deliver_item(
        &mut self,
        catalog: &Catalog,
        id: &str,
        message: &mut Value,
        allow_overflow: bool,
    ) -> Result<(), RuleError> {
        let row = &catalog.activity["trapChessDataDict"][id];
        if row.is_null() {
            return Err(RuleError::internal("卫戍补给道具不存在"));
        }
        let upgrade = text(row, "upgradeChessId");
        let limit = number(catalog.constants(), "maxDeckCnt");
        let count = self.hand_count();
        if !upgrade.is_empty() {
            let chars = self.table["chars"].as_array_mut().expect("character table");
            let mut equipped = None;
            for character in chars {
                let owner = number(character, "instId");
                let items = character["equip"].as_object_mut().expect("equipment");
                if let Some(key) = items
                    .iter()
                    .find(|(_, item)| item["chessId"] == id)
                    .map(|(key, _)| key.clone())
                {
                    equipped = items.remove(&key).map(|item| (owner, item));
                    break;
                }
            }
            let items = self.table["trap"].as_array_mut().expect("equipment table");
            if let Some((owner, mut item)) = equipped {
                let inst = number(&item, "instId");
                item["chessId"] = json!(upgrade);
                items.push(item);
                notify(
                    message,
                    "gainTrapChess",
                    json!({"getInst":inst,"delInstList":[{"ownerInst":owner,"delInst":inst}]}),
                );
                return Ok(());
            }
            if let Some(existing) = items.iter_mut().find(|item| item["chessId"] == id) {
                existing["chessId"] = json!(upgrade);
                notify(
                    message,
                    "gainTrapChess",
                    json!({"getInst":existing["instId"],"delInstList":[]}),
                );
                return Ok(());
            }
        }
        if !allow_overflow
            && count >= limit
            && catalog.constants()["specialRescuitIds"]
                .as_array()
                .is_none_or(|licenses| !licenses.iter().any(|license| license == id))
        {
            return Err(RuleError::bad_request("卫戍补给道具已满"));
        }
        let inst = self.instance();
        self.table["trap"]
            .as_array_mut()
            .expect("equipment table")
            .push(json!({"instId":inst,"chessId":id,"overrideChessId":""}));
        notify(
            message,
            "gainTrapChess",
            json!({"getInst":inst,"delInstList":[]}),
        );
        Ok(())
    }

    pub(super) fn start_round_rewards(
        &mut self,
        catalog: &Catalog,
        package: &Package,
        won: bool,
        message: &mut Value,
    ) -> Result<(), RuleError> {
        let level = number(&self.store, "lv");
        if self.band_id == "band_acast" && level >= 3 {
            self.reward_item(catalog, level, "MAGIC", message)?;
        }
        if self.has_talent("aceffect_ally_9") && (won || self.rng(0x5200).gen_bool(0.5)) {
            self.reward_item(catalog, level, "EQUIP", message)?;
        }
        if self.has_talent("aceffect_band_16_2") {
            for _ in 0..2 {
                self.reward_char(catalog, package, level.min(6), Some("karlan"), message)?;
            }
        }
        Ok(())
    }

    pub(super) fn record_kills(&mut self, catalog: &Catalog, count: i64) -> i64 {
        if self.band_id != "band_humus" {
            return 0;
        }
        let effect = &catalog.activity["effectBuffInfoDataDict"]["aceffect_band_4"];
        let Some(rule) = effect
            .as_array()
            .into_iter()
            .flatten()
            .find(|rule| rule["key"] == "acbuff_record_killenemy")
        else {
            return 0;
        };
        let threshold = (bb(rule, "count")["value"].as_f64().unwrap_or(0.0) as i64).max(1);
        let min = bb(rule, "min")["value"].as_f64().unwrap_or(0.0) as i64;
        let max = (bb(rule, "max")["value"].as_f64().unwrap_or(0.0) as i64).max(min);
        let current = number(&self.buff["killEnemyCounter"]["band_humus"], "process") + count;
        self.buff["killEnemyCounter"]["band_humus"] =
            json!({"baseNum":threshold,"process":current % threshold});
        let mut rng = self.rng(0x5500);
        (0..current / threshold)
            .map(|_| rng.gen_range(min..=max))
            .sum()
    }

    fn reward_item(
        &mut self,
        catalog: &Catalog,
        level: i64,
        kind: &str,
        message: &mut Value,
    ) -> Result<(), RuleError> {
        let candidates: Vec<_> = catalog.activity["trapShopChessDatas"]
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(_, item)| {
                item["itemType"] == kind
                    && item["hideInChessShop"] != true
                    && (1..=level).contains(&number(item, "itemLevel"))
            })
            .map(|(id, _)| id.as_str())
            .collect();
        if !candidates.is_empty() {
            let id = candidates[self
                .rng(0x5400 + self.next_instance as u64)
                .gen_range(0..candidates.len())];
            self.deliver_item(catalog, id, message, true)?;
        }
        Ok(())
    }

    fn sell(&mut self, catalog: &Catalog, inst: i64) -> Result<(), RuleError> {
        let chars = self.table["chars"].as_array_mut().expect("character table");
        if let Some(index) = chars.iter().position(|row| row["instId"] == inst) {
            let row = chars.remove(index);
            if let Some(equips) = row["equip"].as_object() {
                self.table["trap"]
                    .as_array_mut()
                    .expect("equipment table")
                    .extend(equips.values().cloned());
            }
            self.remove_position(inst);
            self.credit(number(catalog.constants(), "chessSoldPrice"));
            return Ok(());
        }
        let items = self.table["trap"].as_array_mut().expect("equipment table");
        let index = items
            .iter()
            .position(|row| row["instId"] == inst)
            .ok_or_else(|| RuleError::bad_request("卫戍补给实例不存在"))?;
        items.remove(index);
        Ok(())
    }

    fn wear(&mut self, catalog: &Catalog, args: &Value) -> Result<(), RuleError> {
        let character = arg(args, "charInst")?;
        let item_id = arg(args, "equipInst")?;
        let unload = arg(args, "unloadInst")?;
        let mode = arg(args, "changeEquip")?;
        let char_index = self
            .chars()
            .iter()
            .position(|row| row["instId"] == character)
            .ok_or_else(|| RuleError::bad_request("卫戍装备目标不存在"))?;
        let character = &self.table["chars"][char_index];
        let cap = catalog.activity["charChessDataDict"][text(character, "chessId")]
            ["status"]["maxItemEquipCnt"].as_u64().unwrap_or(0) as usize;
        let equips = character["equip"].as_object().expect("gear");
        let items = self.table["trap"].as_array().expect("equipment table");
        let item_index = if item_id > 0 {
            let index = items
                .iter()
                .position(|row| row["instId"] == item_id)
                .ok_or_else(|| RuleError::bad_request("卫戍装备不存在"))?;
            if catalog.activity["trapChessDataDict"][text(&items[index], "chessId")]["itemType"]
                != "EQUIP"
            {
                return Err(RuleError::bad_request("该卫戍道具不可装备"));
            }
            Some(index)
        } else {
            None
        };
        if item_index.is_none()
            || mode == 0 && equips.len() >= cap
            || mode == 1 && !equips.contains_key(&unload.to_string())
            || !(0..=1).contains(&mode)
        {
            return Err(RuleError::bad_request("无效的卫戍装备替换"));
        }
        let items = self.table["trap"].as_array_mut().expect("equipment table");
        let item = item_index.map(|index| items.remove(index));
        let equips = self.table["chars"][char_index]["equip"]
            .as_object_mut()
            .expect("gear");
        if mode == 1 {
            equips.remove(&unload.to_string());
        }
        if let Some(item) = item {
            equips.insert(item_id.to_string(), item);
        }
        Ok(())
    }

    fn use_spell(
        &mut self,
        catalog: &Catalog,
        package: &Package,
        args: &Value,
        message: &mut Value,
    ) -> Result<(), RuleError> {
        self.update_board(args.get("gameInfo"))?;
        let inst = arg(args, "instId")?;
        let items = self.table["trap"].as_array().expect("equipment table");
        let index = items
            .iter()
            .position(|row| row["instId"] == inst)
            .ok_or_else(|| RuleError::bad_request("卫戍法术不存在"))?;
        let id = text(&items[index], "chessId").to_owned();
        let row = &catalog.activity["trapChessDataDict"][&id];
        if row["itemType"] != "MAGIC" {
            return Err(RuleError::bad_request("该卫戍道具不是法术"));
        }
        let spells = self.table["spellUsing"].as_object().expect("spell table");
        if spells
            .values()
            .filter(|spell| spell["startRound"] == self.round)
            .count() as i64
            >= number(catalog.constants(), "spellCntLimit")
        {
            return Err(RuleError::bad_request("本回合法术次数已用完"));
        }
        let targets = args["charChessInsts"]
            .as_array()
            .ok_or_else(|| RuleError::bad_request("无效的卫戍法术目标"))?;
        if targets
            .iter()
            .any(|id| !self.chars().iter().any(|row| row["instId"] == *id))
        {
            return Err(RuleError::bad_request("卫戍法术目标不存在"));
        }
        let mut activated = false;
        let effect = text(row, "effectId");
        for rule in catalog.activity["effectBuffInfoDataDict"][effect]
            .as_array()
            .into_iter()
            .flatten()
        {
            let bb_number = |key: &str| bb(rule, key)["value"].as_f64().unwrap_or(0.0) as i64;
            let bb_string = |key: &str| text(bb(rule, key), "valueStr");
            match text(rule, "key") {
                "acbuff_shop_refresh" => {
                    self.free_refreshes += bb_number("count").max(0) as u32;
                    self.store["refreshPrice"] = json!(bb_number("price"));
                    activated = true;
                }
                "acbuff_global" if bb_string("key") == "shield" => {
                    self.shield += bb_number("count");
                    activated = true;
                }
                "acbuff_spell_payback_hplimit" => {
                    if self.hp <= number(catalog.constants(), "costPlayerHpLimit") {
                        self.credit(bb_number("count"));
                    }
                    activated = true;
                }
                "acbuff_shop_reward" => {
                    let target = self.target(targets)?;
                    let (profession, faction) =
                        self.char_tags(catalog, package, text(target, "chessId"));
                    let tag = if bb_string("key") == "professionsame" {
                        profession
                    } else {
                        faction
                    };
                    self.reward_char(
                        catalog,
                        package,
                        number(&self.store, "lv"),
                        Some(&tag),
                        message,
                    )?;
                    activated = true;
                }
                "acbuff_deck_exchange" => {
                    let target = self.target(targets)?;
                    let target_id = number(target, "instId");
                    let chosen = text(target, "chessId");
                    let normal = catalog.activity["chessNormalIdLookupDict"][chosen]
                        .as_str()
                        .unwrap_or(chosen);
                    let wanted = (number(
                        &catalog.activity["charShopChessDatas"][normal],
                        "chessLevel",
                    ) + bb_number("levelupgrade"))
                    .min(6);
                    let candidates = self.char_candidates(catalog, wanted, wanted);
                    let swap = candidates
                        .get(self.rng(inst as u64).gen_range(0..candidates.len().max(1)))
                        .ok_or_else(|| RuleError::bad_request("没有可用的卫戍变换候选"))?;
                    let unit = self.table["chars"]
                        .as_array_mut()
                        .expect("characters")
                        .iter_mut()
                        .find(|row| row["instId"] == target_id)
                        .expect("target");
                    unit["chessId"] = json!(swap);
                    unit["damage"] = catalog.activity["charChessDataDict"][*swap]["damage"].clone();
                    notify(
                        message,
                        "deckExchange",
                        json!({"delInst":[target_id],"getInst":[target_id]}),
                    );
                    activated = true;
                }
                "acbuff_global_limited" => {
                    if bb_string("id") == "player_hp" {
                        self.hp = self.hp.min(bb_number("count"));
                    } else if bb_string("id") == "gold" {
                        self.credit(bb_number("count"));
                    }
                    activated = true;
                }
                "acbuff_specialrecruit" => {
                    if !self.table["recruitCard"].is_null() {
                        return Err(RuleError::bad_request("已有待选择的卫戍临时调配"));
                    }
                    let grade = bb_number("grade");
                    let mut candidates = self.char_candidates(catalog, grade, grade);
                    let mut rng = self.rng(inst as u64);
                    let options: Vec<_> = (0..bb_number("count").min(candidates.len() as i64))
                        .map(|_| {
                            let id = candidates.remove(rng.gen_range(0..candidates.len()));
                            json!({"id":id,"price":0})
                        })
                        .collect();
                    self.table["recruitCard"] = json!({"instId":inst,"effect":options});
                    activated = true;
                }
                _ => {}
            }
        }
        self.table["trap"]
            .as_array_mut()
            .expect("equipment table")
            .remove(index);
        self.table["spellUsing"][inst.to_string()] =
            json!({"instId":inst,"chessId":id,"startRound":self.round,"activated":activated});
        Ok(())
    }

    fn target(&self, targets: &[Value]) -> Result<&Value, RuleError> {
        let [target] = targets else {
            return Err(RuleError::bad_request("请选择一名卫戍法术目标"));
        };
        self.chars()
            .iter()
            .find(|row| row["instId"] == *target)
            .ok_or_else(|| RuleError::bad_request("卫戍法术目标不存在"))
    }

    fn remove_position(&mut self, inst: i64) {
        self.table["gameInfo"]["chessInstMap"]
            .as_object_mut()
            .expect("formation")
            .retain(|_, row| row["instId"] != inst);
    }

    pub(super) fn update_board(&mut self, info: Option<&Value>) -> Result<(), RuleError> {
        let Some(info) = info.filter(|info| !info.is_null()) else {
            return Ok(());
        };
        let board = info["chessInstMap"]
            .as_object()
            .ok_or_else(|| RuleError::bad_request("卫戍阵型格式无效"))?;
        let mut instances = BTreeSet::new();
        if board.len() > 128
            || board.iter().any(|(key, row)| {
                let inst = number(row, "instId");
                let is_token = row["isToken"].as_bool();
                key.parse::<i32>().is_err()
                    || is_token.is_none()
                    || !(0..=i64::from(i32::MAX)).contains(&number(row, "buildSeq"))
                    || !row["dir"]
                        .as_i64()
                        .is_some_and(|direction| (0..=4).contains(&direction))
                    || (is_token == Some(false)
                        && (!instances.insert(inst)
                            || !(self.chars().iter().any(|row| row["instId"] == inst)
                                || self.table["trap"].as_array().is_some_and(|rows| {
                                    rows.iter().any(|row| row["instId"] == inst)
                                })
                                || self.table["spellUsing"].get(inst.to_string()).is_some())))
            })
        {
            return Err(RuleError::bad_request("卫戍阵型含无效实例"));
        }
        self.table["gameInfo"] = json!({"chessInstMap":board});
        Ok(())
    }
}

fn arg(args: &Value, key: &str) -> Result<i64, RuleError> {
    args[key]
        .as_i64()
        .ok_or_else(|| RuleError::bad_request("卫戍补给参数无效"))
}

fn notify(message: &mut Value, key: &str, event: Value) {
    if let Some(events) = message[key].as_array_mut() {
        events.push(event);
    } else {
        message[key] = json!([event]);
    }
}

fn bb<'a>(row: &'a Value, key: &str) -> &'a Value {
    row["blackboard"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|entry| entry["key"] == key)
        .unwrap_or(&Value::Null)
}
