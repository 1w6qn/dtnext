use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use std::{
    fs::File,
    io::{BufRead, BufReader, Read},
    path::Path,
};

mod archives;
mod frames;
mod samples;
mod truth;

pub use archives::{archives, normalized_archives};
pub(crate) use frames::difference;

pub const FORMAT_HELP: &str = "\
标准记录 dtnext-frames-v1 为 UTF-8 JSONL。逐行写入 meta、从 0 连续的 frame、唯一的 end。
meta 需有 type、format、source（client 或 simulation）、client_version、fps=30、
phase=end_of_tick、start_tick=0、input_hash、identity、gaps（缺口字符串数组）、independent。
identity 含 release、package、version、stage、asset、level_hash、roster_hash、battle_seed（i32）、
context（对象）、可选 variant。release、package 和各 hash 为 SHA-256 十六进制。
模拟侧还需 identity.model、identity.spawn_clock、identity.finish_clock、dependencies 和 mechanisms 字符串数组。客户端不填写模型、时钟假设或动作索引摘要。
客户端参考不得携带模拟模型字段，另需 capture_id、clock=logic、partial=false，尾行另需 lost=0。来源由提供者声明。
客户端可选 evidence_role=calibration（校准）或 holdout（独立留出）。未注明仅作单局比对，机制验收只使用 holdout。
frame 含 tick、dp、lives、wave、spawned、kills、leaked、deaths、slots、devices、barriers、sealed_tiles、vents、explosions、projectiles、hostile_shots、redeployment、locked_cards、units、events、random。
units 按稳定顺序列出 id、kind、key、hp、position（[行,列] 或 null）及其余状态。保留原始浮点坐标 coordinates、计时器、阻挡、技力和状态变化字段，格式见 simulate --frames 输出。缺失字段不能以模拟值补齐。
单位与路障的 hp、事件中的 hp、previous_hp、伤害与治疗 amount、再生 delta 均用 JSON 数值，整值写整数，其余保留小数。再生 delta 可为负。逐字段精确比对，不设浮点容差。
events 按发生顺序列出带 kind 的对象，random 按抽取顺序列出结果对象，空数组也需显式记录。
end 含末帧 tick、frames、end（perfect/cleared/defeat/timeout/stalled）、expected、
spawned、kills、leaked、lives、deaths、dp、random_draws、complete。frame 和 end 还需 required_total、resolved_required、required_kills、unharmful_exits、civilian_casualties、civilian_life_lost。比对保留帧内顺序及扩展字段。";

struct Rows {
    reader: BufReader<File>,
    buffer: String,
    line: u64,
}

impl Rows {
    fn open(path: &Path) -> Result<Self> {
        let file = File::open(path).with_context(|| format!("无法读取 {}", path.display()))?;
        Ok(Self {
            reader: BufReader::new(file),
            buffer: String::new(),
            line: 0,
        })
    }

    fn read_line(&mut self) -> Result<bool> {
        self.buffer.clear();
        if self.reader.read_line(&mut self.buffer)? == 0 {
            return Ok(false);
        }
        self.line += 1;
        Ok(true)
    }

    fn next(&mut self) -> Result<Option<Value>> {
        if !self.read_line()? {
            return Ok(None);
        }
        let line = if self.line == 1 {
            self.buffer.trim_start_matches('\u{feff}')
        } else {
            &self.buffer
        };
        match serde_json::from_str(line) {
            Ok(value) => Ok(Some(value)),
            // 演习方案和作战归档也允许缩进的单个 JSON 对象。
            Err(error) if self.line == 1 && error.is_eof() => {
                let value: Value =
                    serde_json::from_reader(line.as_bytes().chain(&mut self.reader))?;
                ensure!(value.get("type").is_none(), "JSONL 每条记录必须独占一行");
                Ok(Some(value))
            }
            Err(error) => Err(error).with_context(|| format!("第 {} 行 JSON 无效", self.line)),
        }
    }
}

fn text(value: &Value) -> bool {
    value.as_str().is_some_and(|s| !s.trim().is_empty())
}

fn digest(value: &Value) -> bool {
    value
        .as_str()
        .is_some_and(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
}

pub fn audit(path: &Path) -> Result<Value> {
    if path.is_dir() {
        return truth::directory(path);
    }
    let mut rows = Rows::open(path)?;
    let first = rows.next()?.context("空记录")?;
    if first["format"] == "dtnext-frames-v1" {
        return Ok(frames::audit(first, rows));
    }
    if first["schemaVersion"] == 2 {
        return Ok(truth::inspect(first, rows));
    }
    ensure!(rows.next()?.is_none(), "单局 JSON 后存在额外记录");
    if first["format"] == "dtnext-practice-v1" {
        Ok(samples::practice(&first))
    } else if first["evidence"].is_object()
        && (first.get("battleReplay").is_some() || first["evidence"]["recording"].is_object())
    {
        Ok(samples::archive(&first))
    } else {
        bail!("无法识别战斗记录，支持 battle-truth v2、演习方案、作战归档及标准逐帧记录")
    }
}

pub fn compare(reference: &Path, simulation: &Path) -> Result<Value> {
    Ok(frames::compare(
        Rows::open(reference)?,
        Rows::open(simulation)?,
    ))
}
