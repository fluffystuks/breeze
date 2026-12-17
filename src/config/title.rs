use base64::{engine::general_purpose as b64, Engine};

fn clean(s: &str) -> Option<String> {
    let s = s.trim();
    if s.is_empty()
        || s.chars().count() > 48
        || s.contains(['/', '\\', '?', '#', '&', '='])
        || s.chars().any(|c| {
            c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        || (s.len() >= 28
            && s.bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_')))
    {
        return None;
    }
    Some(s.to_owned())
}

fn profile(value: &str) -> Option<String> {
    let value = value.trim();
    if let Some((key, data)) = value.split_once(':') {
        if key.eq_ignore_ascii_case("base64") {
            let data = data.trim().trim_end_matches('=');
            let bytes = b64::STANDARD_NO_PAD
                .decode(data)
                .or_else(|_| b64::URL_SAFE_NO_PAD.decode(data))
                .ok()?;
            return clean(std::str::from_utf8(&bytes).ok()?);
        }
    }
    clean(value)
}

fn filename(header: &str) -> Option<String> {
    let mut plain = None;
    for part in header.split(';').skip(1) {
        let Some((key, value)) = part.trim().split_once('=') else {
            continue;
        };
        let value = value.trim().trim_matches('"');
        if key.trim().eq_ignore_ascii_case("filename*") {
            let Some((encoding, rest)) = value.split_once('\'') else {
                continue;
            };
            if !encoding.eq_ignore_ascii_case("utf-8") {
                continue;
            }
            let Some((_, encoded)) = rest.split_once('\'') else {
                continue;
            };
            let mut bytes = Vec::new();
            let mut iter = encoded.bytes();
            while let Some(c) = iter.next() {
                bytes.push(if c == b'%' {
                    let hi = (iter.next()? as char).to_digit(16)?;
                    let lo = (iter.next()? as char).to_digit(16)?;
                    (hi * 16 + lo) as u8
                } else {
                    c
                });
            }
            plain = Some(String::from_utf8(bytes).ok()?);
            break;
        } else if key.trim().eq_ignore_ascii_case("filename") {
            plain = Some(value.to_owned());
        }
    }
    let file = plain?;
    let stem = match file.rsplit_once('.') {
        Some((stem, ext))
            if matches!(
                ext.to_ascii_lowercase().as_str(),
                "yaml" | "yml" | "txt" | "json"
            ) =>
        {
            stem
        }
        _ => &file,
    };
    clean(stem)
}

pub(super) fn read(response: &ureq::Response) -> Option<String> {
    response
        .header("Profile-Title")
        .and_then(profile)
        .or_else(|| response.header("Content-Disposition").and_then(filename))
}

#[test]
fn headers() {
    let encoded = b64::STANDARD.encode("Мой VPN");
    assert_eq!(
        profile(&format!("base64:{encoded}")).as_deref(),
        Some("Мой VPN")
    );
    assert_eq!(profile("  My VPN  ").as_deref(), Some("My VPN"));
    assert_eq!(
        filename("attachment; filename=\"Home.yaml\"").as_deref(),
        Some("Home")
    );
    assert_eq!(
        filename("attachment; filename=default; filename*=UTF-8''%D0%AF%20VPN.txt").as_deref(),
        Some("Я VPN")
    );
    for input in [
        "base64:!",
        "https://example.invalid/secret",
        "a\nb",
        "token=secret",
        "",
    ] {
        assert!(profile(input).is_none())
    }
}
