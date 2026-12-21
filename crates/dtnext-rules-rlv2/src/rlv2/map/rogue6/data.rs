//! 路标档案馆构造快照经 DoctorateTs 3ab8fff6 整理，保留模板顺序和 sourceId。

use super::*;

// 常规层和余径按列、行顺序分配随机节点。空格用 . 标记，o 表示无后继节点，
// >、v、+ 分别连接右、下、两个方向。每个节点先写向下的边，再写向右的边。
struct Grid {
    shape: (usize, usize),
    slots: [u16; 50],
    edges: [(u16, u16); 85],
    nodes: usize,
    links: usize,
}

impl Grid {
    const fn new<const W: usize, const H: usize>(rows: [&[u8; W]; H]) -> Self {
        let mut grid = Self {
            shape: (W, H),
            slots: [0; 50],
            edges: [(0, 0); 85],
            nodes: 0,
            links: 0,
        };
        let mut x = 0;
        while x < W {
            let mut y = 0;
            while y < H {
                let cell = rows[y][x];
                if cell != b'.' {
                    assert!(matches!(cell, b'o' | b'>' | b'v' | b'+'));
                    let id = (x * 100 + y) as u16;
                    grid.slots[grid.nodes] = id;
                    grid.nodes += 1;
                    if cell == b'v' || cell == b'+' {
                        assert!(rows[y + 1][x] != b'.');
                        grid.edges[grid.links] = (id, id + 1);
                        grid.links += 1;
                    }
                    if cell == b'>' || cell == b'+' {
                        assert!(rows[y][x + 1] != b'.');
                        grid.edges[grid.links] = (id, id + 100);
                        grid.links += 1;
                    }
                }
                y += 1;
            }
            x += 1;
        }
        grid
    }

