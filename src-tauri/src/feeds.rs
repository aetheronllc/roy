//! Subscriptions: pages that list new torrents, such as the episodes of a series. Roy looks at
//! them from time to time and downloads what fits.
//!
//! A feed is written by strangers, and here nobody looks at a link before it is opened. So only
//! magnet and web links count, and a feed cannot send Roy to machines in the local network.

use std::{
    collections::{HashMap, HashSet},
    net::IpAddr,
    path::PathBuf,
    sync::Arc,
    time::Duration,
};

use anyhow::{Context, bail};
use parking_lot::Mutex;
use quick_xml::{Reader, events::Event as Xml};
use serde::{Deserialize, Serialize};
use tokio::sync::Semaphore;

use crate::{
    engine::{Engine, now, printable},
    safety::Risk,
    settings,
};

pub const EVERY: Duration = Duration::from_secs(20 * 60);
const MAX_BYTES: usize = 8 << 20;
const MAX_ITEMS: usize = 1000;
const MAX_FEEDS: usize = 200;
/// How long to look for someone who has the list of files. Next time Roy tries again.
const PATIENCE: Duration = Duration::from_secs(15 * 60);

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Feed {
    pub url: String,
    pub title: String,
    /// Download what fits by itself.
    pub auto: bool,
    /// Words that have to be in the title, all of them.
    pub must: String,
    /// Words of which none may be there.
    pub must_not: String,
    /// The same episode often comes in several versions. Take the first.
    pub once: bool,
    /// Empty: the usual one.
    pub folder: PathBuf,
    /// Dealt with: downloaded, or there before the subscription.
    seen: Vec<String>,
    episodes: Vec<String>,
}

