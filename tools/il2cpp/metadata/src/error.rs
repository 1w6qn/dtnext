//! 解析错误。

/// 元数据解析可能失败的原因。
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("读取 {path} 失败: {source}")]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },

    #[error("文件太小（{size} 字节），不是合法的 global-metadata.dat")]
    TooSmall { size: usize },

    #[error("sanity 不匹配：期望 0xFAB11BAF，实际 {actual:#010x}")]
    BadSanity { actual: u32 },

    #[error("不支持的元数据版本 {version}（当前支持 29 和 31）")]
    UnsupportedVersion { version: i32 },

    #[error("版本 {version} 的头部长度不足：需要 {need} 字节，实际 {actual} 字节")]
    ShortHeader {
        version: i32,
        need: usize,
        actual: usize,
    },

    #[error("版本 {version} 的类型表长度 {bytes} 与镜像声明的 {types} 个类型不一致")]
    TypeTableSize {
        version: i32,
        bytes: usize,
        types: usize,
    },

    #[error("区段 {name} 越界：offset={offset} size={size} file={file}")]
    SectionOutOfBounds {
        name: &'static str,
        offset: usize,
        size: usize,
        file: usize,
    },

    #[error("区段 {name} 的大小 {size} 不是结构体大小 {elem} 的整数倍")]
    MisalignedSection {
        name: &'static str,
        size: usize,
        elem: usize,
    },

    #[error("字符串索引 {index:#x} 越界（字符串池 {} 字节）", pool)]
    BadStringIndex { index: u32, pool: usize },

    #[error("字符串索引 {index:#x} 处没有 NUL 终止符")]
    UnterminatedString { index: u32 },

    #[error("字符串索引 {index:#x} 处不是合法 UTF-8")]
    InvalidUtf8String { index: u32 },

    #[error("类型 #{index} 的字段区间越界：start={start} count={count} fields={fields}")]
    BadFieldRange {
        index: usize,
        start: i32,
        count: usize,
        fields: usize,
    },

    #[error("类型 #{index} 的方法区间越界：start={start} count={count} methods={methods}")]
    BadMethodRange {
        index: usize,
        start: i32,
        count: usize,
        methods: usize,
    },

    #[error("不是合法的 PE 文件：{reason}")]
    BadPe { reason: String },

    #[error("RVA {rva:#x} 不在任何区段内")]
    RvaOutOfRange { rva: u32 },

    #[error(
        "找不到 Il2CppMetadataRegistration：已扫描 {scanned} 字节，期望 fieldOffsetsCount={expected}"
    )]
    MetadataRegistrationNotFound { scanned: usize, expected: u32 },

    #[error("候选偏移 {offset:#x} 不是合法的 Il2CppMetadataRegistration：{reason}")]
    InvalidMetadataRegistration { offset: usize, reason: String },
}

/// 本 crate 的统一 `Result`。
pub type Result<T> = std::result::Result<T, Error>;
