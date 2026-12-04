//! UnityFS bundle -> SerializedFile -> TextAsset extraction.
//!
//! Rust port of D:/develop/DoctorateTs/scripts/vendor/unityfs.ts (validated against
//! official Arknights excel bundles: UnityFS v8, blocks-info LZ4-block compressed,
//! data blocks uncompressed, TextAsset inside SerializedFile v22).

use anyhow::{bail, Result};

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

    fn ensure(&self, n: usize) -> Result<()> {
        if self.pos + n > self.buf.len() {
            bail!(
                "unexpected EOF at {} (need {}, len {})",
                self.pos,
                n,
                self.buf.len()
            );
        }
        Ok(())
    }

    fn skip(&mut self, n: usize) -> Result<()> {
        self.ensure(n)?;
        self.pos += n;
        Ok(())
    }

    fn u8(&mut self) -> Result<u8> {
        self.ensure(1)?;
        let v = self.buf[self.pos];
        self.pos += 1;
        Ok(v)
    }

    fn u32be(&mut self) -> Result<u32> {
        self.ensure(4)?;
        let v = u32::from_be_bytes(self.buf[self.pos..self.pos + 4].try_into().unwrap());
        self.pos += 4;
        Ok(v)
    }

    fn i32le(&mut self) -> Result<i32> {
        self.ensure(4)?;
        let v = i32::from_le_bytes(self.buf[self.pos..self.pos + 4].try_into().unwrap());
        self.pos += 4;
        Ok(v)
    }

    fn i64be(&mut self) -> Result<u64> {
        self.ensure(8)?;
        let v = u64::from_be_bytes(self.buf[self.pos..self.pos + 8].try_into().unwrap());
        self.pos += 8;
        Ok(v)
    }

    fn i64le(&mut self) -> Result<u64> {
        self.ensure(8)?;
        let v = u64::from_le_bytes(self.buf[self.pos..self.pos + 8].try_into().unwrap());
        self.pos += 8;
        Ok(v)
    }

    fn bytes(&mut self, n: usize) -> Result<&'a [u8]> {
        self.ensure(n)?;
        let s = &self.buf[self.pos..self.pos + n];
        self.pos += n;
        Ok(s)
    }

    fn cstr(&mut self) -> Result<String> {
        let start = self.pos;
        while self.pos < self.buf.len() && self.buf[self.pos] != 0 {
            self.pos += 1;
        }
        if self.pos >= self.buf.len() {
            bail!("unterminated cstring at {}", start);
        }
        let s = String::from_utf8_lossy(&self.buf[start..self.pos]).to_string();
        self.pos += 1;
        Ok(s)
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

/// Arknights custom LZ4 variant ("LZ4AK"): nibbles swapped, offset big-endian.
/// Transform the stream in place (tracking the decode position), then run standard LZ4 block decode.
fn decompress_lz4ak(compressed: &[u8], expected: usize) -> Result<Vec<u8>> {
    let mut data = compressed.to_vec();
    let c_size = data.len();
    let mut ip = 0usize;
    let mut op = 0usize;
    while ip < c_size {
        let literal_length = (data[ip] & 0x0f) as usize;
        let match_length = ((data[ip] >> 4) & 0x0f) as usize;
        data[ip] = ((literal_length << 4) | match_length) as u8;
        ip += 1;

        let mut lit = literal_length;
        if literal_length == 0x0f {
            loop {
                let b = *data
                    .get(ip)
                    .ok_or_else(|| anyhow::anyhow!("lz4ak: literal ext eof"))?
                    as usize;
                ip += 1;
                lit += b;
                if b != 0xff {
                    break;
                }
            }
        }
        ip += lit;
        op += lit;
        if op >= expected {
            break;
        }

        let hi = *data
            .get(ip)
            .ok_or_else(|| anyhow::anyhow!("lz4ak: offset eof"))? as usize;
        let lo = *data
            .get(ip + 1)
            .ok_or_else(|| anyhow::anyhow!("lz4ak: offset eof"))? as usize;
        let offset = (hi << 8) | lo;
        data[ip] = (offset & 0xff) as u8;
        data[ip + 1] = ((offset >> 8) & 0xff) as u8;
        ip += 2;

        let mut m = match_length;
        if match_length == 0x0f {
            loop {
                let b = *data
                    .get(ip)
                    .ok_or_else(|| anyhow::anyhow!("lz4ak: match ext eof"))?
                    as usize;
                ip += 1;
                m += b;
                if b != 0xff {
                    break;
                }
            }
        }
        m += 4;
        op += m;
    }
    lz4_block_decompress(&data, expected)
}

/// Extract all TextAssets from a raw UnityFS bundle.
pub fn extract_text_assets(unityfs: &[u8]) -> Result<Vec<TextAsset>> {
    let sf = unityfs_to_serialized_file(unityfs)?;
    parse_serialized_file(&sf)
}

/// Unpack the UnityFS container and return the first SerializedFile bytes.
pub fn unityfs_to_serialized_file(unityfs: &[u8]) -> Result<Vec<u8>> {
    let mut r = Reader::new(unityfs);

    let sig = r.cstr()?;
    if sig != "UnityFS" {
        bail!("not a UnityFS bundle: {sig}");
    }
    let version = r.u32be()?;
    let _unity_version = r.cstr()?;
    let _unity_revision = r.cstr()?;
    let _size = r.i64be()?;
    let c_size = r.u32be()? as usize;
    let u_size = r.u32be()? as usize;
    let flags = r.u32be()?;

    if version >= 7 {
        r.align(16);
    }
    let header_end = r.pos;

    let bi_bytes: &[u8] = if flags & 0x80 != 0 {
        if c_size > unityfs.len() {
            bail!("blocks-info size out of bounds");
        }
        &unityfs[unityfs.len() - c_size..]
    } else {
        if header_end + c_size > unityfs.len() {
            bail!("blocks-info size out of bounds");
        }
        &unityfs[header_end..header_end + c_size]
    };

    let info_mode = flags & 0x3f;
    let bi: Vec<u8> = match info_mode {
        0 => bi_bytes.to_vec(),
        2 | 3 => lz4_block_decompress(bi_bytes, u_size)?,
        other => bail!("unsupported blocks-info compression mode {other}"),
    };

    let mut br = Reader::new(&bi);
    br.skip(16)?; // uncompressed data hash
    let block_count = br.u32be()? as usize;
    let mut blocks = Vec::with_capacity(block_count);
    for _ in 0..block_count {
        let u = br.u32be()? as usize;
        let c = br.u32be()? as usize;
        let hi = br.u8()? as u16;
        let lo = br.u8()? as u16;
        let fl = (hi << 8) | lo;
        blocks.push((u, c, fl & 0x3f));
    }

    let node_count = br.u32be()? as usize;
    let mut nodes = Vec::with_capacity(node_count);
    for _ in 0..node_count {
        let offset = br.i64be()? as usize;
        let size = br.i64be()? as usize;
        br.skip(4)?; // flags
        let path = br.cstr()?;
        nodes.push((offset, size, path));
    }

    let mut data_off = header_end + c_size;
    if flags & 0x200 != 0 {
        while data_off % 16 != 0 {
            data_off += 1;
        }
    }

    let mut cursor = data_off;
    let mut cab: Vec<u8> = Vec::new();
    for (u, c, mode) in &blocks {
        if cursor + c > unityfs.len() {
            bail!("data block out of bounds");
        }
        let raw = &unityfs[cursor..cursor + c];
        cursor += c;
        match mode {
            0 => cab.extend_from_slice(raw),
            2 | 3 => cab.extend(lz4_block_decompress(raw, *u)?),
            4 => cab.extend(decompress_lz4ak(raw, *u)?),
            other => bail!("unsupported data-block compression mode {other}"),
        }
    }

    let (offset, size, path) = nodes
        .first()
        .ok_or_else(|| anyhow::anyhow!("UnityFS bundle has no nodes"))?;
    if *offset + *size > cab.len() {
        bail!("serialized file out of bounds (node {path})");
    }
    Ok(cab[*offset..*offset + *size].to_vec())
}

struct ObjectEntry {
    start: usize,
    size: usize,
    type_id: i32,
}

/// Parse SerializedFile and return all TextAsset objects (classId 49).
pub fn parse_serialized_file(sf: &[u8]) -> Result<Vec<TextAsset>> {
    let mut r = Reader::new(sf);

    let _metadata_size = r.u32be()?;
    let _file_size = r.u32be()?;
    let version = r.u32be()?;
    let _data_offset_u32 = r.u32be()?;
    r.skip(4)?; // endian (u8) + reserved (3)

    let data_offset: usize = if version >= 22 {
        let _metadata_size = r.u32be()?;
        let _file_size = r.i64be()?;
        let off = r.i64be()? as usize;
        let _unknown = r.i64be()?;
        off
    } else {
        0
    };

    let _unity_version = r.cstr()?;
    r.skip(4)?; // target platform
    let enable_type_tree = r.u8()? != 0;

    let type_count = r.i32le()? as usize;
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
            r.skip(32 * node_count + sb_size)?;
        }
        if version >= 21 {
            let dep_count = r.i32le()? as usize;
            r.skip(4 * dep_count)?;
        }
    }
    if version >= 7 && version < 14 {
        r.skip(4)?; // bigIdEnabled
    }

    let object_count = r.i32le()? as usize;
    r.align(4);

    let mut objs = Vec::with_capacity(object_count);
    for _ in 0..object_count {
        if version >= 14 {
            r.i64le()?; // pathId
        } else {
            r.i32le()?;
        }
        let start = if version >= 22 {
            r.i64le()? as usize + data_offset
        } else {
            r.i32le()? as usize + data_offset
        };
        let size = r.i32le()? as usize;
        let type_id = r.i32le()?;
        objs.push(ObjectEntry {
            start,
            size,
            type_id,
        });
    }

    let ta_type_idx = class_ids.iter().position(|&c| c == 49);
    let mut assets = Vec::new();
    if let Some(idx) = ta_type_idx {
        for obj in objs.iter().filter(|o| o.type_id == idx as i32) {
            if obj.start + obj.size > sf.len() {
                bail!("TextAsset object out of bounds");
            }
            let data = &sf[obj.start..obj.start + obj.size];
            let mut tr = Reader::new(data);
            let name_len = tr.i32le()? as usize;
            let name = String::from_utf8_lossy(tr.bytes(name_len)?).to_string();
            tr.align(4);
            let script_len = tr.i32le()? as usize;
            let script = tr.bytes(script_len)?.to_vec();
            assets.push(TextAsset { name, script });
        }
    }
    Ok(assets)
}
