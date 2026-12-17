//! AAPCS64 trace wrappers. Dobby owns instruction relocation; these encoders
//! only generate new code, never copy or guess original ARM instructions.

const BTI_C: u32 = 0xd503245f;
const RET: u32 = 0xd65f03c0;
const FRAME: u32 = 224;

fn push(code: &mut Vec<u8>, instruction: u32) {
    code.extend_from_slice(&instruction.to_le_bytes());
}

fn pair(load: bool, vector: bool, first: u32, second: u32, offset: u32) -> u32 {
    let scale = if vector { 16 } else { 8 };
    let base = match (load, vector) {
        (false, false) => 0xa9000000,
        (true, false) => 0xa9400000,
        (false, true) => 0xad000000,
        (true, true) => 0xad400000,
    };
    base | ((offset / scale) << 15) | (second << 10) | (31 << 5) | first
}

fn literal(code: &mut Vec<u8>, register: u32) -> usize {
    let at = code.len();
    push(code, 0x58000000 | register);
    at
}

fn finish_literal(code: &mut Vec<u8>, at: usize, value: usize) {
    // Keep all embedded pointers naturally aligned.
    if code.len() % 8 != 0 {
        push(code, 0xd503201f);
    }
    let displacement = ((code.len() - at) / 4) as u32;
    let instruction = u32::from_le_bytes(code[at..at + 4].try_into().unwrap());
    code[at..at + 4].copy_from_slice(&(instruction | (displacement << 5)).to_le_bytes());
    code.extend_from_slice(&(value as u64).to_le_bytes());
}

/// A permanent gateway loads an atomic route with acquire ordering. Route 0
/// means Dobby is still publishing its trampoline, so concurrent callers wait
/// without entering partially initialized code. x16 is AAPCS64 scratch/IP0.
pub(crate) fn gateway(route: usize) -> Vec<u8> {
    let mut code = Vec::with_capacity(40);
    push(&mut code, BTI_C);
    let address = literal(&mut code, 16);
    // ldar x17,[x16]; cbz x17,.-4; br x17
    push(&mut code, 0xc8dffc00 | (16 << 5) | 17);
    push(&mut code, 0xb4000000 | (0x7ffff << 5) | 17);
    push(&mut code, 0xd61f0220);
    finish_literal(&mut code, address, route);
    code
}

/// Preserve all integer/vector argument registers, indirect-result x8, LR and
/// NZCV before invoking the scalar observation callback. The original sees
/// exactly its entry SP, including stack arguments. Replacement callbacks may
/// return a scalar in x0; the wrapper preserves that return when skipping the
/// original. Floating-point replacement returns are intentionally unsupported.
pub(crate) fn trace(callback: usize, trampoline: usize, call_original: bool) -> Vec<u8> {
    let mut code = Vec::with_capacity(192);
    push(&mut code, BTI_C);
    push(&mut code, 0xd10003ff | (FRAME << 10)); // sub sp,sp,#224
    for (a, b, at) in [(0, 1, 0), (2, 3, 16), (4, 5, 32), (6, 7, 48), (8, 30, 64)] {
        push(&mut code, pair(false, false, a, b, at));
    }
    for (a, b, at) in [(0, 1, 80), (2, 3, 112), (4, 5, 144), (6, 7, 176)] {
        push(&mut code, pair(false, true, a, b, at));
    }
    push(&mut code, 0xd53b4209); // mrs x9,nzcv
    push(&mut code, 0xf9000000 | (26 << 10) | (31 << 5) | 9); // str x9,[sp,#208]
    let callback_at = literal(&mut code, 16);
    push(&mut code, 0xd63f0200); // blr x16
    push(&mut code, 0xf9400000 | (26 << 10) | (31 << 5) | 9);
    push(&mut code, 0xd51b4209); // msr nzcv,x9
    for (a, b, at) in [(0, 1, 80), (2, 3, 112), (4, 5, 144), (6, 7, 176)] {
        push(&mut code, pair(true, true, a, b, at));
    }
    if call_original {
        push(&mut code, pair(true, false, 0, 1, 0));
    } else {
        push(&mut code, 0xf9400000 | (1 << 10) | (31 << 5) | 1); // ldr x1,[sp,#8]
    }
    for (a, b, at) in [(2, 3, 16), (4, 5, 32), (6, 7, 48), (8, 30, 64)] {
        push(&mut code, pair(true, false, a, b, at));
    }
    push(&mut code, 0x910003ff | (FRAME << 10)); // add sp,sp,#224
    let original_at = if call_original {
        let at = literal(&mut code, 16);
        push(&mut code, 0xd61f0200); // br x16; keep caller's LR
        Some(at)
    } else {
        push(&mut code, RET);
        None
    };
    finish_literal(&mut code, callback_at, callback);
    if let Some(at) = original_at {
        finish_literal(&mut code, at, trampoline);
    }
    code
}
