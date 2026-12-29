use super::*;

pub fn check_alignment(apk: &Path, alignment: u32) -> Result<()> {
    if alignment == 0 {
        bail!("alignment must be non-zero");
    }
    let mut archive = Archive::open(apk)?;
    let total = archive.entries.len();
    let mut misaligned: Vec<(String, u64)> = Vec::new();
    for index in 0..total {
        let entry = archive.entries[index].clone();
        let offset = archive.data_offset(&entry)?;
        if offset % u64::from(alignment) != 0 {
            misaligned.push((entry.name, offset));
        }
    }
    if misaligned.is_empty() {
        return Ok(());
    }
    let sample = misaligned
        .iter()
        .take(8)
        .map(|(name, offset)| {
            format!(
                "{name}@{offset} ({} mod {alignment})",
                offset % u64::from(alignment)
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    bail!(
        "{} of {total} entries in {} are not {alignment}-byte aligned: {sample}",
        misaligned.len(),
        apk.display()
    )
}

pub fn list_members(apk: &Path) -> Result<Vec<String>> {
    let archive = Archive::open(apk)?;
    Ok(archive
        .entries
        .iter()
        .map(|entry| entry.name.clone())
        .collect())
}

pub fn read_member(apk: &Path, name: &str) -> Result<Vec<u8>> {
    let mut archive = Archive::open(apk)?;
    let index = archive
        .find(name)
        .ok_or_else(|| anyhow!("member {name:?} not found in {}", apk.display()))?;
    let entry = archive.entries[index].clone();
    let data_offset = archive.data_offset(&entry)?;
    archive.file.seek(SeekFrom::Start(data_offset))?;
    match entry.method {
        0 => {
            let mut payload = vec![0u8; usize_of(entry.comp_size, "compressed size")?];
            archive.file.read_exact(&mut payload)?;
            if entry.comp_size != entry.uncomp_size {
                bail!(
                    "stored member {name:?} has compressed size {} but uncompressed size {}",
                    entry.comp_size,
                    entry.uncomp_size
                );
            }
            Ok(payload)
        }
        8 => {
            let mut compressed = vec![0u8; usize_of(entry.comp_size, "compressed size")?];
            archive.file.read_exact(&mut compressed)?;
            let mut decoder = DeflateDecoder::new(&compressed[..]);
            let mut payload = Vec::with_capacity(usize_of(
                entry.uncomp_size.min(64 * 1024 * 1024),
                "uncompressed size",
            )?);
            decoder
                .read_to_end(&mut payload)
                .with_context(|| format!("inflate member {name:?}"))?;
            if payload.len() as u64 != entry.uncomp_size {
                bail!(
                    "member {name:?} inflated to {} bytes but the central directory says {}",
                    payload.len(),
                    entry.uncomp_size
                );
            }
            Ok(payload)
        }
        other => bail!("member {name:?} uses unsupported compression method {other}"),
    }
}

pub fn verify_members(apk: &Path, expected: &[MemberDigest]) -> Result<()> {
    let mut archive = Archive::open(apk)?;
    let mut index: HashMap<String, usize> = HashMap::with_capacity(archive.entries.len());
    for (position, entry) in archive.entries.iter().enumerate() {
        index.insert(entry.name.clone(), position);
    }
    let mut missing: Vec<&str> = Vec::new();
    for want in expected {
        let Some(&position) = index.get(want.name.as_str()) else {
            missing.push(want.name.as_str());
            continue;
        };
        let entry = archive.entries[position].clone();
        let digest = archive.stream_member(&entry, None)?;
        if digest.size != want.size {
            bail!(
                "member {:?}: uncompressed size {} does not match expected {}",
                want.name,
                digest.size,
                want.size
            );
        }
        if !digest.sha256.eq_ignore_ascii_case(&want.sha256) {
            bail!(
                "member {:?}: sha256 {} does not match expected {}",
                want.name,
                digest.sha256,
                want.sha256
            );
        }
    }
    if !missing.is_empty() {
        bail!(
            "{} expected member(s) missing from {}: {}",
            missing.len(),
            apk.display(),
            missing
                .iter()
                .take(8)
                .copied()
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    Ok(())
}

pub fn sha256_file(path: &Path) -> Result<String> {
    let mut file = BufReader::with_capacity(
        CHUNK_SIZE,
        File::open(path).with_context(|| format!("open {} for hashing", path.display()))?,
    );
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; CHUNK_SIZE];
    loop {
        let read = file
            .read(&mut buffer)
            .with_context(|| format!("read {}", path.display()))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hex::encode(hasher.finalize()))
}
