mod battle;

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::time::Duration;

use rand::{rngs::OsRng, seq::SliceRandom, RngCore};
use serde_json::{json, Value};
use tokio::sync::mpsc;
use tokio::time::Instant;

use crate::autochess::codec::{Frame, Writer};
use dtnext_rules::multiplay_verify2;

use super::wire::{self, Choice, Message};
use super::{seat_token, IDLE_TIMEOUT, MATCH_TIMEOUT};
pub(super) use battle::Scene;

pub(super) const PREPARE: i8 = 1;
const SHOW: i8 = 2;
const PICK: i8 = 3;
const SQUAD: i8 = 4;
const IN_BATTLE: i8 = 6;
const END: i8 = 7;
const ROOM_DURATION: Duration = Duration::from_secs(900);
const MATCH_PREPARATION: Duration = Duration::from_secs(120);

fn random_difficulty(profile: &Value, mode: &str) -> i8 {
    match profile["modeDifficulty"][mode].as_str() {
        Some("ORDINARY") => 1,
        Some("DIFFICULTY") => 2,
        Some("EXTREMELY") => 3,
        _ => 0,
    }
}

pub(super) struct Seat {
    pub id: u64,
    pub send: mpsc::Sender<Frame>,
}

impl Seat {
    pub fn send(&self, frame: Frame) -> io::Result<()> {
        self.send.try_send(frame).map_err(|_| wire::invalid())
    }
}

pub(super) struct Member {
    pub token: String,
    pub profile: Value,
    pub position: i8,
    pub seat: Option<Seat>,
    pub state: u8,
    pub likes: bool,
    pub prefer: Vec<Card>,
    pub backup: Vec<Card>,
    pub backup_overlap: Vec<i32>,
    pub temporary: Vec<Card>,
    pub selected: Vec<Card>,
    pub buff: String,
    squad_min: usize,
    squad_max: usize,
}

