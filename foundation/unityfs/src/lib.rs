use anyhow::{bail, ensure, Context, Result};
use std::{borrow::Cow, ffi::CStr};

/// Extracted TextAsset (m_Name / m_Script).
pub struct TextAsset {
    pub name: String,
    pub script: Vec<u8>,
}

struct Reader<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(buf: &'a [u8]) -> Self {
        Self { buf, pos: 0 }
    }

    fn bytes(&mut self, n: usize) -> Result<&'a [u8]> {
        let bytes = self.buf[self.pos..].get(..n).with_context(|| {
            format!("unexpected EOF at {} (need {n}, len {})", self.pos, self.buf.len())
        })?;
        self.pos += n;
        Ok(bytes)
    }

    fn skip(&mut self, n: usize) -> Result<()> {
        self.bytes(n)?;
        Ok(())
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N]> {
        Ok(self.bytes(N)?.try_into()?)
    }

    fn u8(&mut self) -> Result<u8> {
        Ok(self.array::<1>()?[0])
    }

    fn u16be(&mut self) -> Result<u16> {
        Ok(u16::from_be_bytes(self.array()?))
    }

    fn u32be(&mut self) -> Result<u32> {
        Ok(u32::from_be_bytes(self.array()?))
    }

    fn i32le(&mut self) -> Result<i32> {
        Ok(i32::from_le_bytes(self.array()?))
    }

    fn u64be(&mut self) -> Result<u64> {
        Ok(u64::from_be_bytes(self.array()?))
    }

    fn u64le(&mut self) -> Result<u64> {
        Ok(u64::from_le_bytes(self.array()?))
    }

    fn cstr(&mut self) -> Result<&'a CStr> {
        let value = CStr::from_bytes_until_nul(&self.buf[self.pos..])
            .with_context(|| format!("unterminated cstring at {}", self.pos))?;
        self.pos += value.to_bytes_with_nul().len();
        Ok(value)
    }

    fn align(&mut self, n: usize) {
        while self.pos % n != 0 && self.pos < self.buf.len() {
            self.pos += 1;
        }
    }
}

fn lz4_block_decompress(src: &[u8], expected: usize) -> Result<Vec<u8>> {
    lz4_flex::block::decompress(src, expected)
        .map_err(|e| anyhow::anyhow!("lz4 block decompress failed: {e}"))
}

fn lz4_length(data: &[u8], cursor: &mut usize, nibble: u8) -> Result<usize> {
    let mut length = usize::from(nibble);
    if nibble == 15 {
        loop {
            let extra = *data.get(*cursor).context("lz4ak: length extension eof")?;
            *cursor += 1;
            length += usize::from(extra);
            if extra != 255 {
                break;
            }
        }
    }
    Ok(length)
}

// LZ4AK swaps the token nibbles and stores match offsets in big-endian order.
fn decompress_lz4ak(compressed: &[u8], expected: usize) -> Result<Vec<u8>> {
    let mut data = compressed.to_vec();
    let mut cursor = 0;
    let mut decoded = 0;
    while cursor < data.len() {
        let token = data[cursor];
        data[cursor] = token.rotate_left(4);
        cursor += 1;
        let literals = lz4_length(&data, &mut cursor, token & 0x0f)?;
        cursor += literals;
        decoded += literals;
        if decoded >= expected {
            break;
        }
        let offset = data.get_mut(cursor..cursor + 2).context("lz4ak: offset eof")?;
        offset.reverse();
        cursor += 2;
        decoded += 4 + lz4_length(&data, &mut cursor, token >> 4)?;
    }
    lz4_block_decompress(&data, expected)
}

pub fn extract_text_assets(unityfs: &[u8]) -> Result<Vec<TextAsset>> {
    parse_serialized_file(open(unityfs)?.serialized_file()?)
}

/// A bounded, decompressed UnityFS archive.
pub struct Bundle {
    data: Vec<u8>,
    nodes: Vec<(usize, usize, String)>,
}

impl Bundle {
    pub fn files(&self) -> impl Iterator<Item = (&str, &[u8])> {
        self.nodes
            .iter()
            .map(|(off, len, name)| (name.as_str(), &self.data[*off..*off + *len]))
    }

    pub fn serialized_file(&self) -> Result<&[u8]> {
        self.files().next().map(|(_, data)| data).context("empty UnityFS")
    }
}

