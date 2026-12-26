use super::*;

impl SceneChoice<'_> {
    pub(super) fn wish(
        &self,
        draft: &mut ChoiceDraft<'_>,
        next: &mut Continuation,
        group: String,
        dice_rewards: Vec<Value>,
    ) -> RuleResult {
        let seq = next_event_index(draft.state)?;
        let mut dice = dice_event_content(
            self.pkg,
            self.theme,
            draft.state,
            seq,
            &draft.current,
            self.detail,
            &group,
            false,
            0,
            dice_rewards.clone(),
            self.pool,
        )?;
        if self.theme == "rogue_2" {
            let id = format!("e_{seq}");
            let result = &mut dice["dice"]["result"];
            let roll = result["diceRoll"].i64_or_zero();
            let rewards = rolls::wish_rewards(
                draft.state,
                self.pkg,
                self.detail,
                &draft.current,
                &dice_rewards,
                roll,
                self.now,
                &id,
            );
            result["reward"] = json!(rewards);
            crate::ext::ext_set(
                draft.state,
                &["rlv2", "run", "wish", &id],
                json!(dice_rewards),
            )?;
        }
        if self.theme == "rogue_2"
            && dice["dice"]["result"]["diceRoll"].as_i64() == Some(1)
            && native_growth::run(draft.state, self.pkg, "rogue_2", Growth::WishReroll) > 0
        {
            let count = crate::rlv2::dice::projected_reroll_count(
                self.pkg,
                self.theme,
                &dice["dice"]["result"],
                1,
            )?;
            dice["dice"]["rerollCount"] = json!(count);
        }
        next.push(pending_event("DICE", seq, dice));
        self.append_scene(draft, next, &self.row.next_scene, seq + 1)
    }

    pub(super) fn story_roll(
        &self,
        draft: &mut ChoiceDraft<'_>,
        next: &mut Continuation,
        group: String,
        royal: Option<Vec<Value>>,
    ) -> RuleResult {
        let seq = next_event_index(draft.state)?;
        let mut dice = dice_event_content(
            self.pkg,
            self.theme,
            draft.state,
            seq,
            &draft.current,
            self.detail,
            &group,
            false,
            0,
            Vec::new(),
            self.pool,
        )?;
        let knight_dice = self.id == "choice_ro2_bossa1_2";
        let royal_scene = if let Some(royal_preview) = royal {
            Some(rolls::royal_roll(
                draft.state,
                self.pkg,
                self.detail,
                &draft.current,
                self.id,
                &format!("e_{seq}"),
                &mut dice["dice"]["result"],
                &royal_preview,
                &self.row.next_scene,
                self.now,
                self.pool,
            )?)
        } else {
            None
        };
        let story_scene = rolls::story_dice_route(
            draft.state,
            self.pkg,
            self.detail,
            self.id,
            &format!("e_{seq}"),
            &mut dice["dice"]["result"],
        )?;
        let next_scene = if let Some(scene) = royal_scene.as_deref().or(story_scene.as_deref()) {
            scene
        } else if knight_dice {
            if dice["dice"]["result"]["diceEventId"].as_str() == Some("rogue_2_diceEve_23") {
                dice["dice"]["result"]["reward"] = json!([
                    {"id":"rogue_2_relic_grace_83", "count":1}
                ]);
                "scene_ro2_bossa1_1"
            } else {
                "scene_ro2_bossa1_2"
            }
        } else {
            self.row.next_scene.as_str()
        };
        next.push(pending_event("DICE", seq, dice));
        self.append_scene(draft, next, next_scene, seq + 1)
    }
}
