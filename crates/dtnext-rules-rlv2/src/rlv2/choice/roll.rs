use super::*;

impl SceneChoice<'_> {
    pub(super) fn roll_scene(
        &self,
        draft: &mut ChoiceDraft<'_>,
        next: &mut Continuation,
        group: String,
        rewards: DiceRewards,
    ) -> RuleResult {
        let seq = next_event_index(draft.state)?;
        let mut content = dice_event_content(
            self.pkg, self.theme, draft.state, seq, &draft.current, self.detail,
            &group, false, 0, rewards.wish.clone().unwrap_or_default(), self.pool,
        )?;
        let id = format!("e_{seq}");
        let dice = &mut content["dice"];
        let route = if let Some(chosen) = rewards.wish {
            if self.theme == "rogue_2" {
                self.wish_result(draft, &id, dice, chosen)?;
            }
            None
        } else {
            self.story_route(draft, &id, &mut dice["result"], rewards.royal.as_deref())?
        };
        next.push(pending_event("DICE", seq, content));
        self.append_scene(draft, next, route.as_deref().unwrap_or(&self.row.next_scene), seq + 1)
    }

    fn wish_result(
        &self, draft: &mut ChoiceDraft<'_>, id: &str, dice: &mut Value, chosen: Vec<Value>,
    ) -> RuleResult {
        let result = &mut dice["result"];
        let roll = result["diceRoll"].i64_or_zero();
        result["reward"] = Value::Array(rolls::wish_rewards(
            draft.state, self.pkg, self.detail, &draft.current, &chosen, roll, id,
        ));
        crate::ext::ext_set(draft.state, &["rlv2", "run", "wish", id], Value::Array(chosen))?;
        if roll == 1 && native_growth::run(draft.state, self.pkg, self.theme, Growth::WishReroll) > 0 {
            let count = crate::rlv2::dice::projected_reroll_count(self.pkg, self.theme, result, 1)?;
            dice["rerollCount"] = json!(count);
        }
        Ok(())
    }

    fn story_route(
        &self, draft: &mut ChoiceDraft<'_>, id: &str, result: &mut Value, royal: Option<&[Value]>,
    ) -> RuleResult<Option<String>> {
        let royal_scene = royal.map(|preview| rolls::royal_roll(
            draft.state, self.pkg, self.detail, &draft.current, self.id, id, result,
            preview, &self.row.next_scene, self.pool,
        )).transpose()?;
        let story_scene = rolls::story_dice_route(
            draft.state, self.pkg, self.detail, self.id, id, result,
        )?;
        let route = royal_scene.or(story_scene);
        if route.is_some() || self.id != "choice_ro2_bossa1_2" {
            return Ok(route);
        }
        let scene = if result["diceEventId"] == "rogue_2_diceEve_23" {
            result["reward"] = json!([{"id":"rogue_2_relic_grace_83", "count":1}]);
            "scene_ro2_bossa1_1"
        } else {
            "scene_ro2_bossa1_2"
        };
        Ok(Some(scene.to_owned()))
    }
}