pub fn open(unityfs: &[u8]) -> Result<Bundle> {
    const MAX_DATA: usize = 128 * 1024 * 1024;
    let mut r = Reader::new(unityfs);

    let sig = r.cstr()?;
    if sig.to_bytes() != b"UnityFS" {
        bail!("not a UnityFS bundle: {}", sig.to_string_lossy());
    }
    let version = r.u32be()?;
    let _unity_version = r.cstr()?;
    let _unity_revision = r.cstr()?;
    let _size = r.u64be()?;
    let c_size = r.u32be()? as usize;
    let u_size = r.u32be()? as usize;
    let flags = r.u32be()?;

    if version >= 7 {
        r.align(16);
    }

    ensure!(u_size <= 8 * 1024 * 1024, "UnityFS directory too large");
    let directory = if flags & 0x80 != 0 {
        let start = unityfs.len().checked_sub(c_size).context("blocks-info size out of bounds")?;
        &unityfs[start..]
    } else {
        r.bytes(c_size)?
    };
    if flags & 0x200 != 0 {
        r.align(16);
    }

    let bi = match flags & 0x3f {
        0 => Cow::Borrowed(directory),
        2 | 3 => Cow::Owned(lz4_block_decompress(directory, u_size)?),
        other => bail!("unsupported blocks-info compression mode {other}"),
    };
    let mut br = Reader::new(&bi);
    br.skip(16)?; // uncompressed data hash
    let block_count = br.u32be()? as usize;
    ensure!(block_count <= bi.len() / 10, "invalid UnityFS block count");
    let mut blocks = Vec::with_capacity(block_count);
    for _ in 0..block_count {
        let u = br.u32be()? as usize;
        let c = br.u32be()? as usize;
        let mode = br.u16be()? & 0x3f;
        blocks.push((u, c, mode));
    }

    let node_count = br.u32be()? as usize;
    ensure!(node_count <= bi.len() / 21, "invalid UnityFS node count");
    let mut nodes = Vec::with_capacity(node_count);
    for _ in 0..node_count {
        let offset = br.u64be()? as usize;
        let size = br.u64be()? as usize;
        br.skip(4)?; // flags
        let path = br.cstr()?.to_string_lossy().into_owned();
        nodes.push((offset, size, path));
    }

    let total = blocks
        .iter()
        .try_fold(0usize, |n, (u, _, _)| n.checked_add(*u))
        .filter(|n| *n <= MAX_DATA)
        .context("UnityFS data too large")?;
    let mut cab = Vec::with_capacity(total);
    for (u, c, mode) in blocks {
        let raw = r.bytes(c)?;
        match mode {
            0 if u == c => cab.extend_from_slice(raw),
            2 | 3 => cab.extend(lz4_block_decompress(raw, u)?),
            4 => cab.extend(decompress_lz4ak(raw, u)?),
            other => bail!("unsupported data-block compression mode {other}"),
        }
    }

    ensure!(cab.len() == total, "UnityFS data length mismatch");
    for (offset, size, _) in &nodes {
        ensure!(
            *offset <= cab.len() && *size <= cab.len() - *offset,
            "UnityFS node out of bounds"
        );
    }
    Ok(Bundle { data: cab, nodes })
}

/// Borrow the object payloads for a class in a little-endian SerializedFile.
pub fn objects(sf: &[u8], class: i32) -> Result<Vec<&[u8]>> {
    let mut r = Reader::new(sf);

    let _metadata_size = r.u32be()?;
    let _file_size = r.u32be()?;
    let version = r.u32be()?;
    let mut data_offset = r.u32be()? as usize;
    ensure!(r.u8()? == 0, "unsupported big-endian SerializedFile");
    r.skip(3)?;

    if version >= 22 {
        let _metadata_size = r.u32be()?;
        let _file_size = r.u64be()?;
        data_offset = r.u64be()? as usize;
        let _unknown = r.u64be()?;
    }

    let _unity_version = r.cstr()?;
    r.skip(4)?; // target platform
    let enable_type_tree = r.u8()? != 0;

    let type_count = r.i32le()? as usize;
    ensure!(
        type_count <= sf.len() / 4,
        "invalid SerializedFile type count"
    );
    let mut class_ids: Vec<i32> = Vec::with_capacity(type_count);
    for _ in 0..type_count {
        let class_id = r.i32le()?;
        class_ids.push(class_id);
        if version >= 16 {
            r.skip(1)?; // isStrippedType
        }
        if version >= 17 {
            r.skip(2)?; // scriptTypeIndex
        }
        if version >= 13 {
            let has_script_id = if version >= 16 {
                class_id == 114
            } else {
                class_id < 0
            };
            if has_script_id {
                r.skip(16)?;
            }
            r.skip(16)?; // oldTypeHash
        }
        if enable_type_tree && version >= 12 {
            let node_count = r.i32le()? as usize;
            let sb_size = r.i32le()? as usize;
            // SerializedFile v19 added a 64-bit refTypeHash to each type tree node.
            let node_size = if version >= 19 { 32 } else { 24 };
            let nodes = node_count
                .checked_mul(node_size)
                .and_then(|n| n.checked_add(sb_size))
                .context("invalid type tree")?;
            r.skip(nodes)?;
        }
        if version >= 21 {
            let dep_count = r.i32le()? as usize;
            ensure!(dep_count <= sf.len() / 4, "invalid dependency count");
            r.skip(4 * dep_count)?;
        }
    }
    if (7..14).contains(&version) {
        r.skip(4)?; // bigIdEnabled
    }

    let object_count = r.i32le()? as usize;
    r.align(4);

    ensure!(
        object_count <= sf.len() / 12,
        "invalid SerializedFile object count"
    );
    let mut objects = Vec::new();
    for _ in 0..object_count {
        r.skip(if version >= 14 { 8 } else { 4 })?; // pathId
        let relative = if version >= 22 {
            r.u64le()? as usize
        } else {
            r.i32le()? as usize
        };
        let start = relative.checked_add(data_offset).context("invalid object offset")?;
        let size = r.i32le()? as usize;
        let type_id = r.i32le()? as usize;
        if class_ids.get(type_id) == Some(&class) {
            let payload = sf.get(start..).and_then(|bytes| bytes.get(..size))
                .context("SerializedFile object out of bounds")?;
            objects.push(payload);
        }
    }
    Ok(objects)
}

pub fn parse_serialized_file(sf: &[u8]) -> Result<Vec<TextAsset>> {
    objects(sf, 49)?
        .into_iter()
        .map(|data| {
            let mut r = Reader::new(data);
            let name_len = r.i32le()? as usize;
            let name = String::from_utf8_lossy(r.bytes(name_len)?).into_owned();
            r.align(4);
            let len = r.i32le()? as usize;
            Ok(TextAsset {
                name,
                script: r.bytes(len)?.to_vec(),
            })
        })
        .collect()
}
