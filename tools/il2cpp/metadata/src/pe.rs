//! 最小 PE 解析：只做 IL2CPP 绑定需要的事。
//!
//! `GameAssembly.dll` 是 Windows x64 PE。要在磁盘上定位
//! `Il2CppMetadataRegistration`，需要：
//!
//! * 区段表（文件偏移 ↔ RVA 映射）；
//! * `ImageBase`（文件里的数据指针是「首选基址 + RVA」，需要减回去）；
//! * 按 RVA/文件偏移读 u32/u64/字节；
//! * 导出表（`GameAssembly.dll` 导出 `il2cpp_*` C API，进程内桥按名字取地址）。
//!
//! 这里不解析导入表、重定位表、TLS——当前阶段用不到。

use crate::error::{Error, Result};
use std::path::Path;

/// PE 文件里的一个区段。
#[derive(Debug, Clone)]
pub struct PeSection {
    /// 区段名（8 字节 ASCII，去掉尾部 `\0`）。
    pub name: String,
    /// 内存中的虚拟地址（RVA）。
    pub virtual_address: u32,
    /// 内存中的大小（可能大于文件中的原始大小）。
    pub virtual_size: u32,
    /// 文件中的原始偏移。
    pub raw_offset: u32,
    /// 文件中的原始大小。
    pub raw_size: u32,
    /// 区段属性。
    pub characteristics: u32,
}

impl PeSection {
    /// 区段在内存里的结束 RVA（按虚拟大小）。
    pub fn virtual_end(&self) -> u32 {
        self.virtual_address.saturating_add(self.virtual_size)
    }

    /// 是否包含某个 RVA。
    pub fn contains_rva(&self, rva: u32) -> bool {
        rva >= self.virtual_address && rva < self.virtual_end()
    }

    /// 是否可写（`IMAGE_SCN_MEM_WRITE = 0x8000_0000`）。
    pub fn is_writable(&self) -> bool {
        self.characteristics & 0x8000_0000 != 0
    }

    /// 是否有可执行代码（`IMAGE_SCN_MEM_EXECUTE = 0x2000_0000`）。
    pub fn is_executable(&self) -> bool {
        self.characteristics & 0x2000_0000 != 0
    }
}

/// 解析后的 PE 文件。
#[derive(Debug)]
pub struct PeFile {
    data: Vec<u8>,
    image_base: u64,
    is_64: bool,
    sections: Vec<PeSection>,
    export_dir: Option<(u32, u32)>,
}

/// PE 导出表里的一项。
#[derive(Debug, Clone, serde::Serialize)]
pub struct PeExport {
    /// 导出名（按序号导出的项没有名字，此处为空串）。
    pub name: String,
    /// 导出地址（RVA；转发器时是转发字符串的 RVA）。
    pub rva: u32,
    /// 导出序号。
    pub ordinal: u32,
    /// 转发目标（`KERNEL32.Sleep` 这种），普通导出为 `None`。
    pub forwarder: Option<String>,
}

impl PeFile {
    /// 从磁盘读取并解析。
    pub fn open(path: impl AsRef<Path>) -> Result<PeFile> {
        let path = path.as_ref();
        let data = std::fs::read(path).map_err(|source| Error::Io {
            path: path.display().to_string(),
            source,
        })?;
        Self::from_bytes(data)
    }

    /// 从内存字节解析。
    pub fn from_bytes(data: Vec<u8>) -> Result<PeFile> {
        if data.len() < 0x40 || &data[0..2] != b"MZ" {
            return Err(Error::BadPe {
                reason: "缺少 MZ 头".into(),
            });
        }
        let e_lfanew = u32_at(&data, 0x3c)? as usize;
        if e_lfanew
            .checked_add(24)
            .map_or(true, |end| end > data.len())
        {
            return Err(Error::BadPe {
                reason: format!("e_lfanew={e_lfanew:#x} 越界"),
            });
        }
        if &data[e_lfanew..e_lfanew + 4] != b"PE\0\0" {
            return Err(Error::BadPe {
                reason: "缺少 PE 签名".into(),
            });
        }
        let coff = e_lfanew + 4;
        let section_count = u16_at(&data, coff + 2)? as usize;
        let optional_size = u16_at(&data, coff + 16)? as usize;
        let optional = coff + 20;
        if optional + optional_size > data.len() {
            return Err(Error::BadPe {
                reason: "可选头越界".into(),
            });
        }
        let magic = u16_at(&data, optional)?;
        let (is_64, image_base) = match magic {
            0x20b => (true, u64_at(&data, optional + 24)?),
            0x10b => (false, u32_at(&data, optional + 28)? as u64),
            other => {
                return Err(Error::BadPe {
                    reason: format!("未知的可选头 magic {other:#x}"),
                })
            }
        };

        let section_table = optional + optional_size;
        let mut sections = Vec::with_capacity(section_count);
        for i in 0..section_count {
            let base = section_table + i * 40;
            if base + 40 > data.len() {
                return Err(Error::BadPe {
                    reason: "区段表越界".into(),
                });
            }
            let raw_name = &data[base..base + 8];
            let name_len = raw_name.iter().position(|b| *b == 0).unwrap_or(8);
            let name = String::from_utf8_lossy(&raw_name[..name_len]).into_owned();
            sections.push(PeSection {
                name,
                virtual_size: u32_at(&data, base + 8)?,
                virtual_address: u32_at(&data, base + 12)?,
                raw_size: u32_at(&data, base + 16)?,
                raw_offset: u32_at(&data, base + 20)?,
                characteristics: u32_at(&data, base + 36)?,
            });
        }

        // 数据目录 0 = 导出表。可选头太短或数量为 0 时视为没有导出表。
        let data_dir = optional + if is_64 { 112 } else { 96 };
        let export_dir = if data_dir + 8 <= optional + optional_size {
            let count_off = optional + if is_64 { 108 } else { 92 };
            let dir_count = u32_at(&data, count_off).unwrap_or(0);
            if dir_count >= 1 {
                let rva = u32_at(&data, data_dir)?;
                let size = u32_at(&data, data_dir + 4)?;
                (rva != 0).then_some((rva, size))
            } else {
                None
            }
        } else {
            None
        };

        Ok(PeFile {
            data,
            image_base,
            is_64,
            sections,
            export_dir,
        })
    }

