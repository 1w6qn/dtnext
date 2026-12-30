// 只绑定已逐项核过的默认外观与 Modes/*/Body/Attack。包摘要不符时不得跨版本使用
// 动作别名、两个战斗方向的事件表位置或弹体 _logic 组件序号。
pub(super) struct Source {
    pub pack: &'static str,
    pub pack_sha: &'static str,
    pub art_sha: &'static str,
    pub event_tables: [usize; 2],
    pub attack: &'static [&'static str],
    pub slot: usize,
    pub begin: Option<&'static str>,
    pub active: &'static [&'static str],
    pub missiles: Option<Missiles>,
}

// 摘要已绑定的 class 114 对象序号及 _speed、_raiseHeight、_noRaiseHeightThreshold 字节位置。
pub(super) struct Missiles {
    pub normal: usize,
    pub active: usize,
    pub speed_offset: usize,
    pub arc_offsets: Option<(usize, usize)>,
}

pub(super) fn source(id: &str) -> Option<Source> {
    Some(match id {
        "char_264_f12yin" => Source {
            pack: "char_264_f12yin.67d791.ab",
            pack_sha: "6bcc94809e6074eb9de7d980ecad55f78210972c757accf6b8137b8bae213acd",
            art_sha: "03d6f07f24521ff07388ef7c3c52391ad30353cf5f57dd24ab53ab96d2ef6f6b",
            event_tables: [24008, 34062],
            attack: &["Attack_A", "Attack_B"],
            slot: 2,
            // skchr_f12yin_2 不播放 Begin，切换时直接换模式。
            begin: None,
            active: &["Skill_2_Loop"],
            missiles: None,
        },
        "char_1035_wisdel" => Source {
            pack: "char_1035_wisdel.112145.ab",
            pack_sha: "150d99bc4ff2f98dcc8d86c39db7d4a397d7d909e4cba2fadb17f6d591c3da53",
            art_sha: "a756d09d7772a580aedf86b5bfd5d85d9db333965dd6589a077e311f4846c5f0",
            event_tables: [72301, 48724],
            attack: &[
                "Attack_A",
                "Attack_B",
                "Attack_C",
                "Attack_Down_A",
                "Attack_Down_B",
                "Attack_Down_C",
            ],
            slot: 3,
            begin: Some("Skill_3_Begin"),
            active: &["Skill_3_Loop", "Skill_Down_3_Loop"],
            missiles: Some(Missiles {
                normal: 4265,
                active: 5040,
                speed_offset: 144,
                arc_offsets: None,
            }),
        },
        "char_4133_logos" => Source {
            pack: "char_4133_logos.82a509.ab",
            pack_sha: "0efcd2d09bd8e6786166dc65089ed859f634809f6cdb49e9531f15a7dc9cbc86",
            art_sha: "c0b7df453aa04abf1627da11e329bdc60cfb429d6abdf9b234924711f674c743",
            event_tables: [64281, 38767],
            attack: &["Attack_1", "Attack_2"],
            slot: 1,
            begin: Some("Skill_1_Begin"),
            active: &["Skill_1_Attack"],
            // Modes/S1 的主弹体。处决转移使用独立的 logos_s1_2。
            missiles: Some(Missiles {
                normal: 640,
                active: 8908,
                speed_offset: 144,
                arc_offsets: None,
            }),
        },
        "char_017_huang" => Source {
            pack: "char_017_huang.ee3215.ab",
            pack_sha: "58e53bb7afd4fcbc4b4e8244a93b5784b976e78ed67be49569f2409d3de5bfda",
            art_sha: "f0d3035a964b22308ee48d4b60c15161625c0bb4aa929580e359feb2af0f90e0",
            event_tables: [33981, 52226],
            attack: &["Attack", "Attack_Down"],
            slot: 2,
            // 本包 S2._animKey 为 Skill_1，不能按技能序号拼动作名。
            begin: Some("Skill_1_Begin"),
            active: &["Skill_1", "Skill_1_Down"],
            missiles: None,
        },
        "char_1016_agoat2" => Source {
            pack: "char_1016_agoat2.974530.ab",
            pack_sha: "641ee0a2858ce0b8584b5c982eedb98868ad5ba0a281fdb5a3d4481981806135",
            art_sha: "7d7ad4f1fc3715276a9f0ea65d188483615b8d21a76bc88b77f109e9606bc16e",
            event_tables: [26316, 38728],
            attack: &["Attack"],
            slot: 1,
            begin: Some("Skill_1_Begin"),
            active: &["Skill_1_Loop"],
            missiles: Some(Missiles {
                normal: 9620,
                active: 11386,
                speed_offset: 136,
                arc_offsets: Some((140, 156)),
            }),
        },
        _ => return None,
    })
}
