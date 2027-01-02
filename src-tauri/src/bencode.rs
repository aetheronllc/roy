//! The format of .torrent files, and of what other clients remember about their torrents.

use std::collections::BTreeMap;

use anyhow::{Context, bail};

#[derive(Debug, PartialEq)]
pub enum Value<'a> {
    Int(i64),
    Bytes(&'a [u8]),
    List(Vec<Value<'a>>),
    Dict(Dict<'a>),
}

pub type Dict<'a> = BTreeMap<&'a [u8], Value<'a>>;

/// Deep enough for anything honest, and far from the end of the stack.
const MAX_DEPTH: usize = 32;

pub fn parse(bytes: &[u8]) -> anyhow::Result<Value<'_>> {
    let mut at = bytes;
    value(&mut at, 0)
}

impl<'a> Value<'a> {
    pub fn dict(&self) -> Option<&Dict<'a>> {
        match self {
            Self::Dict(d) => Some(d),
            _ => None,
        }
    }

    pub fn list(&self) -> &[Value<'a>] {
        match self {
            Self::List(l) => l,
            _ => &[],
        }
    }

    pub fn int(&self) -> Option<i64> {
        match self {
            Self::Int(i) => Some(*i),
            _ => None,
        }
    }

    pub fn bytes(&self) -> Option<&'a [u8]> {
        match self {
            Self::Bytes(b) => Some(b),
            _ => None,
        }
    }

    pub fn text(&self) -> Option<String> {
        Some(String::from_utf8_lossy(self.bytes()?).into_owned())
    }
}

fn value<'a>(at: &mut &'a [u8], depth: usize) -> anyhow::Result<Value<'a>> {
    if depth > MAX_DEPTH {
        bail!("nested too deep");
    }
    match at.first().context("unexpected end")? {
        b'i' => {
            let end = at.iter().position(|b| *b == b'e').context("bad number")?;
            let n = std::str::from_utf8(&at[1..end])?.parse()?;
            *at = &at[end + 1..];
            Ok(Value::Int(n))
        }
        b'l' => {
            *at = &at[1..];
            let mut all = vec![];
            while !ended(at)? {
                all.push(value(at, depth + 1)?);
            }
            Ok(Value::List(all))
        }
        b'd' => {
            *at = &at[1..];
            let mut all = Dict::new();
            while !ended(at)? {
                let key = string(at)?;
                all.insert(key, value(at, depth + 1)?);
            }
            Ok(Value::Dict(all))
        }
        _ => Ok(Value::Bytes(string(at)?)),
    }
}

fn ended(at: &mut &[u8]) -> anyhow::Result<bool> {
    let end = *at.first().context("unexpected end")? == b'e';
    if end {
        *at = &at[1..];
    }
    Ok(end)
}

fn string<'a>(at: &mut &'a [u8]) -> anyhow::Result<&'a [u8]> {
    let colon = at.iter().take(12).position(|b| *b == b':');
    let colon = colon.context("bad string")?;
    let len: usize = std::str::from_utf8(&at[..colon])?.parse()?;
    let rest = &at[colon + 1..];
    let s = rest.get(..len).context("unexpected end")?;
    *at = &rest[len..];
    Ok(s)
}

pub fn put(out: &mut Vec<u8>, s: &[u8]) {
    out.extend(format!("{}:", s.len()).bytes());
    out.extend_from_slice(s);
}

/// The same torrent with other trackers. What makes it the same is the part called "info",
/// which is copied byte for byte.
pub fn with_trackers(torrent: &[u8], trackers: &[String]) -> anyhow::Result<Vec<u8>> {
    let mut at = torrent
        .strip_prefix(b"d")
        .context("error decoding torrent")?;
    let mut info = None;
    while !ended(&mut at)? {
        let key = string(&mut at)?;
        let from = at;
        value(&mut at, 0)?;
        if key == b"info" {
            info = Some(&from[..from.len() - at.len()]);
        }
    }
    let info = info.context("error decoding torrent")?;
    let mut t = b"d".to_vec();
    if let Some(first) = trackers.first() {
        t.extend(b"8:announce");
        put(&mut t, first.as_bytes());
        t.extend(b"13:announce-listl");
        for tracker in trackers {
            t.push(b'l');
            put(&mut t, tracker.as_bytes());
            t.push(b'e');
        }
        t.push(b'e');
    }
    t.extend(b"4:info");
    t.extend_from_slice(info);
    t.push(b'e');
    Ok(t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_others_wrote() {
        let v = parse(b"d1:ai-5e1:bl2:xyi7ee1:cd1:k1:vee").unwrap();
        let d = v.dict().unwrap();
        assert_eq!(d[&b"a"[..]].int(), Some(-5));
        assert_eq!(d[&b"b"[..]].list()[0].text().unwrap(), "xy");
        assert_eq!(
            d[&b"c"[..]].dict().unwrap()[&b"k"[..]].bytes(),
            Some(&b"v"[..])
        );
    }

    #[test]
    fn refuses_nonsense() {
        for bad in [
            &b""[..],
            b"i5",
            b"ie",
            b"5:abc",
            b"99999999999:a",
            b"d1:a",
            b"l",
            b"-1:a",
            b"x",
            b"18446744073709551615:a",
        ] {
            assert!(parse(bad).is_err(), "{}", String::from_utf8_lossy(bad));
        }
        assert!(parse(&b"l".repeat(1_000_000)).is_err());
    }

    #[test]
    fn other_trackers_same_torrent() {
        let old = b"d8:announce3:old4:infod4:name1:x1:zi1ee7:unknowni1ee";
        let new = with_trackers(old, &["http://a".into(), "udp://b".into()]).unwrap();
        assert_eq!(
            String::from_utf8(new).unwrap(),
            "d8:announce8:http://a13:announce-listl8:http://ael7:udp://bee4:infod4:name1:x1:zi1eee"
                .replace("listl8", "listll8")
        );
        assert_eq!(
            with_trackers(old, &[]).unwrap(),
            b"d4:infod4:name1:x1:zi1eee"
        );
        assert!(with_trackers(b"d1:ai1ee", &[]).is_err());
    }
}