    /// 首选加载基址。
    pub fn image_base(&self) -> u64 {
        self.image_base
    }

    /// 是否是 64 位 PE。
    pub fn is_64(&self) -> bool {
        self.is_64
    }

    /// 指针大小（4 或 8）。
    pub fn pointer_size(&self) -> usize {
        if self.is_64 {
            8
        } else {
            4
        }
    }

    /// 原始文件字节。
    pub fn data(&self) -> &[u8] {
        &self.data
    }

    /// 区段表。
    pub fn sections(&self) -> &[PeSection] {
        &self.sections
    }

    /// 按名字找区段。
    pub fn section(&self, name: &str) -> Option<&PeSection> {
        self.sections.iter().find(|s| s.name == name)
    }

    /// RVA → 文件偏移。
    pub fn rva_to_offset(&self, rva: u32) -> Option<usize> {
        for section in &self.sections {
            let end = section.virtual_address.checked_add(section.virtual_size)?;
            if rva >= section.virtual_address && rva < end {
                let delta = rva - section.virtual_address;
                if delta >= section.raw_size {
                    // 只存在于内存（.bss 之类）：文件里没有对应字节。
                    return None;
                }
                return Some(section.raw_offset as usize + delta as usize);
            }
        }
        None
    }

    /// 文件偏移 → RVA。
    pub fn file_offset_to_rva(&self, offset: usize) -> Option<u32> {
        let offset = u32::try_from(offset).ok()?;
        for section in &self.sections {
            let end = section.raw_offset.checked_add(section.raw_size)?;
            if offset >= section.raw_offset && offset < end {
                return Some(section.virtual_address + (offset - section.raw_offset));
            }
        }
        None
    }

    /// 文件里的指针值（`image_base + rva`）→ RVA。
    pub fn pointer_to_rva(&self, value: u64) -> Option<u32> {
        if value == 0 {
            return None;
        }
        if value < self.image_base {
            return None;
        }
        let rva = u32::try_from(value - self.image_base).ok()?;
        self.sections
            .iter()
            .any(|s| s.contains_rva(rva))
            .then_some(rva)
    }

    /// 指针值是否落在某个区段内（即「像是一个有效指针」）。
    pub fn is_image_pointer(&self, value: u64) -> bool {
        self.pointer_to_rva(value).is_some()
    }

    /// 按 RVA 读字节。
    pub fn read_at_rva(&self, rva: u32, len: usize) -> Result<&[u8]> {
        let offset = self
            .rva_to_offset(rva)
            .ok_or(Error::RvaOutOfRange { rva })?;
        let end = offset
            .checked_add(len)
            .ok_or(Error::RvaOutOfRange { rva })?;
        self.data
            .get(offset..end)
            .ok_or(Error::RvaOutOfRange { rva })
    }

    /// 按 RVA 读 `u32`。
    pub fn read_u32_at_rva(&self, rva: u32) -> Result<u32> {
        let bytes = self.read_at_rva(rva, 4)?;
        Ok(u32::from_le_bytes(bytes.try_into().expect("4 bytes")))
    }

    /// 按 RVA 读 `i32`。
    pub fn read_i32_at_rva(&self, rva: u32) -> Result<i32> {
        Ok(self.read_u32_at_rva(rva)? as i32)
    }

    /// 按 RVA 读指针值（`u64` 或 `u32` 零扩展）。
    pub fn read_pointer_at_rva(&self, rva: u32) -> Result<u64> {
        if self.is_64 {
            let bytes = self.read_at_rva(rva, 8)?;
            Ok(u64::from_le_bytes(bytes.try_into().expect("8 bytes")))
        } else {
            self.read_u32_at_rva(rva).map(u64::from)
        }
    }

