use super::*;

#[cfg(windows)]
fn parse_hex(text: &str) -> Result<u64> {
    let trimmed = text.trim();
    let body = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
        .unwrap_or(trimmed);
    u64::from_str_radix(body, 16).with_context(|| format!("不是合法的十六进制数：{trimmed}"))
}

#[cfg(windows)]
fn parse_hex_bytes(text: &str) -> Result<Vec<u8>> {
    let cleaned: String = text
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '_' && *c != '-')
        .collect();
    if cleaned.len() % 2 != 0 {
        bail!("十六进制字节串长度必须是偶数：{text}");
    }
    let mut bytes = Vec::with_capacity(cleaned.len() / 2);
    for i in (0..cleaned.len()).step_by(2) {
        bytes.push(
            u8::from_str_radix(&cleaned[i..i + 2], 16)
                .with_context(|| format!("不是合法的十六进制字节：{}", &cleaned[i..i + 2]))?,
        );
    }
    Ok(bytes)
}

#[cfg(windows)]
fn hexdump(bytes: &[u8], address: u64) -> String {
    let mut out = String::new();
    for (row, chunk) in bytes.chunks(16).enumerate() {
        out.push_str(&format!("{:016x}  ", address + (row * 16) as u64));
        for (col, byte) in chunk.iter().enumerate() {
            if col == 8 {
                out.push(' ');
            }
            out.push_str(&format!("{byte:02x} "));
        }
        for col in chunk.len()..16 {
            if col == 8 {
                out.push(' ');
            }
            out.push_str("   ");
        }
        out.push(' ');
        for byte in chunk {
            out.push(if byte.is_ascii_graphic() || *byte == b' ' {
                *byte as char
            } else {
                '.'
            });
        }
        out.push('\n');
    }
    out
}

#[cfg(windows)]
pub(super) fn runtime_command(cli: Cli) -> Result<()> {
    let Command::Runtime {
        pid,
        module,
        rva,
        address,
        len,
        writable,
        write,
        object,
        field_class,
        field,
    } = &cli.command
    else {
        unreachable!("只在 Runtime 时调用");
    };
    if cli.json {
        bail!("runtime 仅提供文本输出，--json 适用于离线命令");
    }
    let writable = *writable || write.is_some();
    let process = il2cpp_metadata::ProcessMemory::open(*pid, writable)
        .with_context(|| format!("打开进程 {pid}"))?;

    let module_name = module.as_deref().unwrap_or("GameAssembly.dll").to_string();
    let resolve_module =
        |process: &il2cpp_metadata::ProcessMemory| -> Result<il2cpp_metadata::ProcessModule> {
            process
                .module_like(&module_name)
                .with_context(|| format!("进程 {pid} 里找不到模块 {module_name}"))
                .cloned()
        };

    // 模式 1：按字段名读写。需要 --dll 才能把字段偏移算出来。
    if let (Some(class), Some(field_name), Some(object)) =
        (field_class.as_deref(), field.as_deref(), object.as_deref())
    {
        let object = parse_hex(object)?;
        let dll = cli
            .dll
            .clone()
            .context("按字段读写需要 --dll <GameAssembly.dll> 来计算字段偏移")?;
        let metadata_path = resolve_metadata_path(cli.metadata.clone())?;
        let metadata = Metadata::open(&metadata_path)?;
        let pe = PeFile::open(&dll)?;
        let view = RuntimeView::open(&pe, &metadata)?;
        let ty = metadata
            .find_type(class)
            .with_context(|| format!("找不到类型 {class}"))?;
        let type_index = metadata
            .types()
            .iter()
            .position(|t| std::ptr::eq(t, ty))
            .context("类型下标")?;
        let field_index = metadata
            .fields_of(ty)
            .iter()
            .position(|f| metadata.field_name(f) == field_name)
            .with_context(|| format!("{class} 里没有字段 {field_name}"))?;
        let offset = view
            .field_offset(type_index, field_index)
            .with_context(|| format!("{class}::{field_name} 没有字段偏移"))?;

        if let Some(bytes) = write {
            let bytes = parse_hex_bytes(bytes)?;
            let written = process.write_field(object, offset, &bytes)?;
            println!(
                "写入 {class}::{field_name} @ object+{offset:#x}（{written} 字节）：{}",
                hexdump(&bytes, object + offset as u64).trim_end()
            );
            return Ok(());
        }

        let size = (*len).max(1);
        let bytes = process.read_field(object, offset, size)?;
        let owner_module = resolve_module(&process)?;
        println!(
            "{class}::{field_name}  object={object:#x}  offset={offset:#x}  module={} base={:#x}",
            owner_module.name, owner_module.base
        );
        if size == 4 {
            println!(
                "u32={}  i32={}  hex={:#010x}",
                u32::from_le_bytes(bytes[..4].try_into()?),
                i32::from_le_bytes(bytes[..4].try_into()?),
                u32::from_le_bytes(bytes[..4].try_into()?)
            );
        } else if size == 8 {
            let value = u64::from_le_bytes(bytes[..8].try_into()?);
            println!("u64={value}  hex={value:#018x}");
        }
        print!("{}", hexdump(&bytes, object + offset as u64));
        return Ok(());
    }

    // 模式 2：绝对地址或模块 RVA。
    let target = match (address.as_deref(), rva.as_deref()) {
        (Some(address), _) => parse_hex(address)?,
        (None, Some(rva)) => resolve_module(&process)?.base + parse_hex(rva)?,
        (None, None) => {
            println!("进程 {pid} 的模块（{} 个）：", process.modules().len());
            for m in process.modules() {
                println!("  {:#018x}  {:#010x}  {}", m.base, m.size, m.name);
            }
            return Ok(());
        }
    };

    if let Some(bytes) = write {
        let bytes = parse_hex_bytes(bytes)?;
        let written = process.write_at(target, &bytes)?;
        println!("写入 {written} 字节到 {target:#x}");
    }
    let bytes = process.read_at(target, *len)?;
    println!("目标 {target:#x}（pid {pid}）");
    print!("{}", hexdump(&bytes, target));
    Ok(())
}

#[cfg(not(windows))]
pub(super) fn runtime_command(_cli: Cli) -> Result<()> {
    bail!("runtime requires Windows; offline metadata and PE commands remain available")
}
