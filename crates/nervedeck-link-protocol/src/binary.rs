//! The raw-bytes frames of a link in binary mode. A frame is `[kind][body]`.
//!
//! * kind 1, **asset**: `[1][flags][name length][name][bytes]`: one image, sent just before the
//!   answer of the command that needs it.
//! * kind 2, **event with assets**: `[2][json length u32][event JSON][count u16]` then per asset
//!   `[flags][name length][name][length u32][bytes]`. The event and the images it names arrive as
//!   one frame, so a client has the images the moment it handles the event (no empty moment).
//!
//! `flags` bit 0 = live: an image that is shown once (a gauge redrawn every second), not worth
//! keeping on disk.

pub const KIND_ASSET: u8 = 1;
pub const KIND_EVENT_ASSETS: u8 = 2;
pub const FLAG_LIVE: u8 = 1;

/// One image of a frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asset {
    pub name: String,
    pub live: bool,
    pub bytes: Vec<u8>,
}

fn push_asset_head(out: &mut Vec<u8>, name: &str, live: bool) -> Option<()> {
    let n = name.len();
    if n == 0 || n > 255 {
        return None;
    }
    out.push(u8::from(live) * FLAG_LIVE);
    out.push(n as u8);
    out.extend_from_slice(name.as_bytes());
    Some(())
}

/// Encode an asset frame. None if the name is empty or longer than 255 bytes.
pub fn asset(name: &str, live: bool, bytes: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(3 + name.len() + bytes.len());
    out.push(KIND_ASSET);
    push_asset_head(&mut out, name, live)?;
    out.extend_from_slice(bytes);
    Some(out)
}

/// Decode an asset frame.
pub fn parse_asset(frame: &[u8]) -> Option<Asset> {
    let (&kind, rest) = frame.split_first()?;
    if kind != KIND_ASSET {
        return None;
    }
    let (&flags, rest) = rest.split_first()?;
    let (&n, rest) = rest.split_first()?;
    if rest.len() < n as usize {
        return None;
    }
    let (name, bytes) = rest.split_at(n as usize);
    Some(Asset { name: std::str::from_utf8(name).ok()?.to_owned(), live: flags & FLAG_LIVE != 0, bytes: bytes.to_vec() })
}

/// Encode an event (its JSON text) together with the images it names.
pub fn event_with_assets(json: &str, assets: &[Asset]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(8 + json.len() + assets.iter().map(|a| a.bytes.len() + 8 + a.name.len()).sum::<usize>());
    out.push(KIND_EVENT_ASSETS);
    out.extend_from_slice(&u32::try_from(json.len()).ok()?.to_be_bytes());
    out.extend_from_slice(json.as_bytes());
    out.extend_from_slice(&u16::try_from(assets.len()).ok()?.to_be_bytes());
    for a in assets {
        push_asset_head(&mut out, &a.name, a.live)?;
        out.extend_from_slice(&u32::try_from(a.bytes.len()).ok()?.to_be_bytes());
        out.extend_from_slice(&a.bytes);
    }
    Some(out)
}

/// The event JSON of an event-with-assets frame, without decoding the images (the host filters
/// events by name before sending them).
pub fn event_json(frame: &[u8]) -> Option<&str> {
    if *frame.first()? != KIND_EVENT_ASSETS {
        return None;
    }
    let len = u32::from_be_bytes(frame.get(1..5)?.try_into().ok()?) as usize;
    std::str::from_utf8(frame.get(5..5 + len)?).ok()
}

/// Decode an event-with-assets frame into the event JSON and its images.
pub fn parse_event_assets(frame: &[u8]) -> Option<(String, Vec<Asset>)> {
    let json = event_json(frame)?;
    let mut at = 5 + json.len();
    let count = u16::from_be_bytes(frame.get(at..at + 2)?.try_into().ok()?) as usize;
    at += 2;
    let mut assets = Vec::with_capacity(count);
    for _ in 0..count {
        let flags = *frame.get(at)?;
        let n = *frame.get(at + 1)? as usize;
        let name = std::str::from_utf8(frame.get(at + 2..at + 2 + n)?).ok()?.to_owned();
        at += 2 + n;
        let len = u32::from_be_bytes(frame.get(at..at + 4)?.try_into().ok()?) as usize;
        at += 4;
        let bytes = frame.get(at..at + len)?.to_vec();
        at += len;
        assets.push(Asset { name, live: flags & FLAG_LIVE != 0, bytes });
    }
    Some((json.to_owned(), assets))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asset_frames_round_trip() {
        let f = asset("ab12", true, &[9, 8, 7]).unwrap();
        assert_eq!(f, [1, 1, 4, b'a', b'b', b'1', b'2', 9, 8, 7]);
        assert_eq!(parse_asset(&f), Some(Asset { name: "ab12".into(), live: true, bytes: vec![9, 8, 7] }));
        assert!(asset("", false, &[]).is_none() && parse_asset(&[2, 0]).is_none() && parse_asset(&[1, 0, 5, b'a']).is_none());
    }

    /// The frames the TypeScript client's test (`typescript/client/test/assets.test.mjs`) parses.
    #[test]
    fn frames_match_the_typescript_fixtures() {
        let hex = |b: &[u8]| b.iter().map(|x| format!("{x:02x}")).collect::<String>();
        let a = asset("ab", true, &[7, 8]).unwrap();
        assert_eq!(hex(&a), "0101026162" .to_owned() + "0708");
        let e = event_with_assets(
            r#"{"event":"x"}"#,
            &[Asset { name: "n".into(), live: false, bytes: vec![1, 2, 3] }, Asset { name: "mm".into(), live: true, bytes: vec![] }],
        )
        .unwrap();
        assert_eq!(
            hex(&e),
            "02".to_owned() + "0000000d" + &hex(br#"{"event":"x"}"#) + "0002" + "00016e00000003010203" + "01026d6d00000000"
        );
    }

    #[test]
    fn an_event_and_its_images_are_one_frame() {
        let json = r#"{"event":"deck-tiles","payload":{"é":1}}"#;
        let assets = vec![
            Asset { name: "a1".into(), live: false, bytes: vec![1; 300] },
            Asset { name: "b2".into(), live: true, bytes: vec![] },
        ];
        let f = event_with_assets(json, &assets).unwrap();
        assert_eq!(event_json(&f), Some(json));
        assert_eq!(parse_event_assets(&f), Some((json.to_owned(), assets)));
        assert_eq!(parse_event_assets(&f[..f.len() - 1]), None, "a cut frame is refused");
        assert_eq!(event_json(&[1, 0]), None);
    }
}
