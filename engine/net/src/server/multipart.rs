/// Return borrowed multipart fields with their original bytes. Each boundary must sit on
/// its own line. The HTTP caller limits total size before entering this parser.
pub(crate) fn parts<'a>(content_type: &str, body: &'a [u8]) -> Option<Vec<(&'a str, &'a [u8])>> {
    let mut params = content_type.split(';');
    if !params
        .next()?
        .trim()
        .eq_ignore_ascii_case("multipart/form-data")
    {
        return None;
    }
    let boundary = parameter(params, "boundary")?;
    if boundary.is_empty()
        || boundary.len() > 70
        || !boundary.bytes().all(|byte| byte.is_ascii_graphic())
    {
        return None;
    }
    let delimiter = format!("--{boundary}");
    let next = format!("\r\n{delimiter}");
    let mut rest = body.strip_prefix(delimiter.as_bytes())?;
    let mut fields = Vec::new();
    loop {
        if let Some(tail) = rest.strip_prefix(b"--") {
            return (tail.is_empty() || tail == b"\r\n").then_some(fields);
        }
        if fields.len() == 4 {
            return None;
        }
        rest = rest.strip_prefix(b"\r\n")?;
        let end_headers = rest
            .get(..rest.len().min(8196))?
            .windows(4)
            .position(|bytes| bytes == b"\r\n\r\n")?;
        let headers = std::str::from_utf8(&rest[..end_headers]).ok()?;
        let disposition = headers.split("\r\n").find_map(|line| {
            let (key, value) = line.split_once(':')?;
            key.eq_ignore_ascii_case("content-disposition")
                .then_some(value)
        })?;
        let name = parameter(disposition.split(';').skip(1), "name")?;
        if fields.iter().any(|(existing, _)| *existing == name) {
            return None;
        }
        rest = &rest[end_headers + 4..];
        let end_data = rest
            .windows(next.len())
            .enumerate()
            .find_map(|(index, candidate)| {
                if candidate != next.as_bytes() {
                    return None;
                }
                let tail = &rest[index + next.len()..];
                (tail.starts_with(b"\r\n") || tail.starts_with(b"--")).then_some(index)
            })?;
        fields.push((name, &rest[..end_data]));
        rest = &rest[end_data + next.len()..];
    }
}

fn parameter<'a>(mut params: impl Iterator<Item = &'a str>, name: &str) -> Option<&'a str> {
    params.find_map(|param| {
        let (key, value) = param.trim().split_once('=')?;
        key.trim()
            .eq_ignore_ascii_case(name)
            .then(|| value.trim().trim_matches('"'))
    })
}
