use super::*;

impl Member {
    pub(super) fn new(profile: Value, position: i8, mode: &str, verify2: bool) -> Self {
        let mut member = Self {
            token: seat_token(verify2),
            profile,
            position,
            seat: None,
            state: 0,
            likes: false,
            prefer: Vec::new(),
            backup: Vec::new(),
            backup_overlap: Vec::new(),
            temporary: Vec::new(),
            selected: Vec::new(),
            buff: String::new(),
            squad_min: 6,
            squad_max: 10,
        };
        member.load(mode);
        member
    }

    pub(super) fn load(&mut self, mode: &str) {
        self.squad_min = self.profile["squadMin"].as_u64().unwrap_or(6).clamp(1, 12) as usize;
        self.squad_max = self.profile["modeSquadMax"][mode].as_u64().unwrap_or(10).clamp(self.squad_min as u64, 12) as usize;
        let squads = &self.profile["squads"];
        let mode = self.profile["modeSquads"][mode].as_str().unwrap_or(mode);
        let squad = if squads["prefer"].is_array() { squads } else { &squads[mode] };
        let chars = &self.profile["characters"];
        self.prefer = load_cards(&squad["prefer"], chars, 10);
        self.backup = load_cards(&squad["backup"], chars, 20);
        if self.prefer.is_empty() && self.backup.is_empty() {
            let mut owned = chars
                .as_object()
                .into_iter()
                .flatten()
                .filter_map(|(id, value)| Card::new(id.parse().ok()?, value, &Value::Null))
                .collect::<Vec<_>>();
            owned.sort_by_key(|card| {
                (
                    std::cmp::Reverse(card.phase),
                    std::cmp::Reverse(card.level),
                    card.inst_id,
                )
            });
            let mut owned = owned.into_iter();
            self.prefer.extend(owned.by_ref().take(10));
            self.backup.extend(owned.take(20));
        }
        self.buff = squad["buffId"]
            .as_str()
            .or(self.profile["buffs"]["select"][mode].as_str())
            .or(self.profile["buffs"][mode].as_str())
            .unwrap_or_default()
            .to_owned();
        self.selected.clear();
        self.temporary.clear();
        self.backup_overlap.clear();
    }

    pub(super) fn send(&self, frame: impl Into<Packet>) {
        if let Some(seat) = &self.seat {
            let _ = seat.send(frame);
        }
    }

    pub(super) fn candidates(&self) -> impl Iterator<Item = &Card> {
        self.prefer
            .iter()
            .chain(&self.backup)
            .chain(&self.temporary)
    }

    pub(super) fn allocate_temporary(&mut self, reserved: &mut BTreeSet<String>) {
        let max = self.profile["tempCharMax"]
            .as_u64()
            .unwrap_or_default()
            .min(6) as usize;
        let owned = self.prefer.len() + self.backup.len();
        let count = 6_usize.saturating_sub(owned).max(2).min(max);
        if count == 0 {
            return;
        }
        let mut cards: Vec<_> = self.profile["tempChars"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(id, character)| {
                let id = id.parse::<i32>().ok()?;
                if id <= 0 || self.candidates().any(|card| card.id == id) {
                    return None;
                }
                Card::new(id, character, &Value::Null)
            })
            .collect();
        cards.shuffle(&mut OsRng);
        self.temporary = cards
            .into_iter()
            .filter(|card| reserved.insert(card.char_id.clone()))
            .take(count)
            .collect();
    }

