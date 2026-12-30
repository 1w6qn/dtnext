use super::{Stage, Unit, World, effects, frames::Flag};
use serde::Serialize;

#[derive(Default, Clone, Debug, PartialEq, Serialize)]
pub(super) struct Song {
    pub attack_ratio: f32,
    pub defense_ratio: f32,
    pub attack: i32,
    pub defense: i32,
    pub hp: i32,
    pub block: i8,
    pub recovery: i64,
}

fn in_range(source: &Unit, target: &Unit) -> bool {
    target.hp > 0 && source.mask.has(target.pick.cell)
}

impl World {
    pub(super) fn refresh_bards(&mut self, s: &Stage) {
        if !self
            .units
            .iter()
            .any(|u| s.ops[u.pick.op].traits.bard.is_some())
        {
            return;
        }
        let mut songs = vec![Song::default(); self.units.len()];
        // 常驻百分比先作用于来源面板。鼓舞是最终加算，不能再反馈给吟游者。
        for (i, source) in self.units.iter().enumerate() {
            let Some(bard) = &s.ops[source.pick.op].traits.bard else {
                continue;
            };
            if source.hp <= 0 {
                continue;
            }
            self.triggered.add(Flag::Bard);
            let mut allies = 0;
            for (j, target) in self.units.iter().enumerate() {
                if in_range(source, target) {
                    allies += usize::from(i != j);
                    songs[j].attack_ratio += bard.attack_ratio;
                    songs[j].defense_ratio += bard.defense_ratio;
                }
            }
            if let Some((required, ratio)) = bard.allies_bonus
                && allies >= required
            {
                songs[i].attack_ratio += ratio;
            }
        }
        for (i, source) in self.units.iter().enumerate() {
            let op = &s.ops[source.pick.op];
            let Some(bard) = &op.traits.bard else {
                continue;
            };
            if source.hp <= 0 {
                continue;
            }
            let active = bard.inspire.filter(|_| self.tick < source.until);
            let tile = &s.board.tiles[usize::from(source.pick.cell)];
            let attack_bonus = source.attack_bonus
                + songs[i].attack_ratio
                + source.infection.map_or(0., |effect| effect.attack);
            let attack =
                (op.attack as f32 * (1. + op.talents.attack_ratio(attack_bonus))).round() as i32;
            let defense = ((op.defense + tile.terrain.defense) as f32
                * (1. + op.talents.defense_ratio(songs[i].defense_ratio))
                * if tile.corrosion { 0.5 } else { 1. })
            .round() as i32;
            let rate = effects::recovery_rate(attack, active.map_or(bard.recovery, |b| b.recovery));
            for (target, song) in self.units.iter().zip(&mut songs) {
                if !in_range(source, target) {
                    continue;
                }
                song.recovery += rate;
                let Some(buff) = active else { continue };
                song.block = song.block.saturating_add(buff.block);
                if s.ops[target.pick.op].traits.bard.is_some() {
                    continue;
                }
                song.attack = song
                    .attack
                    .max((attack as f32 * buff.attack).round() as i32);
                song.defense = song
                    .defense
                    .max((defense as f32 * buff.defense).round() as i32);
                song.hp = song.hp.max((source.max_hp as f32 * buff.hp).round() as i32);
            }
        }
        for (index, song) in songs.into_iter().enumerate() {
            if self.units[index].song == song {
                continue;
            }
            self.units[index].song = song;
            if self.units[index].hp <= 0 {
                continue;
            }
            self.refresh_bonuses(s, index);
            self.recalculate_block(s, index);
            let target = &self.units[index];
            record!(self.journal, "kind":"bard", "target":format!("a:{index}"),
                "song":target.song, "hp":target.hp, "max_hp":target.max_hp, "block":target.block);
        }
    }
}