/// What the user may change.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Change {
    pub auto: bool,
    pub must: String,
    pub must_not: String,
    pub once: bool,
    pub folder: PathBuf,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub key: String,
    pub title: String,
    pub link: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct ItemView {
    pub title: String,
    pub link: String,
    pub fits: bool,
    pub seen: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct View {
    #[serde(flatten)]
    pub feed: Feed,
    pub items: Vec<ItemView>,
    /// None until the first look in this run.
    pub checked_at: Option<u64>,
    pub error: Option<String>,
}

#[derive(Default)]
struct Look {
    items: Vec<Item>,
    at: u64,
    error: Option<String>,
}

pub struct Feeds {
    path: PathBuf,
    list: Mutex<Vec<Feed>>,
    looks: Mutex<HashMap<String, Look>>,
    /// Being downloaded right now, by feed and key.
    busy: Mutex<HashSet<(String, String)>>,
    places: Arc<Semaphore>,
}

impl Feeds {
    pub fn load(path: PathBuf) -> Self {
        Self {
            list: Mutex::new(settings::load(&path)),
            path,
            looks: Default::default(),
            busy: Default::default(),
            places: Arc::new(Semaphore::new(4)),
        }
    }

    /// The addresses may hold a personal key, so the file is private.
    fn save(&self) -> anyhow::Result<()> {
        let copy = self.list.lock().clone();
        settings::save(&self.path, &copy).context("cannot write to the disk")
    }

    pub fn is_empty(&self) -> bool {
        self.list.lock().is_empty()
    }

    pub fn view(&self) -> Vec<View> {
        let looks = self.looks.lock();
        let view = |f: &Feed| {
            let look = looks.get(&f.url);
            let items = look.map(|l| &l.items[..]).unwrap_or_default();
            View {
                items: items
                    .iter()
                    .map(|i| ItemView {
                        title: i.title.clone(),
                        link: i.link.clone(),
                        fits: fits(f, &i.title),
                        seen: f.seen.contains(&i.key),
                    })
                    .collect(),
                checked_at: look.filter(|l| l.at > 0).map(|l| l.at),
                error: look.and_then(|l| l.error.clone()),
                feed: Feed {
                    seen: vec![],
                    episodes: vec![],
                    ..f.clone()
                },
            }
        };
        self.list.lock().iter().map(view).collect()
    }

    /// Subscribes. What is there already is not downloaded, only what comes later.
    pub async fn add(&self, engine: &Engine, url: &str) -> anyhow::Result<()> {
        let url = url::Url::parse(url.trim()).ok();
        let url = url.filter(|u| matches!(u.scheme(), "http" | "https") && u.host_str().is_some());
        let url = url.context("this is not a web address")?.to_string();
        if self.list.lock().iter().any(|f| f.url == url) {
            bail!("this subscription is there already");
        }
        if self.list.lock().len() >= MAX_FEEDS {
            bail!("too many subscriptions");
        }
        let (title, items) = fetch(engine, &url).await?;
        let feed = Feed {
            title,
            once: true,
            seen: items.iter().map(|i| i.key.clone()).collect(),
            url: url.clone(),
            ..Default::default()
        };
        self.list.lock().push(feed);
        let look = Look {
            items,
            at: now(),
            error: None,
        };
        self.looks.lock().insert(url, look);
        self.save()
    }

    pub fn change(&self, url: &str, c: Change) -> anyhow::Result<()> {
        if !c.folder.as_os_str().is_empty() && !c.folder.is_absolute() {
            bail!("the download folder must be a full path");
        }
        self.with(url, |f| {
            f.auto = c.auto;
            f.must = c.must;
            f.must_not = c.must_not;
            f.once = c.once;
            f.folder = c.folder;
        });
        self.save()
    }

    pub fn remove(&self, url: &str) -> anyhow::Result<()> {
        self.list.lock().retain(|f| f.url != url);
        self.looks.lock().remove(url);
        self.save()
    }

    fn with(&self, url: &str, f: impl FnOnce(&mut Feed)) {
        if let Some(feed) = self.list.lock().iter_mut().find(|f| f.url == url) {
            f(feed);
        }
    }

    /// Looks at every feed once and starts downloading what fits. Returns when the feeds are
    /// read; the downloads go on. `news` is called whenever there is something new to show.
    pub async fn check(
        self: &Arc<Self>,
        engine: &Arc<Engine>,
        news: impl Fn() + Clone + Send + 'static,
    ) {
        let urls: Vec<String> = self.list.lock().iter().map(|f| f.url.clone()).collect();
        for url in urls {
            let found = fetch(engine, &url).await;
            {
                let mut g = self.looks.lock();
                let look = g.entry(url.clone()).or_default();
                match found {
                    Ok((_, items)) => {
                        *look = Look {
                            items,
                            at: now(),
                            error: None,
                        }
                    }
                    Err(e) => look.error = Some(format!("{e:#}")),
                }
            }
            news();
            self.take_new(engine, &url, news.clone());
        }
    }

    /// Starts downloading what fits in the last look at a feed.
    pub fn take_new(
        self: &Arc<Self>,
        engine: &Arc<Engine>,
        url: &str,
        news: impl Fn() + Clone + Send + 'static,
    ) {
        let Some(feed) = self.list.lock().iter().find(|f| f.url == url).cloned() else {
            return;
        };
        let items = self.looks.lock().get(url).map(|l| l.items.clone());
        for item in wanted(&feed, &items.unwrap_or_default()) {
            let job = (feed.url.clone(), item.key.clone());
            if !self.busy.lock().insert(job.clone()) {
                continue;
            }
            let (me, engine, feed, news) =
                (self.clone(), engine.clone(), feed.clone(), news.clone());
            tokio::spawn(async move {
                let _place = me.places.clone().acquire_owned().await;
                let done = tokio::time::timeout(PATIENCE, download(&engine, &feed, &item)).await;
                match done.context("nobody has this torrent yet").flatten() {
                    Ok(()) => {
                        me.with(&feed.url, |f| {
                            f.seen.push(item.key);
                            // Only what has left the feed long ago is forgotten.
                            let extra = f.seen.len().saturating_sub(5 * MAX_ITEMS);
                            f.seen.drain(..extra);
                            f.episodes.extend(episode(&item.title));
                        });
                        if let Err(e) = me.save() {
                            tracing::error!("cannot save the subscriptions: {e:#}");
                        }
                    }
                    Err(e) => tracing::info!("{} will be tried again: {e:#}", item.title),
                }
                me.busy.lock().remove(&job);
                news();
            });
        }
    }
}

async fn download(engine: &Engine, feed: &Feed, item: &Item) -> anyhow::Result<()> {
    let found = engine.preview(&item.link).await?;
    if found.existing.is_some() {
        engine.forget_preview(&found.hash);
        return Ok(());
    }
    // Nobody is looking, so anything that pretends to be something else stays out.
    let honest = found
        .files
        .iter()
        .filter(|f| f.risk != Some(Risk::Disguised));
    let honest: Vec<usize> = honest.map(|f| f.id).collect();
    if honest.is_empty() {
        engine.forget_preview(&found.hash);
        return Ok(());
    }
    let only = (honest.len() < found.files.len()).then_some(honest);
    let folder = match feed.folder.as_os_str().is_empty() {
        true => engine.settings().folder,
        false => feed.folder.clone(),
    };
    engine.add(&found.hash, &folder, only, false).await?;
    Ok(())
}

/// New items that fit, each episode once.
fn wanted(feed: &Feed, items: &[Item]) -> Vec<Item> {
    if !feed.auto {
        return vec![];
    }
    let mut episodes: HashSet<String> = feed.episodes.iter().cloned().collect();
    let new = items
        .iter()
        .filter(|i| !feed.seen.contains(&i.key) && fits(feed, &i.title));
    new.filter(|i| match episode(&i.title) {
        Some(e) if feed.once => episodes.insert(e),
        _ => true,
    })
    .cloned()
    .collect()
}

pub fn fits(feed: &Feed, title: &str) -> bool {
    let title = title.to_lowercase();
    let words = |s: &str| {
        let s = s.to_lowercase();
        s.split([' ', ','])
            .filter(|w| !w.is_empty())
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    words(&feed.must).iter().all(|w| title.contains(w))
        && !words(&feed.must_not).iter().any(|w| title.contains(w))
}

/// "The.Show.S01E02.1080p" and "the show 1x02 720p" are the same episode: "the show 1 2".
fn episode(title: &str) -> Option<String> {
    let t: Vec<char> = title.to_lowercase().chars().collect();
    let number = |mut i: usize| {
        let from = i;
        while i < t.len() && i - from < 4 && t[i].is_ascii_digit() {
            i += 1;
        }
        let n: String = t[from..i].iter().collect();
        n.parse::<u32>().ok().map(|n| (n, i))
    };
    for i in 0..t.len() {
        if i > 0 && t[i - 1].is_alphanumeric() {
            continue;
        }
        let season = match t[i] {
            's' => number(i + 1),
            _ => number(i),
        };
        let Some((season, mut at)) = season else {
            continue;
        };
        let sign = if t[i] == 's' { 'e' } else { 'x' };
        while t[i] == 's' && at < t.len() && matches!(t[at], ' ' | '.') {
            at += 1;
        }
        if t.get(at) != Some(&sign) {
            continue;
        }
        let Some((n, end)) = number(at + 1) else {
            continue;
        };
        if t.get(end).is_some_and(|c| c.is_alphanumeric()) {
            continue; // 1920x1080p
        }
        let name: String = t[..i]
            .iter()
            .map(|c| if c.is_alphanumeric() { *c } else { ' ' })
            .collect();
        let name: Vec<&str> = name.split_whitespace().collect();
        return Some(format!("{} {season} {n}", name.join(" ")));
    }
    None
}

async fn fetch(engine: &Engine, url: &str) -> anyhow::Result<(String, Vec<Item>)> {
    let client = engine.route().client()?;
    let mut r = client.get(url).send().await?.error_for_status()?;
    let charset = r
        .headers()
        .get("content-type")
        .and_then(|t| t.to_str().ok())
        .and_then(charset);
    let mut bytes = vec![];
    while let Some(part) = r.chunk().await? {
        if bytes.len() + part.len() > MAX_BYTES {
            bail!("this page is too big for a subscription");
        }
        bytes.extend_from_slice(&part);
    }
    let (title, items) = parse(&decode(&bytes, charset.as_deref()))?;
    let items = items
        .into_iter()
        .filter(|i| outside(&i.link, url))
        .collect();
    let host = url::Url::parse(url)?
        .host_str()
        .unwrap_or_default()
        .to_owned();
    Ok((if title.is_empty() { host } else { title }, items))
}

/// What comes after "charset=" or "encoding=".
fn charset(s: &str) -> Option<String> {
    let lower = s.to_lowercase();
    let at = lower
        .find("charset=")
        .map(|i| i + 8)
        .or(lower.find("encoding=").map(|i| i + 9))?;
    let name = lower[at..].trim_start_matches(['"', '\'']);
    let end = name.find(['"', '\'', ';', ' ', '?']).unwrap_or(name.len());
    Some(name[..end].to_owned())
}

/// Older trackers still write in windows-1251.
fn decode(bytes: &[u8], charset_sent: Option<&str>) -> String {
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(200)]);
    let named = head.find("?>").and_then(|end| charset(&head[..end]));
    let name = named.as_deref().or(charset_sent).unwrap_or("utf-8");
    let encoding = encoding_rs::Encoding::for_label(name.as_bytes()).unwrap_or(encoding_rs::UTF_8);
    encoding.decode(bytes).0.into_owned()
}

