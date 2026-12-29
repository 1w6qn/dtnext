use super::*;

pub(super) struct ModuleScan {
    pub(super) modules: Vec<CodeGenModule>,
    pub(super) issues: Vec<ModuleIssue>,
}

const CODE_REGISTRATION_SIZE: usize = 128;

const MODULE_NAME_MAX: usize = 128;

/// 布局依据 Unity 2022/2023（metadata 29，x64）。`Il2CppCodeRegistration` 是
/// 「计数 + 指针」交替的 128 字节结构，最后的 `codeGenModulesCount/codeGenModules`
/// 指向按镜像排列的 `Il2CppCodeGenModule`（136 字节）指针数组。
pub fn discover_code(
    pe: &PeFile,
    metadata: &Metadata,
    _reg: &MetadataRegistration,
) -> Option<(CodeRegistration, Vec<CodeGenModule>)> {
    scan_code(pe, metadata).map(|(code, scan)| (code, scan.modules))
}

pub(super) fn scan_code(pe: &PeFile, metadata: &Metadata) -> Option<(CodeRegistration, ModuleScan)> {
    let image_names: Vec<String> = metadata
        .images()
        .iter()
        .map(|img| metadata.strings().get_lossy(img.name_index))
        .collect();
    let image_count = image_names.len() as u32;

    const COUNT_OFFSET: usize = 104;
    let last = pe.data().len().checked_sub(CODE_REGISTRATION_SIZE)?;
    let counts = &pe.data()[COUNT_OFFSET..last + COUNT_OFFSET + 8];
    for (word, chunk) in counts.chunks_exact(8).enumerate() {
        if chunk[..4] != image_count.to_le_bytes() {
            continue;
        }
        let offset = word * 8;
        let Some(code) = read_code_registration(pe, offset as u32, metadata) else {
            continue;
        };
        let Some(modules) = read_modules(pe, metadata, &code, &image_names) else {
            continue;
        };
        return Some((code, modules));
    }
    None
}

fn read_modules(
    pe: &PeFile,
    metadata: &Metadata,
    code: &CodeRegistration,
    image_names: &[String],
) -> Option<ModuleScan> {
    let mut modules = Vec::new();
    let mut issues = Vec::new();
    for slot in 0..code.code_gen_modules_count {
        match read_module(pe, metadata, code, slot) {
            Ok(module) => modules.push(module),
            Err(reason) => issues.push(ModuleIssue { slot, reason }),
        }
    }
    // 名称须双向唯一，错配会让整个镜像的方法指向别的模块。
    let mut counts = HashMap::new();
    for module in &modules {
        *counts.entry(module.name.clone()).or_insert(0usize) += 1;
    }
    for module in &mut modules {
        let mut matches = image_names
            .iter()
            .enumerate()
            .filter(|(_, name)| **name == module.name);
        let first = matches.next();
        if counts[&module.name] != 1 || matches.next().is_some() {
            issues.push(ModuleIssue {
                slot: module.slot,
                reason: "ambiguous_name",
            });
        } else if let Some((index, _)) = first {
            module.image_index = Some(index);
            if let Some(reason) = module.method_table_issue {
                issues.push(ModuleIssue {
                    slot: module.slot,
                    reason,
                });
            }
        } else {
            issues.push(ModuleIssue {
                slot: module.slot,
                reason: "image_missing",
            });
        }
    }
    if modules.iter().filter(|m| m.image_index.is_some()).count() * 2 < image_names.len() {
        return None;
    }
    modules.sort_by_key(|m| m.image_index.unwrap_or(usize::MAX));
    for (index, module) in modules.iter_mut().enumerate() {
        module.index = index;
    }
    issues.sort_by_key(|issue| issue.slot);
    Some(ModuleScan { modules, issues })
}