    pub(super) fn select(&mut self, choices: &[Choice], exclude: &BTreeSet<String>) -> bool {
        if !(self.squad_min..=self.squad_max).contains(&choices.len()) {
            return false;
        }
        let mut unique = BTreeSet::new();
        let mut selected = Vec::with_capacity(choices.len());
        for choice in choices {
            let Some(mut card) = self.candidates().find(|c| c.id == choice.id).cloned() else {
                return false;
            };
            if exclude.contains(&card.char_id) || !unique.insert(card.char_id.clone()) {
                return false;
            }
            if choice.skill != -1
                && !card
                    .skills
                    .get(choice.skill as usize)
                    .is_some_and(|(unlock, _)| *unlock != 0)
            {
                return false;
            }
            if !choice.equip.is_empty()
                && !card
                    .equips
                    .get(&choice.equip)
                    .is_some_and(|(hidden, locked, _)| *hidden == 0 && *locked == 0)
            {
                return false;
            }
            card.skill = choice.skill;
            card.equip.clone_from(&choice.equip);
            selected.push(card);
        }
        self.selected = selected;
        self.state = 5;
        true
    }

    pub(super) fn has_valid_squad(&self) -> bool {
        (self.squad_min..=self.squad_max).contains(&self.selected.len())
    }

    pub(super) fn remove_backup(&mut self, overlaps: impl Fn(&Card) -> bool) {
        self.backup.retain(|card| {
            if overlaps(card) {
                self.backup_overlap.push(card.id);
                return false;
            }
            true
        });
    }
}

impl Card {
    pub(super) fn new(inst_id: i32, val: &Value, choice: &Value) -> Option<Self> {
        use wire::{number_field as num, string as str};
        let char_id = val["charId"].as_str()?;
        let template = choice["currentTmpl"]
            .as_str()
            .unwrap_or_else(|| str(val, "currentTmpl"));
        let template_data = val["tmpl"].get(template).unwrap_or(val);
        let choice = choice["tmpl"].get(template).unwrap_or(choice);
        let skills = template_data["skills"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|data| {
                (
                    i32::from(
                        data["unlock"]
                            .as_bool()
                            .unwrap_or_else(|| num(data, "unlock") != 0),
                    ),
                    num(data, "specializeLevel"),
                )
            })
            .collect();
        let equips = template_data["equip"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(key, data)| {
                let flag = |key| {
                    data[key]
                        .as_bool()
                        .map_or_else(|| num(data, key), i32::from)
                };
                (
                    key.clone(),
                    (flag("hide"), flag("locked"), num(data, "level")),
                )
            })
            .collect();
        Some(Self {
            id: choice["innerInstId"]
                .as_i64()
                .and_then(|value| value.try_into().ok())
                .filter(|value| *value > 0)
                .unwrap_or(inst_id),
            inst_id,
            char_id: char_id.to_owned(),
            level: num(val, "level"),
            phase: num(val, "evolvePhase"),
            favor: num(val, "favorPoint"),
            potential: num(val, "potentialRank"),
            template: template.to_owned(),
            main_skill_level: num(val, "mainSkillLvl"),
            skills,
            skill: choice["skillIndex"]
                .as_i64()
                .and_then(|value| value.try_into().ok())
                .or_else(|| {
                    template_data["defaultSkillIndex"]
                        .as_i64()
                        .and_then(|value| value.try_into().ok())
                })
                .unwrap_or(-1),
            equip: choice["currentEquip"]
                .as_str()
                .or(template_data["currentEquip"].as_str())
                .unwrap_or_default()
                .to_owned(),
            equips,
            skin: str(template_data, "skin").to_owned(),
        })
    }

    pub fn specialize(&self) -> i32 {
        self.skills
            .get(self.skill as usize)
            .map_or(0, |skill| skill.1)
    }

    pub fn equip_level(&self) -> i32 {
        self.equips.get(&self.equip).map_or(0, |equip| equip.2)
    }
}

fn load_cards(list: &Value, chars: &Value, limit: usize) -> Vec<Card> {
    let mut seen = BTreeSet::new();
    list.as_array()
        .into_iter()
        .flatten()
        .filter_map(|value| {
            let id = value
                .as_i64()
                .or(value["charInstId"].as_i64())?
                .try_into()
                .ok()?;
            let card = Card::new(id, &chars[id.to_string()], value)?;
            seen.insert(card.char_id.clone()).then_some(card)
        })
        .take(limit)
        .collect()
}
