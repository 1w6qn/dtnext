//! 「调用原方法」用的迷你 x86-64 跳板。
//!
//! 入口替换需要覆盖方法开头至少 `min_len` 字节；要在桩里继续调原方法，就得先把
//! 被覆盖的指令搬到一块可执行内存（跳板），执行完再跳回原方法体。这里只实现
//! 常见函数序言的**长度解码 + 相对寻址重定位**，遇到不认识的指令直接报错，绝不
//! 猜测——猜错会把游戏进程踩崩。

use anyhow::{bail, Result};

/// 一条被搬走的指令。
struct Insn {
    /// 指令长度（含前缀/立即数/位移）。
    len: usize,
    /// 指令内 rel32 字段的偏移。
    rel32: Option<usize>,
    /// 指令内 rel8 字段的偏移。
    rel8: Option<usize>,
    /// 指令内 RIP 相对 disp32 字段的偏移。
    rip_disp32: Option<usize>,
}

/// 跳板字节 = 搬走的指令 + `jmp` 回原方法。
pub struct Trampoline {
    pub bytes: Vec<u8>,
    /// 从入口搬走了多少字节（入口补丁也要覆盖这么多）。
    pub consumed: usize,
}

/// 解码并搬运 `code[0..]` 的前若干条指令，直到至少覆盖 `min_len` 字节。
///
/// * `origin`：`code` 在原进程里的地址（重定位相对跳转/RIP 相对寻址用）。
/// * `trampoline_addr`：跳板缓冲区的地址。
pub fn relocate_prologue(
    code: &[u8],
    origin: usize,
    trampoline_addr: usize,
    min_len: usize,
) -> Result<Trampoline> {
    if code.len() < min_len {
        bail!("方法开头只有 {} 字节，不够覆盖 {min_len} 字节", code.len());
    }
    let mut consumed = 0usize;
    let mut out: Vec<u8> = Vec::with_capacity(min_len + 32);
    let mut instructions = Vec::new();
    let mut output_len = 0;
    while consumed < min_len {
        let insn = decode(code, consumed).map_err(|err| {
            anyhow::anyhow!("方法 {origin:#x}+{consumed:#x} 处的指令无法识别：{err}")
        })?;
        let len = insn.len;
        if len == 0 || consumed + len > code.len() {
            bail!("指令长度异常（{origin:#x}+{consumed:#x} → {len}）");
        }
        let expanded = insn.rel8.map_or(len, |off| {
            off - 1
                + if code[consumed + off - 1] == 0xEB {
                    5
                } else {
                    6
                }
        });
        instructions.push((consumed, output_len, expanded, insn));
        output_len += expanded;
        consumed += len;
    }
    // Remap internal targets after expanding short branches to rel32.
    let target = |address: i64| -> Result<i64> {
        if address >= origin as i64 && address < (origin + consumed) as i64 {
            let offset = address as usize - origin;
            let mapped = instructions
                .iter()
                .find(|(src, _, _, _)| *src == offset)
                .map(|(_, dest, _, _)| *dest)
                .ok_or_else(|| anyhow::anyhow!("跳转指向被覆盖指令的中间"))?;
            Ok((trampoline_addr + mapped) as i64)
        } else {
            Ok(address)
        }
    };
    for (src, at_out, expanded, insn) in &instructions {
        let (src, at_out, expanded) = (*src, *at_out, *expanded);
        let next_orig = (origin + src + insn.len) as i64;
        let next_out = (trampoline_addr + at_out + expanded) as i64;
        if let Some(off) = insn.rel8 {
            let op = code[src + off - 1];
            out.extend_from_slice(&code[src..src + off - 1]);
            let displacement_at = if op == 0xEB {
                out.push(0xE9);
                out.len()
            } else {
                out.extend_from_slice(&[0x0F, 0x80 + (op - 0x70)]);
                out.len()
            };
            out.extend_from_slice(&[0; 4]);
            let dest = target(next_orig + code[src + off] as i8 as i64)?;
            write_i32(&mut out, displacement_at, dest - next_out, origin, src)?;
            continue;
        }
        out.extend_from_slice(&code[src..src + insn.len]);
        if let Some(off) = insn.rel32 {
            let old = i32::from_le_bytes(code[src + off..src + off + 4].try_into().unwrap());
            let new = target(next_orig + old as i64)? - next_out;
            write_i32(&mut out, at_out + off, new, origin, src)?;
        }
        if let Some(off) = insn.rip_disp32 {
            let old = i32::from_le_bytes(code[src + off..src + off + 4].try_into().unwrap());
            let new = next_orig + old as i64 - next_out;
            write_i32(&mut out, at_out + off, new, origin, src)?;
        }
    }

    // `jmp qword ptr [rip+0]` + 绝对地址：跳回原方法体（origin+consumed）。
    out.extend_from_slice(&[0xFF, 0x25, 0x00, 0x00, 0x00, 0x00]);
    out.extend_from_slice(&((origin + consumed) as u64).to_le_bytes());

    Ok(Trampoline {
        bytes: out,
        consumed,
    })
}

fn write_i32(out: &mut [u8], at: usize, value: i64, origin: usize, at_src: usize) -> Result<()> {
    if value < i32::MIN as i64 || value > i32::MAX as i64 {
        bail!("相对寻址目标超出 32 位范围（{origin:#x}+{at_src:#x}）");
    }
    out[at..at + 4].copy_from_slice(&(value as i32).to_le_bytes());
    Ok(())
}