/// Reads RSS and Atom. Returns the title and the items that have a link Roy can open.
fn parse(xml: &str) -> anyhow::Result<(String, Vec<Item>)> {
    #[derive(Default)]
    struct Raw {
        title: String,
        guid: String,
        link: String,
        magnet: String,
        file: String,
    }
    let mut r = Reader::from_str(xml);
    r.config_mut().check_end_names = false;
    let (mut title, mut items) = (String::new(), vec![]);
    let mut item: Option<Raw> = None;
    let mut path: Vec<String> = vec![];
    let mut is_feed = false;
    loop {
        let event = r.read_event().context("this page is not a subscription")?;
        let empty = matches!(event, Xml::Empty(_));
        match event {
            Xml::Eof => break,
            Xml::Start(e) | Xml::Empty(e) => {
                let name = e.local_name().as_ref().to_lowercase();
                is_feed |= matches!(name.as_str(), "rss" | "feed" | "rdf");
                if matches!(name.as_str(), "item" | "entry") {
                    item = Some(Raw::default());
                }
                if let Some(i) = &mut item {
                    let attr = |key: &str| {
                        let mut all = e.attributes();
                        let all = all.with_checks(false).flatten();
                        let mut found = all.filter(|a| a.key.as_ref() == key);
                        let value = found.next()?.value.into_owned();
                        quick_xml::escape::unescape(&value)
                            .ok()
                            .map(|v| v.into_owned())
                    };
                    match name.as_str() {
                        "enclosure" => i.file = attr("url").unwrap_or_default(),
                        "link" => {
                            let to = attr("href").unwrap_or_default();
                            match attr("rel").as_deref() {
                                Some("enclosure") => i.file = to,
                                _ if i.link.is_empty() => i.link = to,
                                _ => {}
                            }
                        }
                        _ => {}
                    }
                }
                if !empty {
                    if path.len() > 64 {
                        bail!("this page is not a subscription");
                    }
                    path.push(name);
                }
            }
            Xml::End(e) => {
                let name = e.local_name().as_ref().to_lowercase();
                // Forgives tags left open in between.
                if let Some(at) = path.iter().rposition(|p| *p == name) {
                    path.truncate(at);
                }
                if matches!(name.as_str(), "item" | "entry")
                    && let Some(i) = item.take()
                {
                    let all = [i.magnet, i.file, i.link.clone(), i.guid.clone()];
                    let mut links = all.iter().map(|l| l.trim());
                    let link = links
                        .clone()
                        .find(|l| is_magnet(l))
                        .or_else(|| links.find(|l| is_web(l)));
                    if let Some(link) = link.filter(|_| items.len() < MAX_ITEMS) {
                        let key = [i.guid.trim(), link].into_iter().find(|k| !k.is_empty());
                        items.push(Item {
                            key: key.unwrap_or_default().to_owned(),
                            title: printable(
                                i.title
                                    .split_whitespace()
                                    .collect::<Vec<_>>()
                                    .join(" ")
                                    .as_str(),
                            ),
                            link: link.to_owned(),
                        });
                    }
                }
            }
            Xml::Text(_) | Xml::CData(_) | Xml::GeneralRef(_) => {
                let text = match &event {
                    Xml::Text(t) => t.to_string(),
                    Xml::CData(t) => t.to_string(),
                    Xml::GeneralRef(t) => {
                        let raw = format!("&{};", &**t);
                        quick_xml::escape::unescape(&raw)
                            .map(|s| s.into_owned())
                            .unwrap_or(raw)
                    }
                    _ => unreachable!(),
                };
                let here = path.last().map(String::as_str).unwrap_or_default();
                match (&mut item, here) {
                    (Some(i), "title") => i.title += &text,
                    (Some(i), "guid" | "id") => i.guid += &text,
                    (Some(i), "link") => i.link += &text,
                    (Some(i), "magneturi" | "magneturl") => i.magnet += &text,
                    (None, "title") if path.len() <= 3 => title += &text,
                    _ => {}
                }
            }
            _ => {}
        }
    }
    if !is_feed {
        bail!("this page is not a subscription");
    }
    let short: String = printable(title.trim()).chars().take(120).collect();
    Ok((short, items))
}