fn read_module(
    pe: &PeFile,
    metadata: &Metadata,
    code: &CodeRegistration,
    slot: u32,
) -> std::result::Result<CodeGenModule, &'static str> {
    let entry = slot
        .checked_mul(8)
        .and_then(|n| code.code_gen_modules_rva.checked_add(n))
        .ok_or("slot_overflow")?;
    let value = pe
        .read_pointer_at_rva(entry)
        .map_err(|_| "slot_unreadable")?;
    if value == 0 {
        return Err("empty_slot");
    }
    let rva = pe.pointer_to_rva(value).ok_or("module_outside_image")?;
    let file_offset = pe.rva_to_offset(rva).ok_or("module_unmapped")?;
    rva.checked_add(135).ok_or("module_overflow")?;
    let name_va = pe
        .read_pointer_at_rva(rva)
        .map_err(|_| "header_unreadable")?;
    let name_rva = pe.pointer_to_rva(name_va).ok_or("invalid_name_address")?;
    let name = pe
        .read_c_string_at_rva(name_rva, MODULE_NAME_MAX)
        .map_err(|_| "name_unreadable")?;
    // 编译器生成的镜像可能没有扩展名，须能在元数据中按原名核实。
    if name.is_empty()
        || !(name.ends_with(".dll")
            || name.ends_with(".exe")
            || metadata
                .images()
                .iter()
                .any(|img| metadata.string(img.name_index).ok() == Some(name.as_str())))
    {
        return Err("invalid_name");
    }
    let method_pointer_count = pe
        .read_u32_at_rva(rva + 8)
        .map_err(|_| "header_unreadable")?;
    if method_pointer_count as usize > metadata.methods().len() {
        return Err("invalid_method_count");
    }
    let method_pointers_rva = if method_pointer_count == 0 {
        0
    } else {
        let va = pe
            .read_pointer_at_rva(rva + 16)
            .map_err(|_| "header_unreadable")?;
        pe.pointer_to_rva(va).ok_or("method_table_unmapped")?
    };
    let invoker_indices_rva = ptr_rva(pe, rva + 40);
    let metadata_registration_rva = ptr_rva(pe, rva + 120);
    let code_registration_rva = ptr_rva(pe, rva + 128);

    // 抽样验证方法指针落在可执行区段。数组前部可能有成片的 0（被裁剪/由运行时
    // 填的方法），所以不能只看开头，按四分之一位置分散抽样。
    // 映射到零填充区的表在磁盘上没有数据，不能据此否定已经核实的镜像名。
    let method_table_issue = (method_pointer_count > 0
        && pe.rva_to_offset(method_pointers_rva).is_none())
    .then_some("method_table_not_file_backed");
    if method_pointer_count > 0 && method_table_issue.is_none() {
        let count = method_pointer_count as usize;
        let mut samples: Vec<_> = (0..count.min(4)).collect();
        for frac in [1usize, 2, 3] {
            samples.push(count * frac / 4);
        }
        if count > 4 {
            samples.extend([count - 1, count - 2, count - 3, count - 4]);
        }
        samples.sort_unstable();
        samples.dedup();
        let mut checked = 0;
        for index in samples {
            let address = (index as u32)
                .checked_mul(8)
                .and_then(|n| method_pointers_rva.checked_add(n))
                .ok_or("method_table_overflow")?;
            let value = pe
                .read_pointer_at_rva(address)
                .map_err(|_| "method_table_unreadable")?;
            if value == 0 {
                continue;
            }
            let fn_rva = pe.pointer_to_rva(value).ok_or("invalid_method_address")?;
            if !pe
                .sections()
                .iter()
                .any(|s| s.is_executable() && s.contains_rva(fn_rva))
            {
                return Err("non_executable_method");
            }
            checked += 1;
        }
        if checked == 0 && method_pointer_count > 4096 {
            return Err("no_sample_body");
        }
    }

    Ok(CodeGenModule {
        index: 0,
        slot,
        image_index: None,
        rva,
        file_offset,
        name,
        method_pointer_count,
        method_pointers_rva,
        method_table_issue,
        invoker_indices_rva,
        metadata_registration_rva,
        code_registration_rva,
    })
}

pub(super) fn ptr_rva(pe: &PeFile, offset: u32) -> Option<u32> {
    let va = pe.read_pointer_at_rva(offset).ok()?;
    if va == 0 {
        None
    } else {
        pe.pointer_to_rva(va)
    }
}

fn read_code_registration(
    pe: &PeFile,
    file_offset: u32,
    metadata: &Metadata,
) -> Option<CodeRegistration> {
    let rva = pe.file_offset_to_rva(file_offset as usize)?;
    if pe.read_at_rva(rva, CODE_REGISTRATION_SIZE).is_err() {
        return None;
    }
    let max_count = metadata.methods().len() as u32 + 1;
    let reverse_pinvoke_wrapper_count = pe.read_u32_at_rva(rva).ok()?;
    let generic_method_pointers_count = pe.read_u32_at_rva(rva + 16).ok()?;
    let invoker_pointers_count = pe.read_u32_at_rva(rva + 40).ok()?;
    let invoker_pointers_rva = ptr_rva(pe, rva + 48);
    let unresolved_virtual_call_count = pe.read_u32_at_rva(rva + 56).ok()?;
    let interop_data_count = pe.read_u32_at_rva(rva + 72).ok()?;
    let windows_runtime_factory_count = pe.read_u32_at_rva(rva + 88).ok()?;
    let code_gen_modules_count = pe.read_u32_at_rva(rva + 104).ok()?;
    let code_gen_modules_rva = ptr_rva(pe, rva + 112)?;
    if reverse_pinvoke_wrapper_count > max_count
        || generic_method_pointers_count > max_count
        || invoker_pointers_count > max_count
        || unresolved_virtual_call_count > max_count
        || interop_data_count > max_count
        || windows_runtime_factory_count > max_count
        || code_gen_modules_count == 0
        || code_gen_modules_count > metadata.images().len() as u32 * 2
    {
        return None;
    }
    if invoker_pointers_count > 0 && invoker_pointers_rva.is_none() {
        return None;
    }

    Some(CodeRegistration {
        rva,
        file_offset: file_offset as usize,
        reverse_pinvoke_wrapper_count,
        generic_method_pointers_count,
        invoker_pointers_count,
        invoker_pointers_rva: invoker_pointers_rva.unwrap_or(0),
        unresolved_virtual_call_count,
        interop_data_count,
        windows_runtime_factory_count,
        code_gen_modules_count,
        code_gen_modules_rva,
    })
}

pub fn find_code_registration(
    pe: &PeFile,
    metadata: &Metadata,
    reg: &MetadataRegistration,
) -> Result<CodeRegistration> {
    match discover_code(pe, metadata, reg) {
        Some((code, _)) => Ok(code),
        None => Err(Error::InvalidMetadataRegistration {
            offset: reg.rva as usize,
            reason: "找不到 Il2CppCodeRegistration（模块扫描失败）".to_string(),
        }),
    }
}