/// 解码 `code[at..]` 处的一条指令。
fn decode(code: &[u8], at: usize) -> Result<Insn> {
    if at >= code.len() {
        bail!("代码越界");
    }
    let mut i = at;
    // 前缀：操作数/地址/段/锁/REX。
    loop {
        match *code.get(i).ok_or_else(|| anyhow::anyhow!("前缀后越界"))? {
            0x66 | 0x67 | 0xF0 | 0xF2 | 0xF3 | 0x2E | 0x36 | 0x3E | 0x26 | 0x64 | 0x65 => i += 1,
            0x40..=0x4F => {
                i += 1;
                break;
            }
            _ => break,
        }
    }
    let op = *code.get(i).ok_or_else(|| anyhow::anyhow!("操作码越界"))?;
    let op_at = i;

    // 单字节、无操作数。
    if matches!(
        op,
        0x90..=0x99
            | 0x9C
            | 0x9D
            | 0xC3
            | 0xCB
            | 0xCC
            | 0xCD
            | 0xF4
            | 0xF5
            | 0xF8
            | 0xF9
            | 0xFC
            | 0xFD
    ) || (0x50..=0x5F).contains(&op)
        || (0xB0..=0xB7).contains(&op)
    {
        return Ok(insn(i + 1 - at));
    }
    // B8+rd：REX.W 时 imm64，否则 imm32。
    if (0xB8..=0xBF).contains(&op) {
        let rex_w = (at..op_at).any(|k| (0x48..=0x4F).contains(&code[k]));
        return Ok(insn(i + 1 + if rex_w { 8 } else { 4 } - at));
    }
    // rel8 短跳转 / push imm8。
    if (0x70..=0x7F).contains(&op) || op == 0xEB || op == 0x6A {
        let mut insn = insn(i + 2 - at);
        if op != 0x6A {
            insn.rel8 = Some(i + 1 - at);
        }
        return Ok(insn);
    }
    // rel32 跳转 / call / push imm32。
    if op == 0xE8 || op == 0xE9 || op == 0x68 {
        let mut insn = insn(i + 5 - at);
        if op != 0x68 {
            insn.rel32 = Some(i + 1 - at);
        }
        return Ok(insn);
    }
    // 0F 双字节操作码。
    if op == 0x0F {
        let op2 = *code
            .get(i + 1)
            .ok_or_else(|| anyhow::anyhow!("0F 后越界"))?;
        if (0x80..=0x8F).contains(&op2) {
            let mut insn = insn(i + 6 - at);
            insn.rel32 = Some(i + 2 - at);
            return Ok(insn);
        }
        if op2 == 0x1F
            || op2 == 0x05
            || op2 == 0x0B
            || op2 == 0x31
            || op2 == 0x10
            || op2 == 0x11
            || op2 == 0x28
            || op2 == 0x29
            || op2 == 0x6E
            || op2 == 0x6F
            || op2 == 0x7E
            || op2 == 0x7F
        {
            return decode_modrm(code, at, i + 2, 0);
        }
        bail!("不支持的 0F {op2:02X} 指令");
    }

    // 带 ModR/M 的常见指令（算术/移动/比较/移位/组）。
    let has_modrm = matches!(
        op,
        0x00..=0x03
            | 0x08..=0x0B
            | 0x10..=0x13
            | 0x18..=0x1B
            | 0x20..=0x23
            | 0x28..=0x2B
            | 0x30..=0x33
            | 0x38..=0x3B
            | 0x62..=0x63
            | 0x69
            | 0x6B
            | 0x80..=0x8F
            | 0xC0
            | 0xC1
            | 0xC6
            | 0xC7
            | 0xD0..=0xD3
            | 0xF6
            | 0xF7
            | 0xFE
            | 0xFF
    );
    if has_modrm {
        let imm = match op {
            0x80 | 0x82 | 0x83 | 0x6B | 0xC0 | 0xC1 | 0xC6 | 0xF6 => 1,
            0x69 | 0x81 | 0xC7 | 0xF7 => 4,
            _ => 0,
        };
        return decode_modrm(code, at, i + 1, imm);
    }

    bail!("不支持的操作码 {op:02X}（{at:#x}）");
}

fn insn(len: usize) -> Insn {
    Insn {
        len,
        rel32: None,
        rel8: None,
        rip_disp32: None,
    }
}

/// 解析从 `modrm_at` 开始的 ModR/M（含 SIB/位移）并返回整条指令长度。
fn decode_modrm(code: &[u8], at: usize, modrm_at: usize, imm: usize) -> Result<Insn> {
    let modrm = *code
        .get(modrm_at)
        .ok_or_else(|| anyhow::anyhow!("ModR/M 越界"))?;
    // 长度都按「相对指令起点」算：opcode 已经由调用方计入。
    let mut len = modrm_at - at + 1;
    let md = modrm >> 6;
    let rm = modrm & 7;
    let mut rip_disp32 = None;
    if md != 3 {
        if rm == 4 {
            // SIB 字节。
            code.get(modrm_at + 1)
                .ok_or_else(|| anyhow::anyhow!("SIB 越界"))?;
            len += 1;
        }
        match md {
            0 => {
                if rm == 5 {
                    rip_disp32 = Some(len);
                    len += 4;
                }
            }
            1 => len += 1,
            2 => len += 4,
            _ => {}
        }
    }
    Ok(Insn {
        len: len + imm,
        rel32: None,
        rel8: None,
        rip_disp32,
    })
}
