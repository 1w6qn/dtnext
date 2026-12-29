use super::*;
use crate::rlv2::{
    catalog, exploration, rogue_6_mechanics as mechanics, rogue_6_relics::triggers, shop,
};

impl GridRoute<'_> {
    pub(super) fn arrive(mut self, draft: RouteDraft<'_>, reveals: i64) -> RuleResult<Vec<Value>> {
        let RouteDraft {
            state,
            mut current,
            map,
            mut changed,
        } = draft;
        let plan = self.plan;
        let pkg = self.pkg;
        let now = self.now;
        let mut player = current["player"].take();
        self.record_trace(&map, &mut player);
        current["map"] = map;
        current["player"] = player.clone();
        let mut pushes = scrap::movement_effects(
            state,
            pkg,
            &mut current,
            &mut player,
            now,
            plan.kind,
            plan.route.len() as i64,
            reveals,
            plan.vehicle
                .as_ref()
                .map(|vehicle| vehicle.inst_id.as_str()),
        )?;
        if self.ordinary_zone {
            mechanics::weather_move(
                state,
                pkg,
                &mut current,
                &mut player,
                &mut self.weather,
                plan.path_without_origin().map(String::as_str),
            )?;
        }
        self.visit_shop(state, &mut current, &mut player, &mut pushes)?;
        changed.extend(plan.newly_revealed(&current["map"]));
        bands::project_geology(state, pkg, &mut current);
        bands::on_zone_revealed(
            state,
            pkg,
            &current,
            &mut player,
            plan.zone,
            &current["map"],
        )?;
        if plan.vehicle.as_ref().is_some_and(|vehicle| vehicle.random) {
            pushes.push(push::empty("rlv2VehicleRandMove"));
        }
        pushes.push(push::node_arrive(plan.kind));
        pushes.push(push::node_change(changed));
        mechanics::after_action(state, pkg, now, &mut current, &mut player, &mut pushes)?;
        scrap::removal_delta(state, &current)?;
        state.save_part("map", current["map"].take())?;
        state.save_part("module", current["module"].take())?;
        state.save_part("player", player)?;
        if let Some(inventory) = current.get_mut("inventory") {
            state.save_part("inventory", inventory.take())?;
        }
        Ok(pushes)
    }

    fn record_trace(&self, map: &Value, player: &mut Value) {
        let plan = self.plan;
        let map_key = &plan.map_key;
        let mut trace = player["trace"]
            .as_array_mut()
            .map(std::mem::take)
            .unwrap_or_default();
        if plan.opens_event() {
            // 通用终点已经追加落点，这里用完整实际路线替换这一条。
            trace.pop();
        }
        trace.extend(plan.path().map(|id| {
            let position = &map["zones"][map_key]["nodes"][id]["pos"];
            json!({"zone": plan.zone, "position": position})
        }));
        player["trace"] = Value::Array(trace);
        if plan.tunnel_exit.is_some() {
            player["cursor"]["position"] =
                map["zones"][map_key]["nodes"][self.landing]["pos"].clone();
        }
    }

    fn visit_shop(
        &self,
        state: &mut PlayerState,
        current: &mut Value,
        player: &mut Value,
        pushes: &mut Vec<Value>,
    ) -> RuleResult {
        let plan = self.plan;
        let pkg = self.pkg;
        let map_key = &plan.map_key;
        let last = self.last;
        let closed =
            exploration::shop_closed(&catalog::loaded(pkg)?.columns, state, "rogue_6", plan.kind);
        if !closed {
            pushes.extend(triggers::shop_visit(
                state, pkg, current, player, map_key, last, plan.kind, self.now,
            )?);
        }
        triggers::dynamic_layers(state, pkg, current);
        if let Some(shop) = player
            .pointer_mut("/pending/0/content/battleShop")
            .filter(|_| !closed)
        {
            // 商店先建立终点事件，回收报价则以移动后的库存和估价为准。
            let detail = pkg
                .rogue_detail("rogue_6")
                .or_internal("黑流树海主题缺失")?;
            shop::sync_rogue_6_merchant_shelf(pkg, &detail, current, shop);
            shop::sync_rogue_6_scrap_recycle(pkg, shop, current, &detail);
            shop::project_rogue_6_shelf(current, map_key, last, shop);
        }
        Ok(())
    }
}