fn is_magnet(l: &str) -> bool {
    l.get(..8)
        .is_some_and(|s| s.eq_ignore_ascii_case("magnet:?"))
}

fn is_web(l: &str) -> bool {
    url::Url::parse(l).is_ok_and(|u| matches!(u.scheme(), "http" | "https"))
}

/// Whether a link leads out to the internet. A feed from the local network may point back to
/// where it came from, and only there.
fn outside(link: &str, feed: &str) -> bool {
    if is_magnet(link) {
        return true;
    }
    let (Ok(link), Ok(feed)) = (url::Url::parse(link), url::Url::parse(feed)) else {
        return false;
    };
    let Some(host) = link.host() else {
        return false;
    };
    if feed.host().is_some_and(|f| f == host) {
        return true;
    }
    match host {
        url::Host::Domain(d) => {
            let d = d.trim_end_matches('.').to_lowercase();
            d.contains('.')
                && !["local", "localhost", "internal", "lan", "home"]
                    .iter()
                    .any(|t| d.ends_with(&format!(".{t}")))
        }
        url::Host::Ipv4(a) => !is_local(a.into()),
        url::Host::Ipv6(a) => !is_local(a.into()),
    }
}

/// Addresses that lead to this computer or the network around it.
pub fn is_local(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(a) => {
            let shared = a.octets()[0] == 100 && a.octets()[1] & 0xc0 == 64;
            a.is_private() || a.is_loopback() || a.is_link_local() || a.is_unspecified() || shared
        }
        IpAddr::V6(a) => match a.to_ipv4_mapped() {
            Some(v4) => is_local(v4.into()),
            None => {
                a.is_loopback()
                    || a.is_unspecified()
                    || a.is_unique_local()
                    || a.is_unicast_link_local()
            }
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(title: &str) -> Item {
        Item {
            key: title.into(),
            title: title.into(),
            link: String::new(),
        }
    }

    #[test]
    fn reads_rss() {
        let xml = r#"<?xml version="1.0"?><rss xmlns:torrent="http://x"><channel>
            <title>My &amp; shows</title><image><title>no</title></image>
            <item><title>A S01E01</title><link>https://t.example/page/1</link><guid>g1</guid>
              <enclosure url="https://t.example/1.torrent?a=1&amp;b=2" type="application/x-bittorrent"/></item>
            <item><title><![CDATA[B <b> & c]]></title><link>https://t.example/2</link>
              <torrent:magnetURI>magnet:?xt=urn:btih:00&amp;dn=b</torrent:magnetURI></item>
            <item><title>bad</title><link>C:\secret.torrent</link></item>
            <item><title>bad</title><link>file:///etc/passwd</link></item>
            </channel></rss>"#;
        let (title, items) = parse(xml).unwrap();
        assert_eq!(title, "My & shows");
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].link, "https://t.example/1.torrent?a=1&b=2");
        assert_eq!(
            (items[0].key.as_str(), items[1].title.as_str()),
            ("g1", "B <b> & c")
        );
        assert_eq!(items[1].link, "magnet:?xt=urn:btih:00&dn=b");
    }

    #[test]
    fn reads_atom_and_old_encodings() {
        let xml = r#"<?xml version="1.0" encoding="windows-1251"?><feed><title>Кино</title>
            <entry><title>Фильм</title><id>7</id><link href="https://t.example/7"/>
            <link rel="enclosure" href="https://t.example/7.torrent"/></entry></feed>"#;
        let (bytes, ..) = encoding_rs::WINDOWS_1251.encode(xml);
        let (title, items) = parse(&decode(&bytes, None)).unwrap();
        assert_eq!((title.as_str(), items[0].title.as_str()), ("Кино", "Фильм"));
        assert_eq!(items[0].link, "https://t.example/7.torrent");
    }

    #[test]
    fn refuses_other_pages() {
        for bad in [
            "",
            "hello",
            "<html><title>x</title></html>",
            "<rss><channel",
            "{}",
        ] {
            let r = parse(bad);
            assert!(r.is_err() || r.unwrap().1.is_empty(), "{bad}");
        }
        assert!(parse("<html><body/></html>").is_err());
        let bomb = r#"<!DOCTYPE x [<!ENTITY a "aaaaaaaaaa"><!ENTITY b "&a;&a;&a;">]>
            <rss><channel><title>&b;</title></channel></rss>"#;
        assert!(parse(bomb).is_ok_and(|(t, _)| t.len() < 10));
        assert!(parse(&"<a>".repeat(100_000)).is_err());
    }

    #[test]
    fn stays_out_of_the_local_network() {
        let feed = "https://t.example/rss";
        for bad in [
            "http://127.0.0.1/a",
            "http://192.168.1.1/reboot",
            "http://[::1]/",
            "http://router/",
            "http://localhost:8080/x",
            "http://10.0.0.5/",
            "http://[::ffff:10.0.0.5]/",
            "http://nas.local/",
            "http://169.254.169.254/latest",
            "http://0x7f.1/",
            "ftp:x",
        ] {
            assert!(!outside(bad, feed), "{bad}");
        }
        assert!(outside("https://cdn.example/1.torrent", feed));
        assert!(outside("magnet:?xt=urn:btih:00", feed));
        assert!(outside(
            "http://192.168.1.5/1.torrent",
            "http://192.168.1.5/rss"
        ));
        assert!(!outside(
            "http://192.168.1.1/1.torrent",
            "http://192.168.1.5/rss"
        ));
    }

    #[test]
    fn episodes() {
        for (t, want) in [
            ("The.Show.S01E02.1080p.WEB", Some("the show 1 2")),
            ("the show 1x02 720p", Some("the show 1 2")),
            ("The Show S01 E02", Some("the show 1 2")),
            ("Сериал / S3E14 [WEB]", Some("сериал 3 14")),
            ("Film 2020 1920x1080", Some("film 2020 1920 1080")),
            ("Film 1920x1080p", None),
            ("Best of 2020", None),
            ("s", None),
        ] {
            assert_eq!(episode(t).as_deref(), want, "{t}");
        }
    }

    #[test]
    fn takes_what_fits_once() {
        let f = Feed {
            auto: true,
            once: true,
            must: "show 1080p".into(),
            must_not: "cam, ts-rip".into(),
            seen: vec!["Show S01E01 1080p".into()],
            episodes: vec!["show 1 2".into()],
            ..Default::default()
        };
        let items = [
            "Show S01E01 1080p",
            "Show S01E02 1080p x265",
            "Show S01E03 720p",
            "Show S01E03 1080p",
            "Show.S01E03.1080p.REPACK",
            "Show S01E04 1080p CAM",
            "SHOW special 1080p",
        ]
        .map(item);
        let titles = |f: &Feed| {
            wanted(f, &items)
                .into_iter()
                .map(|i| i.title)
                .collect::<Vec<_>>()
        };
        assert_eq!(titles(&f), ["Show S01E03 1080p", "SHOW special 1080p"]);
        assert_eq!(
            titles(&Feed {
                once: false,
                ..f.clone()
            })
            .len(),
            4
        );
        assert!(titles(&Feed { auto: false, ..f }).is_empty());
    }
}