    const fn slots(&'static self) -> &'static [u16] {
        self.slots.split_at(self.nodes).0
    }

    const fn edges(&'static self) -> &'static [(u16, u16)] {
        self.edges.split_at(self.links).0
    }
}

macro_rules! floor {
    ($id:literal, $source:literal, $start:literal, $ends:expr, $kind:ident, $fixed:expr;
     $($row:literal),+ $(,)?) => {{
        const GRID: Grid = Grid::new([$($row),+]);
        Rogue6Construction {
            id: $id, source_id: $source, grid_shape: GRID.shape,
            start: $start, terminals: $ends, terminal_type: $kind, fixed: $fixed,
            slots: GRID.slots(), edges: GRID.edges(),
            action: None, portal_families: &[],
        }
    }};
}

macro_rules! island {
    ($story:literal; $($row:literal),+) => {{
        const GRID: Grid = Grid::new([$($row),+]);
        SunsetConstruction { story: $story, slots: GRID.slots(), edges: GRID.edges() }
    }};
}

#[rustfmt::skip]
pub(super) static FLOOR_1: &[Rogue6Construction] = &[
    floor!("floor-1-single-exit", "F1-T01", 101, &[401], VISIBLE_END, &[(301, BATTLE_SHOP)];
        b".+>v.",
        b">+o+o",
        b".>>o.",
    ),
    floor!("floor-1-vertical-fork", "F1-T02", 201, &[2, 400], VISIBLE_END, &[(100, BATTLE_SHOP), (401, BATTLE_SHOP)];
        b".+v+o",
        b">vv+o",
        b">o>o.",
    ),
    floor!("floor-1-horizontal-fork", "F1-T03", 1, &[400, 402], VISIBLE_END, &[(301, BATTLE_SHOP)];
        b".>++o",
        b">>+v.",
        b".>>>o",
    ),
];

#[rustfmt::skip]
pub(super) static FLOOR_2: &[Rogue6Construction] = &[
    floor!("floor-2-03", "F2-T01", 102, &[200, 402], VISIBLE_END, &[];
        b"v+o+v",
        b"++>>v",
        b">++ov",
        b">>>>o",
    ),
    floor!("floor-2-02", "F2-T02", 103, &[100, 403], VISIBLE_END, &[];
        b"+ov+o",
        b">++>o",
        b"+v++v",
        b">>ooo",
    ),
    floor!("floor-2-07", "F2-T03", 403, &[101, 300], VISIBLE_END, &[];
        b"+>vv.",
        b">>vvv",
        b"+>+>v",
        b"o>>>o",
    ),
    floor!("floor-2-05", "F2-T04", 202, &[2, 400], VISIBLE_END, &[];
        b".+>>o",
        b"++>>v",
        b"v++>v",
        b">o>>o",
    ),
    floor!("floor-2-09", "F2-T05", 400, &[3, 403], VISIBLE_END, &[];
        b".>>+o",
        b"++++o",
        b"v>+>v",
        b"o>o>o",
    ),
    floor!("floor-2-06", "F2-T06", 200, &[2, 203], VISIBLE_END, &[];
        b"++>+o",
        b"v>v>v",
        b"o.++v",
        b".>>oo",
    ),
    floor!("floor-2-08", "F2-T07", 401, &[1, 103], VISIBLE_END, &[];
        b">+++v",
        b"+o+>v",
        b"o.v>v",
        b".>o.o",
    ),
    floor!("floor-2-10", "F2-T08", 400, &[203, 402], VISIBLE_END, &[];
        b">>++o",
        b">++>v",
        b".+v.o",
        b".o>o.",
    ),
    floor!("floor-2-01", "F2-T09", 3, &[200, 402], VISIBLE_END, &[];
        b"+>>v.",
        b"v.>v.",
        b"+>>+v",
        b">>>>o",
    ),
    floor!("floor-2-04", "F2-T10", 203, &[3, 401], VISIBLE_END, &[];
        b"+++>v",
        b"vv>+o",
        b"v++>v",
        b"ooo.o",
    ),
];

#[rustfmt::skip]
pub(super) static FLOOR_3: &[Rogue6Construction] = &[
    floor!("floor-3-01", "F3-T01", 2, &[502], BATTLE_BOSS, &[];
        b"..+v.v.",
        b".+v+>+v",
        b">v+>+>v",
        b".>+o>ov",
        b"..>>>>o",
    ),
    floor!("floor-3-02", "F3-T02", 2, &[602], BATTLE_BOSS, &[];
        b">>>+++v",
        b">++>>>v",
        b">vo..+v",
        b"v>>>+oo",
        b">>>>o..",
    ),
    floor!("floor-3-08", "F3-T03", 400, &[403], BATTLE_BOSS, &[];
        b".+++>+o",
        b">v+o.v.",
        b">++o+>v",
        b"+o>+v.v",
        b">>oo>oo",
    ),
    floor!("floor-3-09", "F3-T04", 504, &[201], BATTLE_BOSS, &[];
        b"v+>>o+v",
        b"+>+>++v",
        b">+>>ovv",
        b".o..+vo",
        b"..>>>o.",
    ),
    floor!("floor-3-05", "F3-T05", 304, &[300], BATTLE_BOSS, &[];
        b"+>>++>v",
        b"o>>>>vv",
        b"..>+>vo",
        b">++v.+v",
        b".>o>>>o",
    ),
    floor!("floor-3-04", "F3-T06", 101, &[502], BATTLE_BOSS, &[];
        b"..+ov..",
        b"+>++>>v",
        b">++v.>o",
        b".vv+>+v",
        b">>>o>oo",
    ),
    floor!("floor-3-03", "F3-T07", 103, &[401], BATTLE_BOSS, &[];
        b".>++>>o",
        b"v.+++v.",
        b">>>vv+v",
        b"+>+vv>v",
        b"o.o>o>o",
    ),
    floor!("floor-3-10", "F3-T08", 602, &[303], BATTLE_BOSS, &[];
        b"+>>++ov",
        b"v.v+>+o",
        b"+>+v.+o",
        b"+>oovv.",
        b">>>>>>o",
    ),
    floor!("floor-3-07", "F3-T09", 401, &[4], BATTLE_BOSS, &[];
        b".>>++ov",
        b"+>>++ov",
        b"o+>+>>v",
        b"+>+o.>o",
        b">>o....",
    ),
    floor!("floor-3-06", "F3-T10", 404, &[202], BATTLE_BOSS, &[];
        b"..>+v..",
        b"...+>v.",
        b"+>>v.+v",
        b"++>o>ov",
        b">>>>o>o",
    ),
];

#[rustfmt::skip]
pub(super) static FLOOR_4: &[Rogue6Construction] = &[
    floor!("floor-4-11", "F4-T01", 601, &[100, 203, 504], VISIBLE_END, &[];
        b"+>>v.v+v",
        b"+++>++vo",
        b"oov.ov>o",
        b".>o>+>v.",
        b"...>>>o.",
    ),
    floor!("floor-4-03", "F4-T02", 104, &[0, 400, 503], VISIBLE_END, &[];
        b"+>>v>v+v",
        b">+>+>>+v",
        b".v++>v+v",
        b">o+o.>vv",
        b".>o.>>oo",
    ),
    floor!("floor-4-05", "F4-T03", 303, &[200, 700, 703], VISIBLE_END, &[];
        b"++>+>>vv",
        b"+>o>v.>v",
        b">o++>>+o",
        b"..+>+>>o",
        b"..>oo...",
    ),
    floor!("floor-4-01", "F4-T04", 4, &[300, 604, 701], VISIBLE_END, &[];
        b"..>v+>ov",
        b"vv.>v.+o",
        b"vvv.>+>v",
        b"++>>+++v",
        b">>o>>>>o",
    ),
    floor!("floor-4-09", "F4-T05", 501, &[103, 400, 704], VISIBLE_END, &[];
        b"v.>v>>>v",
        b">+ov+>vv",
        b"v+v+v.+o",
        b">+v>v+o.",
        b".>>>>>>o",
    ),
    floor!("floor-4-06", "F4-T06", 403, &[101, 400, 701], VISIBLE_END, &[];
        b"....vv..",
        b".vv>>+vv",
        b">+>+>+>v",
        b".o.+>o+v",
        b"..>o>>oo",
    ),
    floor!("floor-4-07", "F4-T07", 402, &[0, 303, 702], VISIBLE_END, &[];
        b"v+ov>vv.",
        b">v.>>>vv",
        b">vv.>>vv",
        b".++vv.vv",
        b".o>>>>>o",
    ),
    floor!("floor-4-10", "F4-T08", 500, &[4, 604, 701], VISIBLE_END, &[];
        b"v...+o+v",
        b"+>+v+o+o",
        b"+>>+>>>o",
        b"v..++>>v",
        b"o.>>>>oo",
    ),
    floor!("floor-4-04", "F4-T09", 304, &[3, 602, 701], VISIBLE_END, &[];
        b".+v+>>>v",
        b".+>++v.o",
        b"+o.+>>o.",
        b"v>>+>>+o",
        b"o>>>>>o.",
    ),
    floor!("floor-4-08", "F4-T10", 401, &[0, 103, 700], VISIBLE_END, &[];
        b">>+>++vv",
        b">>>++>>v",
        b"..>>+o+v",
        b".>>+v.vo",
        b"..>oo.o.",
    ),
];

#[rustfmt::skip]
pub(super) static FLOOR_5: &[Rogue6Construction] = &[
    floor!("floor-5-10", "F5-T01", 904, &[203], BATTLE_BOSS, &[];
        b"..+>+o....",
        b">vvvvv.>v.",
        b".+o+>>v.>v",
        b"+>>>o+>+>v",
        b">>>>>>>>>o",
    ),
    floor!("floor-5-05", "F5-T02", 302, &[704], BATTLE_BOSS, &[];
        b".....+vv..",
        b"...+>ov++o",
        b".>+>++>++v",
        b"v.v.+o+>ov",
        b">>>>>>o>>o",
    ),
    floor!("floor-5-03", "F5-T03", 200, &[803], BATTLE_BOSS, &[];
        b"+>+>>>>>vv",
        b"v.v>v..>>v",
        b"v.>>>++>+v",
        b"+v.v.+o.>v",
        b">o.>>o>>>o",
    ),
    floor!("floor-5-01", "F5-T04", 1, &[502], BATTLE_BOSS, &[];
        b"..>>++>vv.",
        b">+>+oo.++o",
        b".o.+>>>++v",
        b".++>>+>ovo",
        b".oo>>o..o.",
    ),
    floor!("floor-5-02", "F5-T05", 200, &[504], BATTLE_BOSS, &[];
        b"..>++>+v.v",
        b">v.vv.v+>v",
        b".++ov>ov.v",
        b">+>>o+++oo",
        b">>o.>>o>>o",
    ),
    floor!("floor-5-09", "F5-T06", 704, &[402], BATTLE_BOSS, &[];
        b".+>>v.+>+o",
        b".+>>>vv.o.",
        b"+>vv>vvv.v",
        b"v.>v.++>+o",
        b">>>>>oo>o.",
    ),
    floor!("floor-5-04", "F5-T07", 200, &[801], BATTLE_BOSS, &[];
        b"..+>++>vvv",
        b"..v.>+>vvv",
        b"..>v.++>>v",
        b".v.++vo>>v",
        b">>>ooo>>>o",
    ),
    Rogue6Construction {
        id: "floor-5-08",
        source_id: "F5-T08",
        grid_shape: (9, 5),
        start: 601,
        terminals: &[204],
        terminal_type: BATTLE_BOSS,
        fixed: &[],
        slots: &[
            0, 1, 2, 100, 101, 102, 103, 104, 200, 201, 202, 203, 204, 300, 301, 302, 303, 304,
            400, 401, 402, 403, 500, 501, 502, 503, 600, 601, 602, 603, 604, 700, 701, 702, 703,
            704, 800, 802, 803, 804,
        ],
        edges: &[
            (0, 100), (1, 101), (2, 102), (100, 200), (101, 102), (101, 201), (102, 103),
            (102, 202), (103, 104), (200, 300), (201, 301), (202, 203), (202, 302), (203, 204),
            (300, 301), (300, 400), (301, 302), (302, 303), (303, 304), (400, 401), (400, 500),
            (401, 402), (402, 502), (402, 403), (403, 503), (500, 501), (500, 600), (501, 601),
            (502, 602), (600, 700), (602, 603), (603, 604), (603, 703), (604, 704), (700, 701),
            (700, 800), (701, 702), (702, 802), (703, 803), (704, 804), (802, 803), (803, 804),
        ],
        action: None,
        portal_families: &[],
    },
    floor!("floor-5-06", "F5-T09", 401, &[703], BATTLE_BOSS, &[];
        b"+>>>+++>>v",
        b"v.+>vv>o+v",
        b"+>v.+v.>ov",
        b">v>ov>+v>o",
        b".>>>o.o>o.",
    ),
    floor!("floor-5-07", "F5-T10", 504, &[501], BATTLE_BOSS, &[];
        b"v>v.vv++>v",
        b"+>>+v>vv.v",
        b"o.+vv.>v+o",
        b".+++>+++v.",
        b".>o>>>>o>o",
    ),
];

#[rustfmt::skip]
pub(super) static FLOOR_6: &[Rogue6Construction] = &[
    Rogue6Construction {
        id: "floor-6-01",
        source_id: "source-confluence-fixed",
        grid_shape: (6, 5),
        start: 2,
        terminals: &[302],
        terminal_type: BATTLE_BOSS,
        fixed: &[(102, STORY), (300, INCIDENT), (304, BATTLE_NORMAL), (502, BATTLE_SHOP)],
        slots: &[
            300, 201, 301, 401, 2, 102, 202, 302, 402, 502, 203, 303, 403, 304,
        ],
        edges: &[
            (300, 301), (201, 301), (201, 202), (301, 401), (301, 302), (401, 402), (2, 102),
            (102, 202), (202, 302), (202, 203), (302, 402), (302, 303), (402, 502), (402, 403),
            (203, 303), (303, 403), (303, 304),
        ],
        action: Some(5),
        portal_families: &[],
    },
];

// 路标档案馆「黑流树海地图规划」6.2；两块悬空区保留原始连线。
#[rustfmt::skip]
pub(super) static BLINDNESS: Rogue6Construction = Rogue6Construction {
    id: "floor-6-02",
    source_id: "maintainer-blindness-20261022",
    grid_shape: (5, 4),
    start: 203,
    terminals: &[201],
    terminal_type: BATTLE_BOSS,
    fixed: &[
        (0, INCIDENT), (1, BATTLE_ELITE), (3, BATTLE_NORMAL), (100, WISH),
        (300, BATTLE_SHOP), (400, BATTLE_ELITE), (403, BATTLE_NORMAL),
    ],
    slots: &[0, 1, 3, 100, 102, 103, 201, 202, 203, 300, 302, 303, 400, 401, 403],
    edges: &[
        (0, 1), (0, 100), (3, 103), (102, 103), (102, 202), (103, 203),
        (201, 202), (202, 203), (202, 302), (203, 303), (300, 400), (302, 303),
        (303, 403), (400, 401),
    ],
    action: Some(5),
    portal_families: &[],
};

pub(super) const BLINDNESS_DISTANCES: &[(i64, usize, usize)] = &[
    (BATTLE_NORMAL, 1, OPEN),
    (REST, 1, OPEN),
    (INCIDENT, 1, OPEN),
];

// 路标档案馆「黑流树海地图规划」S3.1–S5.5；节点 ID 为岛内局部坐标。
#[rustfmt::skip]
pub(super) const SUNSET: [&[SunsetConstruction]; 3] = [
    &[
        // S3.1
        island!(201; b"+>v", b">+o", b".o."),
        // S3.2
        island!(101; b"+>v", b"v>o", b">o."),
        // S3.3
        island!(201; b">v.", b">+o", b".o."),
    ],
    &[
        // S4.1
        island!(101; b"+v.", b"v+v", b">>o"),
        // S4.2
        island!(201; b"++v", b"ovv", b">>o"),
        // S4.3
        island!(202; b"+>o", b"++v", b"o>o"),
        // S4.4
        island!(201; b"+>v", b">+v", b".>o"),
    ],
    &[
        // S5.1
        island!(200; b"+>o", b"++v", b"o>o"),
        // S5.2
        island!(200; b">+v", b"++v", b">oo"),
        // S5.3
        island!(101; b"++v", b">+v", b">>o"),
        // S5.4
        island!(101; b"++v", b">vv", b">>o"),
        // S5.5
        island!(201; b"+vv", b"++o", b">>o"),
    ],
];

// 路标档案馆观察的固定配额；除命运所指固定在模板槽位，其余随机放置，空格补林间空地。
pub(super) const SUNSET_TYPES: [&[i64]; 3] = [
    &[BATTLE_NORMAL, BATTLE_ELITE, INCIDENT, REST, WISH],
    &[
        BATTLE_NORMAL,
        BATTLE_NORMAL,
        BATTLE_ELITE,
        INCIDENT,
        REST,
        WISH,
    ],
    &[
        BATTLE_NORMAL,
        BATTLE_ELITE,
        BATTLE_ELITE,
        INCIDENT,
        WISH,
        SACRIFICE,
        BATTLE_SHOP,
        DUEL,
    ],
];

// PRTS「区域 → 盲目者所见」：优先取下一层的余径版本。2.7.91 无 n/e_6_*_dlc1，
// 因此 V 层取实际存在的最高层 DLC1 池，不回退成常规终层关卡。
pub(super) const SUNSET_STAGE_TIERS: [usize; 3] = [4, 5, 5];

#[rustfmt::skip]
pub(super) static PORTALS: &[Rogue6Construction] = &[
    Rogue6Construction {
        id: "treehole-01",
        source_id: "utopia-red-construction-1",
        grid_shape: (7, 1),
        start: 300,
        terminals: &[],
        terminal_type: VISIBLE_END,
        fixed: &[],
        slots: &[
            0, 100, 200, 300, 400, 500, 600,
        ],
        edges: &[
            (0, 100), (100, 200), (200, 300), (300, 400), (400, 500), (500, 600),
        ],
        action: Some(2),
        portal_families: &[1, 2, 3, 4],
    },
    Rogue6Construction {
        id: "treehole-02",
        source_id: "utopia-red-construction-2",
        grid_shape: (4, 4),
        start: 303,
        terminals: &[],
        terminal_type: VISIBLE_END,
        fixed: &[],
        slots: &[
            300, 201, 301, 102, 202, 302, 3, 103, 203, 303,
        ],
        edges: &[
            (300, 301), (201, 301), (201, 202), (301, 302), (102, 202), (102, 103), (202, 302),
            (202, 203), (302, 303), (3, 103), (103, 203), (203, 303),
        ],
        action: Some(2),
        portal_families: &[1, 2, 3, 4],
    },
    Rogue6Construction {
        id: "treehole-03",
        source_id: "utopia-red-construction-3",
        grid_shape: (3, 3),
        start: 101,
        terminals: &[],
        terminal_type: VISIBLE_END,
        fixed: &[],
        slots: &[
            0, 100, 200, 1, 101, 201, 2, 102, 202,
        ],
        edges: &[
            (0, 100), (0, 1), (100, 200), (100, 101), (200, 201), (1, 101), (1, 2), (101, 201),
            (101, 102), (201, 202), (2, 102), (102, 202),
        ],
        action: Some(2),
        portal_families: &[1, 2, 3, 4],
    },
    Rogue6Construction {
        id: "treehole-04",
        source_id: "utopia-red-construction-4",
        grid_shape: (5, 3),
        start: 1,
        terminals: &[],
        terminal_type: VISIBLE_END,
        fixed: &[],
        slots: &[
            100, 200, 1, 101, 201, 301, 401, 102, 202,
        ],
        edges: &[
            (100, 200), (100, 101), (200, 201), (1, 101), (101, 201), (101, 102), (201, 301),
            (201, 202), (301, 401), (102, 202),
        ],
        action: Some(3),
        portal_families: &[1, 2, 3, 4],
    },
    Rogue6Construction {
        id: "treehole-05",
        source_id: "utopia-omniscient-blind-spot",
        grid_shape: (5, 4),
        start: 203,
        terminals: &[],
        terminal_type: VISIBLE_END,
        fixed: &[],
        slots: &[
            0, 100, 200, 300, 400, 1, 101, 201, 301, 401, 2, 102, 202, 302, 402, 203,
        ],
        edges: &[
            (0, 100), (0, 1), (100, 200), (100, 101), (200, 300), (200, 201), (300, 400),
            (300, 301), (400, 401), (1, 101), (1, 2), (101, 201), (101, 102), (201, 301),
            (201, 202), (301, 401), (301, 302), (401, 402), (2, 102), (102, 202), (202, 302),
            (202, 203), (302, 402),
        ],
        action: None,
        portal_families: &[5],
    },
    Rogue6Construction {
        id: "treehole-06",
        source_id: "utopia-undead-grudge",
        grid_shape: (5, 5),
        start: 0,
        terminals: &[],
        terminal_type: VISIBLE_END,
        fixed: &[(202, RESIDENT)],
        slots: &[
            0, 100, 200, 1, 101, 201, 301, 401, 2, 102, 202, 302, 402, 3, 103, 203, 303, 403, 104,
            204, 304, 404,
        ],
        edges: &[
            (0, 100), (0, 1), (100, 200), (100, 101), (200, 201), (1, 101), (1, 2), (101, 201),
            (101, 102), (201, 301), (201, 202), (301, 401), (301, 302), (401, 402), (2, 102),
            (2, 3), (102, 202), (102, 103), (202, 302), (202, 203), (302, 402), (302, 303),
            (402, 403), (3, 103), (103, 203), (103, 104), (203, 303), (203, 204), (303, 403),
            (303, 304), (403, 404), (104, 204), (204, 304), (304, 404),
        ],
        action: None,
        portal_families: &[6],
    },
    Rogue6Construction {
        id: "treehole-07",
        source_id: "utopia-originium-city",
        grid_shape: (5, 2),
        start: 1,
        terminals: &[],
        terminal_type: VISIBLE_END,
        fixed: &[(400, BATTLE_SHOP)],
        slots: &[
            0, 100, 200, 300, 400, 1, 101, 201, 301, 401,
        ],
        edges: &[
            (0, 100), (0, 1), (100, 200), (100, 101), (200, 300), (200, 201), (300, 400),
            (300, 301), (400, 401), (1, 101), (101, 201), (201, 301), (301, 401),
        ],
        action: None,
        portal_families: &[7],
    },
    Rogue6Construction {
        id: "treehole-08",
        source_id: "utopia-consumption-spiral",
        grid_shape: (6, 1),
        start: 0,
        terminals: &[],
        terminal_type: VISIBLE_END,
        fixed: &[],
        slots: &[
            0, 100, 200, 300, 400, 500,
        ],
        edges: &[
            (0, 100), (100, 200), (200, 300), (300, 400), (400, 500),
        ],
        action: None,
        portal_families: &[8],
    },
    Rogue6Construction {
        id: "treehole-09",
        source_id: "utopia-heart-link",
        grid_shape: (3, 3),
        start: 1,
        terminals: &[],
        terminal_type: VISIBLE_END,
        fixed: &[],
        slots: &[
            0, 100, 200, 1, 101, 201, 2, 102, 202,
        ],
        edges: &[
            (0, 100), (0, 1), (100, 200), (200, 201), (1, 101), (1, 2), (101, 201), (201, 202),
            (2, 102), (102, 202),
        ],
        action: None,
        portal_families: &[9],
    },
];

pub(super) const FLOORS: [&[Rogue6Construction]; 6] =
    [FLOOR_1, FLOOR_2, FLOOR_3, FLOOR_4, FLOOR_5, FLOOR_6];

// BLACKSTREAM_LAYER_TYPES × BLACKSTREAM_DISTANCE_RULES；未知距离不猜测。
// 起点、终点和命运节点不进入普通抽取。
type DistanceRule = (i64, usize, usize);
const OPEN: usize = usize::MAX;
pub(super) const DISTANCES: [&[DistanceRule]; 6] = [
    &[
        (BATTLE_SHOP, 2, 4),
        (SECRET_SHOP, 2, 4),
        (EMPTY_GLADE, 2, 4),
        (BATTLE_NORMAL, 1, 4),
        (BATTLE_ELITE, 2, 4),
        (INCIDENT, 2, 5),
        (WISH, 2, 5),
    ],
    &[
        (BATTLE_SHOP, 3, 5),
        (SECRET_SHOP, 2, 6),
        (EMPTY_GLADE, 2, 7),
        (BATTLE_NORMAL, 1, 7),
        (BATTLE_ELITE, 3, 7),
        (RESIDENT, 4, 6),
        (REST, 3, 5),
        (INCIDENT, 2, 7),
        (WISH, 4, 7),
        (SACRIFICE, 3, 5),
        (EXPEDITION, 2, 4),
        (EMERGENCY_AID, 2, 5),
        (RAIN_VIEW, 3, 6),
        (VISIBLE_PATH, 5, 6),
    ],
    &[
        (PORTAL, 5, 6),
        (DUEL, 2, 4),
        (BATTLE_SHOP, 3, 8),
        (SECRET_SHOP, 3, 6),
        (EMPTY_GLADE, 2, OPEN),
        (BATTLE_NORMAL, 1, OPEN),
        (BATTLE_ELITE, 3, OPEN),
        (REST, 3, 6),
        (INCIDENT, 1, OPEN),
        (WISH, 4, OPEN),
        (SACRIFICE, 3, 6),
        (EXPEDITION, 2, 4),
        (EMERGENCY_AID, 4, OPEN),
        (TUNNEL, 1, OPEN),
        (RAIN_VIEW, 4, 7),
    ],
    &[
        (PORTAL, 5, 8),
        (DUEL, 2, OPEN),
        (BATTLE_SHOP, 2, OPEN),
        (SECRET_SHOP, 2, 6),
        (EMPTY_GLADE, 1, OPEN),
        (BATTLE_NORMAL, 1, OPEN),
        (BATTLE_ELITE, 3, OPEN),
        (RESIDENT, 4, OPEN),
        (REST, 2, OPEN),
        (INCIDENT, 1, OPEN),
        (WISH, 4, OPEN),
        (SACRIFICE, 2, 4),
        (EXPEDITION, 2, 4),
        (EMERGENCY_AID, 2, 3),
        (TUNNEL, 1, OPEN),
        (RAIN_VIEW, 3, 8),
        (VISIBLE_PATH, 5, OPEN),
    ],
    &[
        (PORTAL, 5, 9),
        (DUEL, 2, OPEN),
        (BATTLE_SHOP, 2, OPEN),
        (SECRET_SHOP, 2, 6),
        (EMPTY_GLADE, 1, OPEN),
        (BATTLE_NORMAL, 1, OPEN),
        (BATTLE_ELITE, 3, OPEN),
        (RESIDENT, 4, OPEN),
        (REST, 2, OPEN),
        (INCIDENT, 1, OPEN),
        (WISH, 4, OPEN),
        (SACRIFICE, 2, 4),
        (EMERGENCY_AID, 2, 3),
        (TUNNEL, 1, OPEN),
        (RAIN_VIEW, 3, 8),
    ],
    &[
        (PORTAL, 3, 8),
        (DUEL, 2, 4),
        (BATTLE_SHOP, 1, OPEN),
        (SECRET_SHOP, 2, OPEN),
        (EMPTY_GLADE, 2, OPEN),
        (BATTLE_NORMAL, 1, OPEN),
        (BATTLE_ELITE, 3, OPEN),
        (REST, 2, OPEN),
        (INCIDENT, 1, OPEN),
        (WISH, 1, OPEN),
        (SACRIFICE, 2, OPEN),
        (EMERGENCY_AID, 3, 5),
        (TUNNEL, 1, OPEN),
        (RAIN_VIEW, 5, 8),
    ],
];

// BLACKSTREAM_COUNT_RULES 常规层 [最少, 最多]。"曲折密道"是 {0, 2}，成对分配。
// 第 VI 层没有独立数量列。
type CountRule = (i64, usize, usize);
pub(super) const COUNTS: [&[CountRule]; 5] = [
    &[
        (BATTLE_SHOP, 1, 2),
        (SECRET_SHOP, 0, 1),
        (EMPTY_GLADE, 0, 3),
        (BATTLE_NORMAL, 1, 5),
        (BATTLE_ELITE, 0, 1),
        (INCIDENT, 0, 2),
        (WISH, 0, 1),
    ],
    &[
        (BATTLE_SHOP, 0, 1),
        (SECRET_SHOP, 0, 1),
        (EMPTY_GLADE, 0, 7),
        (BATTLE_NORMAL, 1, 6),
        (BATTLE_ELITE, 0, 1),
        (RESIDENT, 0, 1),
        (REST, 0, 1),
        (INCIDENT, 0, 2),
        (WISH, 0, 1),
        (SACRIFICE, 0, 1),
        (EXPEDITION, 0, 1),
        (EMERGENCY_AID, 0, 1),
        (RAIN_VIEW, 0, 1),
        (VISIBLE_PATH, 0, 1),
    ],
    &[
        (BATTLE_SHOP, 0, 1),
        (SECRET_SHOP, 0, 1),
        (PORTAL, 0, 1),
        (DUEL, 0, 1),
        (EMPTY_GLADE, 5, 11),
        (BATTLE_NORMAL, 0, 4),
        (BATTLE_ELITE, 0, 3),
        (REST, 0, 2),
        (INCIDENT, 0, 3),
        (WISH, 0, 3),
        (SACRIFICE, 0, 1),
        (EXPEDITION, 0, 1),
        (EMERGENCY_AID, 0, 1),
        (TUNNEL, 0, 2),
        (RAIN_VIEW, 0, 1),
    ],
    &[
        (BATTLE_SHOP, 0, 2),
        (SECRET_SHOP, 0, 2),
        (PORTAL, 0, 1),
        (DUEL, 0, 2),
        (EMPTY_GLADE, 3, 13),
        (BATTLE_NORMAL, 0, 4),
        (BATTLE_ELITE, 0, 3),
        (RESIDENT, 0, 1),
        (REST, 0, 1),
        (INCIDENT, 0, 3),
        (WISH, 0, 2),
        (SACRIFICE, 0, 1),
        (EXPEDITION, 0, 1),
        (EMERGENCY_AID, 0, 1),
        (TUNNEL, 0, 2),
        (RAIN_VIEW, 1, 2),
        (VISIBLE_PATH, 0, 1),
    ],
    &[
        (BATTLE_SHOP, 0, 2),
        (SECRET_SHOP, 0, 2),
        (PORTAL, 0, 1),
        (DUEL, 0, 1),
        (EMPTY_GLADE, 10, 16),
        (BATTLE_NORMAL, 0, 5),
        (BATTLE_ELITE, 0, 5),
        (RESIDENT, 0, 1),
        (REST, 0, 2),
        (INCIDENT, 0, 4),
        (WISH, 0, 6),
        (SACRIFICE, 0, 2),
        (EMERGENCY_AID, 0, 1),
        (TUNNEL, 0, 2),
        (RAIN_VIEW, 1, 1),
    ],
];
