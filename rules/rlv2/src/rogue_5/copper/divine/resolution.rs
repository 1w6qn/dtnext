use super::{Coins, Outcome};

pub(super) fn selector(choice: &str) -> Option<(&str, u16)> {
    let (family, id) = choice.strip_prefix("choice_ro5_")?.rsplit_once('_')?;
    let id = id.parse().ok()?;
    match (family, id) {
        ("sacrifice1", 8 | 32)
        | ("chest", 4 | 5)
        | ("double4b", 4)
        | ("heaven1", 7)
        | ("heaven3", 5)
        | ("heaven5", 1)
        | ("bat9", 3)
        | ("ent3", 3..=5 | 15..=17 | 27..=29 | 38 | 40 | 41)
        | ("res6", 5 | 8..=12 | 16..=18)
        | ("ticket", 2)
        | ("spband", 7 | 11 | 32 | 48 | 53 | 56)
        | ("spband1", 6 | 10 | 26 | 36)
        | ("trash0" | "trash1" | "trash2" | "trash3" | "trash4" | "trash5", 3 | 4)
        | ("lokk16" | "lokk26" | "lokk36" | "lokk46" | "lokk56", 5 | 6) => Some((family, id)),
        _ => None,
    }
}

pub(super) fn resolve(coin: &Coins, family: &str, id: u16, outcome: &mut Outcome) -> u16 {
    let mut draw = Draw { family, outcome };
    match (family, id) {
        ("double4b", 4) => draw.branch(coin.hazard > 0, 1, (4, &[5]), (6, &[])),
        ("bat9", 3) => draw.battle(coin),
        ("chest", 4 | 5) => draw.chest(coin, id),
        ("heaven1", 7) => draw.branch(coin.flower >= 2, 104, (4, &[8]), (4, &[9])),
        ("heaven3", 5) => draw.branch(coin.flower > 0, 102, (5, &[6]), (3, &[])),
        ("heaven5", 1) if coin.hazard > 0 => draw.follow(15, 3, &[4]),
        ("heaven5", 1) if coin.flower > 0 => draw.follow(16, 5, &[7]),
        ("heaven5", 1) => draw.follow(17, 7, &[8]),
        ("ent3", _) => draw.wager(coin, id),
        ("res6", _) => draw.rescue(coin, id),
        ("sacrifice1", 8) => draw.branch(coin.flower >= 3, 106, (10, &[9, 13]), (33, &[31])),
        ("sacrifice1", 32) => draw.branch(coin.hazard >= 3, 111, (31, &[29]), (33, &[31])),
        ("spband", 7) => draw.branch(coin.hazard >= 3, 113, (28, &[46]), (30, &[51])),
        ("spband1", 6) => draw.branch(coin.hazard >= 3, 113, (17, &[34]), (26, &[35])),
        ("ticket", 2) | ("spband", 11) | ("spband1", 10) => draw.ticket(coin),
        ("spband", 32) | ("spband1", 26) => draw.band_suits(coin),
        ("spband", 48) => draw.follow(124, 32, &[49, 50]),
        ("spband1", 36) => draw.follow(124, 28, &[37, 38]),
        ("spband", 53 | 56) => draw.uniform_suit(coin, id),
        _ if family.starts_with("lokk") => draw.trial(coin, id),
        _ => draw.direct_reward(coin, id),
    }
}

struct Draw<'a> {
    family: &'a str,
    outcome: &'a mut Outcome,
}

