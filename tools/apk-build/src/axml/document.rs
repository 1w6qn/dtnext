use super::*;

fn encode_resource_map(resources: &[u32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 + 4 * resources.len());
    out.extend_from_slice(&RES_XML_RESOURCE_MAP_TYPE.to_le_bytes());
    out.extend_from_slice(&8u16.to_le_bytes());
    out.extend_from_slice(&((8 + 4 * resources.len()) as u32).to_le_bytes());
    for resource in resources {
        out.extend_from_slice(&resource.to_le_bytes());
    }
    out
}

/// A parsed binary XML document: its chunks, its string pool and the resource
/// id map. Serialisation only rewrites the string pool (and, when the resource
/// map was edited, the map chunk); every other chunk is kept byte-identical.
pub(super) struct Document {
    pub(super) chunks: Vec<Vec<u8>>,
    pool_pos: usize,
    pub(super) pool: StringPool,
    resources: Vec<u32>,
}

impl Document {
    pub(super) fn parse(raw: &[u8]) -> Result<Self> {
        let kind = read_u16(raw, 0)?;
        let header_size = read_u16(raw, 2)? as usize;
        let total = read_u32(raw, 4)? as usize;
        if kind != RES_XML_TYPE {
            bail!("not a binary XML document (chunk type {kind:#06x})");
        }
        if header_size != 8 {
            bail!("unexpected binary XML header size {header_size}");
        }
        if total != raw.len() {
            bail!(
                "binary XML header says {total} bytes, file is {} bytes",
                raw.len()
            );
        }

        let mut chunks: Vec<Vec<u8>> = Vec::new();
        let mut pos = 8usize;
        while pos < raw.len() {
            if pos + 8 > raw.len() {
                bail!("truncated chunk header at offset {pos}");
            }
            let ctype = read_u16(raw, pos)?;
            let chead = read_u16(raw, pos + 2)? as usize;
            let csize = read_u32(raw, pos + 4)? as usize;
            if csize < 8 || chead < 8 || chead > csize {
                bail!(
                    "invalid chunk at offset {pos}: type {ctype:#06x} header {chead} size {csize}"
                );
            }
            if csize > raw.len() - pos {
                bail!("chunk at offset {pos} extends past the document end");
            }
            chunks.push(raw[pos..pos + csize].to_vec());
            pos += csize;
        }
        if pos != raw.len() {
            bail!("chunks do not tile the document exactly");
        }

        let mut pools = chunks
            .iter()
            .enumerate()
            .filter(|(_, chunk)| chunk_type(chunk) == RES_STRING_POOL_TYPE);
        let pool_pos = match pools.next() {
            Some((index, _)) => index,
            None => bail!("binary XML has no string pool"),
        };
        if pools.next().is_some() {
            bail!("binary XML has more than one string pool");
        }
        let pool = StringPool::parse(&chunks[pool_pos])?;

        let mut resources: Vec<u32> = Vec::new();
        if let Some(map) = chunks
            .iter()
            .find(|chunk| chunk_type(chunk) == RES_XML_RESOURCE_MAP_TYPE)
        {
            let size = chunk_size(map);
            if size < 8 || (size - 8) % 4 != 0 {
                bail!("resource map chunk size {size} is not 8 + 4n");
            }
            for index in 0..(size - 8) / 4 {
                resources.push(read_u32(map, 8 + index * 4)?);
            }
        }

        Ok(Self {
            chunks,
            pool_pos,
            pool,
            resources,
        })
    }

    pub(super) fn serialize(&self) -> Vec<u8> {
        let pool = self.pool.encode();
        let mut body = Vec::new();
        for (index, chunk) in self.chunks.iter().enumerate() {
            if index == self.pool_pos {
                body.extend_from_slice(&pool);
            } else {
                body.extend_from_slice(chunk);
            }
        }
        let mut out = Vec::with_capacity(body.len() + 8);
        out.extend_from_slice(&RES_XML_TYPE.to_le_bytes());
        out.extend_from_slice(&8u16.to_le_bytes());
        out.extend_from_slice(&((body.len() + 8) as u32).to_le_bytes());
        out.extend_from_slice(&body);
        out
    }

    pub(super) fn resource_of(&self, string_index: u32) -> u32 {
        self.resources
            .get(string_index as usize)
            .copied()
            .unwrap_or(0)
    }

    pub(super) fn set_resource(&mut self, string_index: usize, resource_id: u32) -> Result<()> {
        if self.resources.len() <= string_index {
            self.resources.resize(string_index + 1, 0);
        }
        match self.resources[string_index] {
            0 => {
                self.resources[string_index] = resource_id;
                Ok(())
            }
            existing if existing == resource_id => Ok(()),
            existing => bail!(
                "resource map already maps string {string_index} to {existing:#010x}, refusing to overwrite with {resource_id:#010x}"
            ),
        }
    }

    pub(super) fn rebuild_resource_map(&mut self) {
        if self.resources.is_empty() {
            return;
        }
        let encoded = encode_resource_map(&self.resources);
        if let Some(index) = self
            .chunks
            .iter()
            .position(|chunk| chunk_type(chunk) == RES_XML_RESOURCE_MAP_TYPE)
        {
            self.chunks[index] = encoded;
        } else {
            self.chunks.insert(self.pool_pos + 1, encoded);
        }
    }
}

pub(super) fn find_start_element(doc: &Document, tag: &str) -> Result<Option<usize>> {
    for (index, chunk) in doc.chunks.iter().enumerate() {
        if chunk_type(chunk) != RES_XML_START_ELEMENT_TYPE {
            continue;
        }
        if doc.pool.get(read_u32(chunk, 20)?)? == tag {
            return Ok(Some(index));
        }
    }
    Ok(None)
}

/// Typed value bytes (`size, res0, dataType, data` = 8 bytes) of the `label`
/// attribute on start element `index`, looked up by resource id.
pub(super) fn label_typed_value(doc: &Document, index: usize) -> Result<Option<Vec<u8>>> {
    let chunk = &doc.chunks[index];
    let (start, attr_size, count) = element_attributes(chunk)?;
    let mut found = None;
    for slot in 0..count {
        let at = start + attr_size * slot;
        if doc.resource_of(read_u32(chunk, at + 4)?) == ATTR_LABEL {
            found = Some(chunk[at + 12..at + 20].to_vec());
        }
    }
    Ok(found)
}
