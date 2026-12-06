//! Read-only UnityFS and SerializedFile readers.

use anyhow::{bail, ensure, Result};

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
        if n > self.buf.len().saturating_sub(self.pos) {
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
}

pub fn unityfs_to_serialized_file(unityfs: &[u8]) -> Result<Vec<u8>> {
    let bundle = open(unityfs)?;
    let data = bundle
        .files()
        .next()
        .ok_or_else(|| anyhow::anyhow!("empty UnityFS"))?
        .1
        .to_vec();
    Ok(data)
}

/// Extract installed bundles without opening external resource references.
pub fn open(unityfs: &[u8]) -> Result<Bundle> {
    const MAX_DATA: usize = 128 * 1024 * 1024;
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

    ensure!(u_size <= 8 * 1024 * 1024, "UnityFS directory too large");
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
    ensure!(block_count <= bi.len() / 10, "invalid UnityFS block count");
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
    ensure!(node_count <= bi.len() / 21, "invalid UnityFS node count");
    let mut nodes = Vec::with_capacity(node_count);
    for _ in 0..node_count {
        let offset = br.i64be()? as usize;
        let size = br.i64be()? as usize;
        br.skip(4)?; // flags
        let path = br.cstr()?;
        nodes.push((offset, size, path));
    }

    let mut data_off = if flags & 0x80 == 0 {
        header_end + c_size
    } else {
        header_end
    };
    if flags & 0x200 != 0 {
        while data_off % 16 != 0 {
            data_off += 1;
        }
    }

    let mut cursor = data_off;
    let total = blocks
        .iter()
        .try_fold(0usize, |n, (u, _, _)| n.checked_add(*u))
        .filter(|n| *n <= MAX_DATA)
        .ok_or_else(|| anyhow::anyhow!("UnityFS data too large"))?;
    let mut cab = Vec::with_capacity(total);
    for (u, c, mode) in &blocks {
        if cursor > unityfs.len() || *c > unityfs.len() - cursor {
            bail!("data block out of bounds");
        }
        let raw = &unityfs[cursor..cursor + c];
        cursor += c;
        match mode {
            0 if u == c => cab.extend_from_slice(raw),
            2 | 3 => cab.extend(lz4_block_decompress(raw, *u)?),
            4 => cab.extend(decompress_lz4ak(raw, *u)?),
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
struct ObjectEntry {
    start: usize,
    size: usize,
    type_id: i32,
}

/// Borrow the object payloads for a class in a little-endian SerializedFile.
pub fn objects(sf: &[u8], class: i32) -> Result<Vec<&[u8]>> {
    let mut r = Reader::new(sf);

    let _metadata_size = r.u32be()?;
    let _file_size = r.u32be()?;
    let version = r.u32be()?;
    let _data_offset_u32 = r.u32be()?;
    ensure!(r.u8()? == 0, "unsupported big-endian SerializedFile");
    r.skip(3)?;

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
            let nodes = node_count
                .checked_mul(32)
                .and_then(|n| n.checked_add(sb_size))
                .ok_or_else(|| anyhow::anyhow!("invalid type tree"))?;
            r.skip(nodes)?;
        }
        if version >= 21 {
            let dep_count = r.i32le()? as usize;
            ensure!(dep_count <= sf.len() / 4, "invalid dependency count");
            r.skip(4 * dep_count)?;
        }
    }
    if version >= 7 && version < 14 {
        r.skip(4)?; // bigIdEnabled
    }

    let object_count = r.i32le()? as usize;
    r.align(4);

    ensure!(
        object_count <= sf.len() / 12,
        "invalid SerializedFile object count"
    );
    let mut objs = Vec::new();
    for _ in 0..object_count {
        if version >= 14 {
            r.i64le()?; // pathId
        } else {
            r.i32le()?;
        }
        let relative = if version >= 22 {
            r.i64le()? as usize
        } else {
            r.i32le()? as usize
        };
        let start = relative
            .checked_add(data_offset)
            .ok_or_else(|| anyhow::anyhow!("invalid object offset"))?;
        let size = r.i32le()? as usize;
        let type_id = r.i32le()?;
        objs.push(ObjectEntry {
            start,
            size,
            type_id,
        });
    }

    objs.into_iter()
        .filter(|o| {
            usize::try_from(o.type_id)
                .ok()
                .and_then(|i| class_ids.get(i))
                == Some(&class)
        })
        .map(|o| {
            ensure!(
                o.start <= sf.len() && o.size <= sf.len() - o.start,
                "SerializedFile object out of bounds"
            );
            Ok(&sf[o.start..o.start + o.size])
        })
        .collect()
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
