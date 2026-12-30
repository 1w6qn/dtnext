// SplitMix64 用于搜索策略，和战斗内的随机流相互独立。
#[derive(Clone, Debug)]
pub(crate) struct Rng(pub u64);

impl Rng {
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    pub fn fraction(&mut self) -> f32 {
        (self.next() >> 40) as f32 / 16_777_216.
    }
}

// 同版客户端的 BattleRandomFactory 使用 LegacyRandom。55 项减法发生器的
// 两个游标相隔 31，不能用现代 System.Random 的兼容种子实现代替。
#[derive(Debug, Clone)]
pub(crate) struct BattleRng {
    table: [i32; 55],
    cursor: usize,
}

impl BattleRng {
    pub fn new(seed: i32) -> Self {
        let mut table = [0; 55];
        let mut prev = 161_803_398i32.wrapping_sub(seed.wrapping_abs());
        table[54] = prev;
        let mut cur = 1;
        for order in 1..55 {
            table[(order * 21) % 55 - 1] = cur;
            (prev, cur) = (cur, subtract(prev, cur));
        }
        for _ in 0..4 {
            for i in 0..55 {
                table[i] = subtract(table[i], table[(i + 31) % 55]);
            }
        }
        Self { table, cursor: 0 }
    }

    pub fn sample(&mut self) -> Sample {
        let i = self.cursor;
        self.table[i] = subtract(self.table[i], self.table[(i + 31) % 55]);
        self.cursor = (i + 1) % 55;
        Sample(self.table[i] as u32)
    }
}

fn subtract(a: i32, b: i32) -> i32 {
    let n = a.wrapping_sub(b);
    if n < 0 { n + i32::MAX } else { n }
}

#[derive(Clone, Copy, Debug, serde::Serialize)]
#[serde(transparent)]
pub(crate) struct Sample(pub u32);

impl Sample {
    pub const BOUND: u64 = i32::MAX as u64;

    fn fraction(self) -> f64 {
        f64::from(self.0) * (1.0 / i32::MAX as f64)
    }

    pub fn value(self) -> f32 {
        self.fraction() as f32
    }

    pub fn index(self, bound: u64) -> u64 {
        (self.fraction() * bound as f64) as u64
    }

    pub fn weighted(self, total: u64) -> u64 {
        ((self.value() * total as f32) as u64).min(total.saturating_sub(1))
    }
}