impl Draw<'_> {
    fn follow(&mut self, event: u16, scene: u16, options: &[u16]) -> u16 {
        let family = self.family;
        self.outcome.scene = format!("scene_ro5_{family}_{scene}");
        self.outcome.options = options
            .iter()
            .map(|index| format!("choice_ro5_{family}_{index}"))
            .collect();
        event
    }

    fn branch(
        &mut self,
        pass: bool,
        first: u16,
        success: (u16, &[u16]),
        failure: (u16, &[u16]),
    ) -> u16 {
        if pass {
            self.follow(first, success.0, success.1)
        } else {
            self.follow(first + 1, failure.0, failure.1)
        }
    }

    fn battle(&mut self, coin: &Coins) -> u16 {
        let (divine, scene, next) = match (coin.flower > 0, coin.hazard) {
            (false, 0) => (4, 4, 5),
            (true, 0) => (3, 3, 4),
            (true, 1) => (5, 5, 6),
            (false, 1) => (6, 6, 7),
            (true, _) => (52, 7, 8),
            (false, _) => (53, 8, 9),
        };
        self.follow(divine, scene, &[next])
    }

    fn chest(&mut self, coin: &Coins, id: u16) -> u16 {
        match id {
            4 if coin.flower > 0 => {
                self.outcome.relics = 2;
                self.follow(7, 4, &[7])
            }
            4 => self.follow(8, 6, &[6]),
            _ if coin.hazard > 0 => {
                self.outcome.relics = 1;
                self.outcome.rare = true;
                self.follow(9, 5, &[])
            }
            _ => self.follow(10, 6, &[6]),
        }
    }

    fn wager(&mut self, coin: &Coins, id: u16) -> u16 {
        match id {
            3 => self.branch(coin.balance > 0, 18, (3, &[6]), (4, &[7, 38])),
            4 => self.branch(coin.hazard >= 2, 20, (5, &[10, 11, 12]), (4, &[7, 38])),
            5 => self.branch(coin.flower >= 2, 22, (6, &[13]), (4, &[7, 38])),
            15 => self.branch(coin.balance > 0, 40, (11, &[18]), (12, &[19, 40])),
            16 => self.branch(coin.hazard >= 2, 42, (15, &[22, 23, 24]), (12, &[19, 40])),
            17 => self.branch(coin.flower >= 2, 44, (16, &[25]), (12, &[19, 40])),
            27 => self.branch(coin.balance > 0, 46, (18, &[30]), (19, &[31, 41])),
            28 => self.branch(coin.hazard >= 2, 48, (20, &[34, 35, 36]), (19, &[31, 41])),
            29 => self.branch(coin.flower >= 2, 50, (21, &[37]), (19, &[31, 41])),
            38 => self.branch(coin.balance >= 2, 96, (6, &[13]), (24, &[39])),
            40 => self.branch(coin.balance >= 2, 98, (16, &[25]), (24, &[39])),
            _ => self.branch(coin.balance >= 2, 100, (21, &[37]), (24, &[39])),
        }
    }

    fn rescue(&mut self, coin: &Coins, id: u16) -> u16 {
        match id {
            5 => self.branch(coin.flower > 0, 54, (4, &[6]), (7, &[13])),
            8 => self.branch(coin.balance >= 2, 56, (4, &[6]), (7, &[13])),
            9 => self.branch(coin.hazard > 0, 58, (4, &[6]), (7, &[13])),
            10 => self.branch(coin.flower > 0, 60, (8, &[14]), (7, &[13])),
            11 => self.branch(coin.balance >= 2, 62, (8, &[14]), (7, &[13])),
            12 => self.branch(coin.hazard > 0, 64, (8, &[14]), (7, &[13])),
            16 => self.branch(coin.flower > 0, 66, (9, &[19]), (7, &[13])),
            17 => self.branch(coin.balance >= 2, 68, (9, &[19]), (7, &[13])),
            _ => self.branch(coin.hazard > 0, 70, (9, &[19]), (7, &[13])),
        }
    }

    fn ticket(&mut self, coin: &Coins) -> u16 {
        let divine = if coin.hazard > 0 {
            1
        } else if coin.flower > 0 {
            0
        } else {
            2
        };
        let scenes: [(u16, &[u16]); 3] = match self.family {
            "ticket" => [(2, &[4]), (4, &[6]), (6, &[8])],
            "spband" => [(7, &[13, 15]), (9, &[15]), (10, &[16])],
            _ => [(6, &[12, 14]), (8, &[14]), (9, &[15])],
        };
        let (scene, options) = scenes[divine];
        let first = if self.family == "ticket" { 108 } else { 115 };
        self.follow(first + divine as u16, scene, options)
    }

    fn band_suits(&mut self, coin: &Coins) -> u16 {
        let (event, offset) = if coin.flower >= 3 {
            (118, 0)
        } else if coin.hazard >= 3 {
            (119, 0)
        } else if coin.flower >= 2 {
            (120, 1)
        } else if coin.hazard >= 2 {
            (121, 1)
        } else if coin.balance >= 2 {
            (122, 1)
        } else {
            (123, 2)
        };
        let (scene, base) = if self.family == "spband" {
            (22, 36)
        } else {
            (20, 30)
        };
        self.follow(event, scene, &[base + offset])
    }

    fn uniform_suit(&mut self, coin: &Coins, id: u16) -> u16 {
        let suit = [(coin.flower, 0), (coin.hazard, 1), (coin.balance, 2)]
            .into_iter()
            .find_map(|(count, suit)| (count >= 3).then_some(suit));
        match (id, suit) {
            (53, Some(suit)) => self.follow(125 + suit, 37, &[54]),
            (53, None) => self.follow(128, 37, &[55]),
            (_, Some(suit)) => self.follow(129 + suit, 40, &[57]),
            (_, None) => self.follow(132, 40, &[55]),
        }
    }

    fn trial(&mut self, coin: &Coins, id: u16) -> u16 {
        let tier = self.family.as_bytes()[4] as u16 - b'1' as u16;
        let first = if tier == 0 { 11 } else { 24 + 4 * (tier - 1) };
        if id == 5 {
            self.branch(coin.flower > 0, first, (4, &[7]), (6, &[10]))
        } else {
            self.branch(
                coin.hazard > 0,
                first + 2 * (id - 5),
                (5, &[8, 9]),
                (6, &[10]),
            )
        }
    }

    fn direct_reward(&mut self, coin: &Coins, id: u16) -> u16 {
        let pass = if id == 3 {
            coin.flower > 0
        } else {
            coin.hazard > 0
        };
        let tier = self.family.as_bytes()[5] as u16 - b'0' as u16;
        self.branch(pass, 72 + 4 * tier + 2 * (id - 3), (3, &[]), (4, &[]))
    }
}