impl Member {
    fn new(profile: Value, position: i8, mode: &str, verify2: bool) -> Self {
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

    fn load(&mut self, mode: &str) {
        self.squad_min = self.profile["squadMin"].as_u64().unwrap_or(6).clamp(1, 12) as usize;
        self.squad_max = self.profile["modeSquadMax"][mode].as_u64().unwrap_or(10).clamp(self.squad_min as u64, 12) as usize;
        let squads = &self.profile["squads"];
        let mode = self.profile["modeSquads"][mode].as_str().unwrap_or(mode);
        let squad = &squads[mode];
        let squad = if squad.is_object() {
            squad
        } else if squads["prefer"].is_array() {
            squads
        } else {
            &Value::Null
        };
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
            self.prefer.extend(owned.drain(..owned.len().min(10)));
            self.backup.extend(owned.into_iter().take(20));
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

    fn send(&self, frame: Frame) {
        if let Some(seat) = &self.seat {
            let _ = seat.send(frame);
        }
    }

    fn candidates(&self) -> impl Iterator<Item = &Card> {
        self.prefer
            .iter()
            .chain(&self.backup)
            .chain(&self.temporary)
    }

    fn allocate_temporary(&mut self, reserved: &mut BTreeSet<String>) {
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

    fn select(&mut self, choices: &[Choice], exclude: &BTreeSet<String>) -> bool {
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

    fn has_valid_squad(&self) -> bool {
        (self.squad_min..=self.squad_max).contains(&self.selected.len())
    }

    fn remove_backup(&mut self, overlaps: impl Fn(&Card) -> bool) {
        self.backup.retain(|card| {
            if overlaps(card) {
                self.backup_overlap.push(card.id);
                return false;
            }
            true
        });
    }
}

#[derive(Clone, Debug)]
pub(super) struct Card {
    pub id: i32,
    pub inst_id: i32,
    pub char_id: String,
    pub level: i32,
    pub phase: i32,
    pub favor: i32,
    pub potential: i32,
    pub template: String,
    pub main_skill_level: i32,
    pub skills: Vec<(i32, i32)>,
    pub skill: i32,
    pub equip: String,
    pub equips: BTreeMap<String, (i32, i32, i32)>,
    pub skin: String,
}

impl Card {
    fn new(inst_id: i32, val: &Value, choice: &Value) -> Option<Self> {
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

    pub fn identity(&self, out: &mut Writer) -> io::Result<()> {
        out.write_i32(self.id)
            .write_i32(self.inst_id)
            .write_string2(&self.char_id)?
            .write_i32(self.level)
            .write_i32(self.phase)
            .write_i32(self.favor)
            .write_i32(self.potential);
        Ok(())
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

pub(super) struct Room {
    pub id: String,
    pub activity: String,
    pub address: String,
    pub owner: String,
    pub matching: bool,
    pub mentor: i64,
    pub mentor_uid: String,
    pub stages: BTreeMap<String, Vec<String>>,
    owner_stages: BTreeMap<String, Vec<String>>,
    pub mode: String,
    pub stage: String,
    pub random_stage: i8,
    pub position: i8,
    pub reverse: bool,
    pub phase: i8,
    pub deadline: i64,
    pub created: Instant,
    pub members: BTreeMap<String, Member>,
    pub scenes: Vec<Scene>,
    pub turn: Option<String>,
    pub picks: i8,
    pub pick_max: i8,
    pub must_pick: bool,
    pub disputed: BTreeSet<String>,
    pick_number: usize,
    pick_starts: usize,
    pick_deadline: Option<Instant>,
    pub pick_end: i64,
    preparation: Option<Instant>,
    last_presence: Instant,
    continued: BTreeSet<String>,
}

impl Room {
    pub fn new(
        uid: &str,
        activity: &str,
        address: String,
        profile: Value,
        stages: BTreeMap<String, Vec<String>>,
        matching: bool,
        mentor: i64,
        reverse: bool,
    ) -> Self {
        let (mode, stage) = stages
            .iter()
            .find_map(|(id, values)| values.first().map(|stage| (id.clone(), stage.clone())))
            .expect("validated multiplayer stage pool");
        let (mode, stage) = if activity == multiplay_verify2::ID {
            stages.get("mode_normal_ordinary").and_then(|pool| pool.choose(&mut OsRng))
                .map_or((mode, stage), |stage| ("mode_normal_ordinary".to_owned(), stage.clone()))
        } else {
            (mode, stage)
        };
        let random_stage = random_difficulty(&profile, &mode);
        let mut members = BTreeMap::new();
        members.insert(uid.to_owned(), Member::new(profile, 1, &mode, activity == multiplay_verify2::ID));
        let now = Instant::now();
        Self {
            id: dtnext_match::random_token()[..14].to_owned(),
            activity: activity.to_owned(),
            address,
            owner: uid.to_owned(),
            matching,
            mentor,
            mentor_uid: String::new(),
            owner_stages: stages.clone(),
            stages,
            mode,
            stage,
            random_stage,
            position: 0,
            reverse,
            phase: PREPARE,
            deadline: 0,
            created: now,
            members,
            scenes: Vec::new(),
            turn: None,
            picks: 0,
            pick_max: 0,
            must_pick: false,
            disputed: BTreeSet::new(),
            pick_number: 0,
            pick_starts: 0,
            pick_deadline: None,
            pick_end: 0,
            preparation: None,
            last_presence: now,
            continued: BTreeSet::new(),
        }
    }

    pub fn add(&mut self, uid: &str, profile: Value) {
        let position = 3 - self.members[&self.owner].position;
        let verify2 = self.verify2();
        self.members
            .insert(uid.to_owned(), Member::new(profile, position, &self.mode, verify2));
        self.last_presence = Instant::now();
    }

    pub fn pair(&mut self) {
        self.preparation = Some(Instant::now() + MATCH_PREPARATION);
    }

    pub fn team_info(&self, uid: &str) -> Value {
        json!({"teamId": self.id, "mentorUid": self.mentor_uid, "serverAddress": self.address, "serverToken":self.members[uid].token})
    }

    pub fn verify2(&self) -> bool {
        self.activity == multiplay_verify2::ID
    }

    pub fn set_random_difficulty(&mut self) {
        self.random_stage = random_difficulty(&self.members[&self.owner].profile, &self.mode);
    }

    pub fn restrict_stages(&mut self, partner_stages: &BTreeMap<String, Vec<String>>) -> bool {
        let shared: BTreeMap<String, Vec<String>> = self
            .owner_stages
            .iter()
            .filter_map(|(mode, stages)| {
                let available = partner_stages.get(mode)?;
                let shared: Vec<_> = stages
                    .iter()
                    .filter(|stage| available.contains(stage))
                    .cloned()
                    .collect();
                (!shared.is_empty()).then(|| (mode.clone(), shared))
            })
            .collect();
        let Some((mode, stages)) = shared.first_key_value() else {
            return false;
        };
        if !shared
            .get(&self.mode)
            .is_some_and(|pool| pool.contains(&self.stage))
        {
            self.mode.clone_from(mode);
            self.stage.clone_from(&stages[0]);
            self.random_stage = random_difficulty(&self.members[&self.owner].profile, mode);
        }
        self.stages = shared;
        true
    }

    pub fn active_scene(&self) -> Option<&Scene> {
        self.scenes.last().filter(|scene| !scene.ended())
    }

    fn broadcast(&self, frame: Frame) {
        for member in self.members.values() {
            member.send(frame.clone());
        }
    }

    pub(super) fn member_state_for(&self, viewer: &str, uid: &str, member: &Member) -> u8 {
        // The match result page lights up when it sees its partner as STAGE_NOTREADY.
        // Keep the viewer itself in IN_SETTLE until the room advances.
        if self.matching && self.phase == END && uid != viewer && self.continued.contains(uid) {
            return 0;
        }
        member.state
    }

    fn status(&self) -> io::Result<()> {
        for (uid, member) in &self.members {
            if member.seat.is_some() {
                member.send(wire::team_status(self, uid)?);
            }
        }
        Ok(())
    }

    pub fn connect_room(&mut self, uid: &str, token: &str, seat: Seat, now: i64) -> Option<()> {
        if self.matching && self.members.len() != 2 {
            return None;
        }
        let member = self.members.get_mut(uid)?;
        if member.token != token {
            return None;
        }
        seat.send(wire::team_join(0, now).ok()?).ok()?;
        member.seat = Some(seat);
        self.last_presence = Instant::now();
        if self.deadline == 0 {
            self.deadline =
                now + ROOM_DURATION.as_secs() as i64 - self.created.elapsed().as_secs() as i64;
        }
        if self.matching && self.phase == PREPARE && self.both_online() {
            self.start_show(now);
        }
        self.status().ok()
    }

    pub fn connect_scene(&mut self, uid: &str, token: &str, seat: Seat, now: i64) -> Option<()> {
        self.scenes.last_mut()?.connect(uid, token, seat, now)
    }

    pub fn disconnect(&mut self, uid: &str, id: u64, battle: bool) {
        if battle {
            for scene in &mut self.scenes {
                scene.disconnect(uid, id);
            }
            return;
        }
        if let Some(member) = self.members.get_mut(uid) {
            if member.seat.as_ref().is_some_and(|seat| seat.id == id) {
                member.seat = None;
                self.last_presence = Instant::now();
                let _ = self.status();
            }
        }
    }

    fn both_online(&self) -> bool {
        self.members.len() == 2 && self.members.values().all(|member| member.seat.is_some())
    }

    fn start_show(&mut self, now: i64) {
        self.phase = SHOW;
        if self.matching {
            let deadline = *self
                .preparation
                .get_or_insert_with(|| Instant::now() + MATCH_PREPARATION);
            self.deadline =
                now + deadline.saturating_duration_since(Instant::now()).as_secs() as i64;
        }
        for member in self.members.values_mut() {
            member.load(&self.mode);
            member.state = 2;
        }
    }

    fn start_picks(&mut self, now: i64) {
        self.phase = PICK;
        let mut players = self.members.values_mut();
        let (Some(a), Some(b)) = (players.next(), players.next()) else {
            return;
        };
        self.disputed = a
            .prefer
            .iter()
            .filter(|card| b.prefer.iter().any(|other| other.char_id == card.char_id))
            .map(|card| card.char_id.clone())
            .collect();
        let names_a: BTreeSet<_> = a.prefer.iter().map(|card| card.char_id.clone()).collect();
        let names_b: BTreeSet<_> = b.prefer.iter().map(|card| card.char_id.clone()).collect();
        a.remove_backup(|card| names_b.contains(&card.char_id));
        b.remove_backup(|card| names_a.contains(&card.char_id));
        a.state = 4;
        b.state = 4;
        self.pick_number = 0;
        self.picks = 0;
        self.must_pick = false;
        self.pick_starts = (OsRng.next_u32() % 2) as usize;
        self.set_turn(now);
    }

    fn set_turn(&mut self, now: i64) {
        const ROTATION: [usize; 4] = [0, 1, 1, 0];
        if self.disputed.is_empty() {
            self.begin_squad(now);
            return;
        }
        let side = self.pick_starts ^ ROTATION[self.pick_number % ROTATION.len()];
        self.turn = self.members.keys().nth(side).cloned();
        let consecutive = usize::from(
            side == (self.pick_starts ^ ROTATION[(self.pick_number + 1) % ROTATION.len()]),
        ) + 1;
        self.pick_max = consecutive.min(self.disputed.len()) as i8;
        self.picks = 0;
        self.pick_deadline = Some(Instant::now() + Duration::from_secs(20));
        self.pick_end = now + 20;
    }

    fn choose_card(&mut self, uid: &str, id: i32, skip: bool, now: i64) -> io::Result<()> {
        if self.turn.as_deref() != Some(uid) {
            return Ok(());
        }
        if skip && !self.must_pick && self.disputed.len() >= 2 {
            self.pick_number += (self.pick_max - self.picks).max(1) as usize;
            self.must_pick = true;
            self.set_turn(now);
            return self.status();
        }
        if self.take_pick(Some(id), now) {
            self.status()?;
        }
        Ok(())
    }

    fn take_pick(&mut self, requested: Option<i32>, now: i64) -> bool {
        let Some(uid) = self.turn.as_ref() else {
            return false;
        };
        let Some(card) = self.members.get(uid).and_then(|member| {
            member.prefer.iter().find(|card| {
                requested.is_none_or(|id| card.id == id) && self.disputed.contains(&card.char_id)
            })
        }) else {
            return false;
        };
        self.must_pick = false;
        let id = card.id;
        let char_id = card.char_id.clone();
        self.disputed.remove(&char_id);
        for (other, member) in &mut self.members {
            if other != uid {
                member.prefer.retain(|card| card.char_id != char_id);
            }
        }
        if let Some(member) = self.members.get(uid) {
            let mut out = Writer::new();
            out.write_i32(id);
            member.send(wire::frame(620, out));
        }
        self.pick_number += 1;
        self.picks += 1;
        if self.picks >= self.pick_max || self.disputed.is_empty() {
            self.set_turn(now);
        }
        true
    }

    fn begin_squad(&mut self, now: i64) {
        self.phase = SQUAD;
        self.turn = None;
        self.pick_deadline = None;
        self.pick_end = 0;
        self.deadline = if let Some(preparation) = self.preparation {
            now + preparation
                .saturating_duration_since(Instant::now())
                .as_secs() as i64
        } else {
            now + ROOM_DURATION
                .saturating_sub(self.created.elapsed())
                .as_secs() as i64
        };
        let verify2 = self.verify2();
        let mut players = self.members.values_mut();
        let (Some(a), Some(b)) = (players.next(), players.next()) else {
            return;
        };
        let shared: BTreeSet<_> = a
            .backup
            .iter()
            .filter(|card| b.backup.iter().any(|other| other.char_id == card.char_id))
            .map(|card| card.char_id.clone())
            .collect();
        let award_a: BTreeSet<_> = shared
            .iter()
            .filter(|_| OsRng.next_u32() % 2 == 0)
            .cloned()
            .collect();
        a.remove_backup(|card| shared.contains(&card.char_id) && !award_a.contains(&card.char_id));
        b.remove_backup(|card| award_a.contains(&card.char_id));
        for member in [&mut *a, &mut *b] {
            member.backup.shuffle(&mut OsRng);
            if verify2 || member.prefer.len() + member.backup.len() > member.squad_max {
                let remaining = if verify2 { member.squad_min } else { member.squad_max }
                    .saturating_sub(member.prefer.len());
                member.backup.truncate(member.backup.len().div_ceil(2).max(remaining));
            }
        }
        let mut reserved: BTreeSet<_> = a
            .candidates()
            .chain(b.candidates())
            .map(|card| card.char_id.clone())
            .collect();
        let allocation = if OsRng.next_u32() % 2 == 0 {
            [a, b]
        } else {
            [b, a]
        };
        for member in allocation {
            member.allocate_temporary(&mut reserved);
            member.selected = member.candidates().take(member.squad_max).cloned().collect();
        }
    }

    fn start_scene(&mut self, now: i64) -> io::Result<()> {
        if self.phase != SQUAD
            || self.active_scene().is_some()
            || !self.both_online()
            || self
                .members
                .values()
                .any(|member| !member.has_valid_squad())
        {
            return Ok(());
        }
        self.phase = IN_BATTLE;
        self.continued.clear();
        for member in self.members.values_mut() {
            member.state = 7;
            member.likes = false;
        }
        self.scenes.push(Scene::new(self, now));
        for (uid, member) in &self.members {
            member.send(wire::scene_ticket(self, uid)?);
        }
        self.status()
    }

    fn choose_stage(&mut self, random: i8, stage: &str) -> Option<()> {
        let profile = &self.members.get(&self.owner)?.profile;
        let (mode, selected) = if random == 0 {
            self.stages.iter().find_map(|(mode, pool)| {
                (pool.iter().any(|candidate| candidate == stage)
                    && profile["stageSelection"][mode]
                        .as_array()
                        .is_some_and(|allowed| allowed.iter().any(|candidate| candidate == stage)))
                .then(|| (mode.clone(), stage.to_owned()))
            })?
        } else {
            let pool: Vec<_> = self
                .stages
                .iter()
                .filter(|(mode, _)| random_difficulty(profile, mode) == random
                    && (!self.verify2() || mode.starts_with("mode_normal_")))
                .flat_map(|(mode, stages)| stages.iter().map(move |stage| (mode, stage)))
                .collect();
            let (mode, stage) = pool.choose(&mut OsRng)?;
            ((*mode).clone(), (*stage).clone())
        };
        self.mode = mode;
        self.stage = selected;
        self.random_stage = random;
        for member in self.members.values_mut() {
            member.load(&self.mode);
            member.state = 0;
        }
        Some(())
    }

    pub fn selectable_stages(&self) -> Vec<&str> {
        let Some(owner) = self.members.get(&self.owner) else {
            return Vec::new();
        };
        self.stages
            .iter()
            .flat_map(|(mode, eligible)| {
                owner.profile["stageSelection"][mode]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .filter(|stage| eligible.iter().any(|candidate| candidate == stage))
            })
            .collect()
    }

    fn remove(&mut self, uid: &str) {
        if uid == self.owner || self.matching || self.phase != PREPARE {
            for (other, member) in &self.members {
                if other != uid {
                    member.send(wire::number(618, 0));
                }
            }
            self.members.clear();
        } else {
            self.members.remove(uid);
            self.stages.clone_from(&self.owner_stages);
        }
    }

    pub fn team_message(&mut self, uid: &str, id: u64, msg: Message, now: i64) -> io::Result<()> {
        let member = self.members.get(uid).ok_or_else(wire::invalid)?;
        if !member.seat.as_ref().is_some_and(|seat| seat.id == id) {
            return Err(wire::invalid());
        }
        let is_owner = self.owner == uid;
        match msg {
            Message::Leave => {
                member.send(wire::empty(604));
                self.remove(uid);
            }
            Message::Kick(target)
                if self.phase == PREPARE && !self.matching && is_owner && target != uid =>
            {
                if let Some(target) = self.members.remove(&target) {
                    target.send(wire::number(618, 1));
                    self.stages.clone_from(&self.owner_stages);
                }
            }
            Message::Chat(theme, emoji)
                if self.phase != SHOW && theme.len() <= 128 && emoji.len() <= 128 =>
            {
                self.broadcast(wire::strings(616, &[uid, &theme, &emoji])?);
                return Ok(());
            }
            Message::Verify2Chat(op, emoji) if self.phase != SHOW && op == 1 && emoji.len() <= 128 => {
                let mut out = Writer::new();
                out.write_string2(uid)?.write_u8(op).write_string2(&emoji)?;
                self.broadcast(wire::frame(616, out));
                return Ok(());
            }
            Message::RoomReady(ready) if self.phase == PREPARE && !self.matching => {
                if is_owner
                    && ready
                    && self.both_online()
                    && self
                        .members
                        .iter()
                        .all(|(key, member)| key == uid || member.state == 1)
                {
                    self.start_show(now);
                } else if !is_owner {
                    self.members.get_mut(uid).unwrap().state = u8::from(ready);
                }
            }
            Message::ShowReady(ready) if self.phase == SHOW => {
                self.members.get_mut(uid).unwrap().state = if ready { 3 } else { 2 };
                if self.both_online() && self.members.values().all(|member| member.state == 3) {
                    self.start_picks(now);
                }
            }
            Message::Pick(card, skip) if self.phase == PICK => {
                return self.choose_card(uid, card, skip, now)
            }
            Message::Slot(card, selected) if self.phase == SQUAD => {
                if member.candidates().any(|candidate| candidate.id == card) {
                    let mut out = Writer::new();
                    out.write_i32(card).write_bool(selected);
                    member.send(wire::frame(636, out));
                }
                return Ok(());
            }
            Message::Confirm(cards, emergency) if self.phase == SQUAD => {
                let excluded = self
                    .members
                    .iter()
                    .filter(|(other, _)| other.as_str() != uid)
                    .flat_map(|(_, member)| member.selected.iter().map(|card| card.char_id.clone()))
                    .collect();
                let member = self.members.get_mut(uid).unwrap();
                if member.select(&cards, &excluded) {
                    member.send(wire::number(622, u8::from(emergency)));
                }
            }
            Message::SquadReady(ready) if self.phase == SQUAD => {
                let member = self.members.get_mut(uid).unwrap();
                if member.has_valid_squad() {
                    member.state = if ready { 6 } else { 5 };
                }
                if self.members.values().all(|member| member.state == 6) {
                    return self.start_scene(now);
                }
            }
            Message::ChooseStage(random, stage)
                if self.phase == PREPARE && is_owner && (0..=3).contains(&random) =>
            {
                if self.choose_stage(random, &stage).is_some() {
                    let mut out = Writer::new();
                    out.write_i8(random).write_string2(&self.stage)?;
                    if !self.verify2() {
                        self.broadcast(wire::frame(626, out));
                    }
                }
            }
            Message::ChoosePos(position)
                if self.phase == PREPARE && is_owner && (0..=2).contains(&position) =>
            {
                self.position = position;
                let side = if position == 0 {
                    (OsRng.next_u32() % 2) as i8 + 1
                } else {
                    position
                };
                for (uid, member) in &mut self.members {
                    member.position = if uid == &self.owner { side } else { 3 - side };
                }
            }
            Message::Reverse(reverse)
                if self.phase == PREPARE
                    && is_owner
                    && !self.matching
                    && (!reverse || member.profile["stageReverseUnlocked"] == true) =>
            {
                self.reverse = reverse;
                self.broadcast(wire::number(638, u8::from(reverse)));
            }
            Message::NameCard(target) => {
                if let Some(data) = self
                    .members
                    .get(&target)
                    .and_then(|member| member.profile.get("nameCard"))
                {
                    if let Ok(body) = serde_json::to_string(data) {
                        member.send(wire::strings(632, &[&body])?);
                    }
                }
                return Ok(());
            }
            Message::Like(target)
                if self.phase == END && target != uid && self.members.contains_key(&target) =>
            {
                if !member.likes {
                    self.members.get_mut(uid).unwrap().likes = true;
                    self.broadcast(wire::strings(640, &[&target])?);
                }
            }
            Message::Continue if self.phase == END && self.both_online() => {
                let first = self.continued.insert(uid.to_owned());
                self.try_continue(now);
                if first && self.matching && self.phase == END {
                    self.status()?;
                }
                return Ok(());
            }
            _ => return Ok(()),
        }
        self.status()
    }

    pub fn battle_message(
        &mut self,
        uid: &str,
        id: u64,
        message: Message,
        now: i64,
    ) -> io::Result<()> {
        let scene = self.scenes.last_mut().ok_or_else(wire::invalid)?;
        scene.handle(uid, id, message, now)?;
        self.battle_ended();
        Ok(())
    }

    fn battle_ended(&mut self) {
        if self.phase == IN_BATTLE && self.scenes.last().is_some_and(Scene::ended) {
            self.phase = END;
            self.last_presence = Instant::now();
            for member in self.members.values_mut() {
                member.state = 8;
            }
            let _ = self.status();
        }
    }

    fn try_continue(&mut self, now: i64) {
        if self.phase != END
            || !self.both_online()
            || self.members.keys().any(|uid| !self.continued.contains(uid))
            || self
                .scenes
                .last()
                .is_some_and(|scene| !scene.delivered_all())
        {
            return;
        }
        self.created = Instant::now();
        if self.matching {
            self.pair();
            self.start_show(now);
        } else {
            self.phase = PREPARE;
            self.deadline = now + ROOM_DURATION.as_secs() as i64;
            for member in self.members.values_mut() {
                member.state = 0;
            }
        }
        let _ = self.status();
    }

    pub fn tick(&mut self, now: i64) {
        if let Some(scene) = self.scenes.last_mut() {
            scene.tick(now);
        }
        self.battle_ended();
        self.scenes.retain(|scene| !scene.expired());
        if self.verify2() && self.phase == END && self.scenes.last().is_none_or(Scene::delivered_all) {
            if self.matching {
                self.members.clear();
            } else if self.created.elapsed() >= ROOM_DURATION {
                self.expire_room();
            } else {
                self.phase = PREPARE;
                self.deadline = now + ROOM_DURATION.saturating_sub(self.created.elapsed()).as_secs() as i64;
                for member in self.members.values_mut() {
                    member.load(&self.mode);
                    member.state = 0;
                }
                let _ = self.status();
            }
        }
        self.try_continue(now);
        if self.phase == PICK
            && self
                .pick_deadline
                .is_some_and(|deadline| deadline <= Instant::now())
        {
            if self.take_pick(None, now) {
                let _ = self.status();
            }
        }
        if self.matching
            && self.phase < IN_BATTLE
            && self
                .preparation
                .is_some_and(|deadline| deadline <= Instant::now())
        {
            // 总倒计时可能在展示或协调中结束。沿用已选结果和当前先后手，
            // 只补齐剩余轮次，不重置已确认的上阵阵容。
            if self.phase == SHOW {
                self.start_picks(now);
            }
            while self.phase == PICK && !self.disputed.is_empty() {
                if !self.take_pick(None, now) {
                    break;
                }
            }
            let _ = self.start_scene(now);
            if self.phase != IN_BATTLE {
                self.expire_room();
            }
        } else if !self.matching
            && self.phase < IN_BATTLE
            && self.created.elapsed() >= ROOM_DURATION
        {
            self.expire_room();
        }
    }

    fn expire_room(&mut self) {
        self.broadcast(wire::number(618, 2));
        self.members.clear();
    }

    pub fn keep(&self) -> bool {
        if !self.scenes.is_empty() {
            return true;
        }
        if self.verify2() && self.matching && self.members.len() == 1 {
            return self.created.elapsed() < MATCH_TIMEOUT + IDLE_TIMEOUT;
        }
        let idle_limit = if self.verify2() && !self.matching { ROOM_DURATION } else { IDLE_TIMEOUT };
        !self.members.is_empty()
            && !((self.matching
                && self.members.len() == 1
                && self.created.elapsed() >= MATCH_TIMEOUT)
                || (self.members.values().all(|member| member.seat.is_none())
                    && self.last_presence.elapsed() >= idle_limit)
                || (self.phase == END && self.last_presence.elapsed() >= IDLE_TIMEOUT))
    }

    pub fn remaining(&self) -> Option<Duration> {
        if self.matching && self.members.len() < 2 {
            return None;
        }
        let remaining = if let Some(scene) = self.active_scene() {
            scene.remaining()
        } else if self.phase == END {
            IDLE_TIMEOUT.saturating_sub(self.last_presence.elapsed())
        } else if let Some(deadline) = self.preparation {
            deadline.saturating_duration_since(Instant::now())
        } else {
            ROOM_DURATION.saturating_sub(self.created.elapsed())
        };
        (!remaining.is_zero()).then_some(remaining)
    }
}