    /// 读字符串（NUL 终止，最多 `max` 字节）。
    pub fn read_c_string_at_rva(&self, rva: u32, max: usize) -> Result<String> {
        let offset = self
            .rva_to_offset(rva)
            .ok_or(Error::RvaOutOfRange { rva })?;
        let tail = self.data.get(offset..).ok_or(Error::RvaOutOfRange { rva })?;
        let end = tail
            .iter()
            .take(max)
            .position(|b| *b == 0)
            .unwrap_or_else(|| tail.len().min(max));
        Ok(String::from_utf8_lossy(&tail[..end]).into_owned())
    }

    /// 导出表（按函数序号升序；按序号导出、没有名字的项 `name` 为空串）。
    ///
    /// `GameAssembly.dll` 用它导出 241 个 `il2cpp_*` C API，进程内桥注入后
    /// 直接 `GetProcAddress` 即可，不必复刻结构体布局。
    pub fn exports(&self) -> Result<Vec<PeExport>> {
        let Some((dir_rva, dir_size)) = self.export_dir else {
            return Ok(Vec::new());
        };
        let dir_off = self
            .rva_to_offset(dir_rva)
            .ok_or(Error::RvaOutOfRange { rva: dir_rva })?;
        let base_ordinal = u32_at(&self.data, dir_off + 16)?;
        let func_count = u32_at(&self.data, dir_off + 20)? as usize;
        let name_count = u32_at(&self.data, dir_off + 24)? as usize;
        let funcs_rva = u32_at(&self.data, dir_off + 28)?;
        let names_rva = u32_at(&self.data, dir_off + 32)?;
        let ords_rva = u32_at(&self.data, dir_off + 36)?;
        let funcs_off = self
            .rva_to_offset(funcs_rva)
            .ok_or(Error::RvaOutOfRange { rva: funcs_rva })?;
        let names_off = self
            .rva_to_offset(names_rva)
            .ok_or(Error::RvaOutOfRange { rva: names_rva })?;
        let ords_off = self
            .rva_to_offset(ords_rva)
            .ok_or(Error::RvaOutOfRange { rva: ords_rva })?;

        // 序号 → 名字 / 转发器。
        let mut by_ordinal: std::collections::HashMap<usize, PeExport> =
            std::collections::HashMap::with_capacity(name_count);
        for i in 0..name_count {
            let name_rva = u32_at(&self.data, names_off + i * 4)?;
            let ord_index = u16_at(&self.data, ords_off + i * 2)? as usize;
            if ord_index >= func_count {
                continue;
            }
            let func_rva = u32_at(&self.data, funcs_off + ord_index * 4)?;
            let name = self.read_c_string_at_rva(name_rva, 512).unwrap_or_default();
            let forwarder = if func_rva >= dir_rva && func_rva < dir_rva.saturating_add(dir_size) {
                self.read_c_string_at_rva(func_rva, 512).ok()
            } else {
                None
            };
            by_ordinal.insert(
                ord_index,
                PeExport {
                    name,
                    rva: func_rva,
                    ordinal: base_ordinal + ord_index as u32,
                    forwarder,
                },
            );
        }

        let mut out = Vec::with_capacity(func_count);
        for index in 0..func_count {
            if let Some(export) = by_ordinal.remove(&index) {
                out.push(export);
            } else {
                let rva = u32_at(&self.data, funcs_off + index * 4)?;
                out.push(PeExport {
                    name: String::new(),
                    rva,
                    ordinal: base_ordinal + index as u32,
                    forwarder: None,
                });
            }
        }
        Ok(out)
    }

    /// 按名字查导出。
    pub fn export(&self, name: &str) -> Result<Option<PeExport>> {
        Ok(self.exports()?.into_iter().find(|e| e.name == name))
    }

    /// 按名字查导出 RVA。
    pub fn export_rva(&self, name: &str) -> Result<Option<u32>> {
        Ok(self.export(name)?.map(|e| e.rva))
    }
}

fn u16_at(data: &[u8], off: usize) -> Result<u16> {
    let bytes = data.get(off..off + 2).ok_or(Error::BadPe {
        reason: format!("读取 u16 于 {off:#x} 越界"),
    })?;
    Ok(u16::from_le_bytes(bytes.try_into().expect("2 bytes")))
}

fn u32_at(data: &[u8], off: usize) -> Result<u32> {
    let bytes = data.get(off..off + 4).ok_or(Error::BadPe {
        reason: format!("读取 u32 于 {off:#x} 越界"),
    })?;
    Ok(u32::from_le_bytes(bytes.try_into().expect("4 bytes")))
}

fn u64_at(data: &[u8], off: usize) -> Result<u64> {
    let bytes = data.get(off..off + 8).ok_or(Error::BadPe {
        reason: format!("读取 u64 于 {off:#x} 越界"),
    })?;
    Ok(u64::from_le_bytes(bytes.try_into().expect("8 bytes")))
}
