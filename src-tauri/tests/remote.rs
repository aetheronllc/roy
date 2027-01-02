//! A phone with the key gets its way, and nobody else does.

mod common;

use std::{net::Ipv4Addr, sync::Arc, time::Duration};

use common::{MB, Swarm, noise, wait};
use hmac::{Hmac, KeyInit, Mac};
use roy_lib::{
    engine::State,
    remote::{Remote, RemoteView},
};
use serde_json::{Value, json};
use sha2::Sha256;

struct Phone {
    http: reqwest::Client,
    base: String,
    key: Vec<u8>,
    session: String,
    count: u64,
}

impl Phone {
    async fn new(v: &RemoteView) -> Self {
        let (base, key) = v.links[0].split_once("/#k=").unwrap();
        let hex = |i| u8::from_str_radix(&key[i..i + 2], 16).unwrap();
        let http = reqwest::Client::new();
        let hello = http.post(format!("{base}/hello")).send().await.unwrap();
        Self {
            session: hello.text().await.unwrap(),
            http,
            base: base.into(),
            key: (0..key.len()).step_by(2).map(hex).collect(),
            count: 0,
        }
    }

    fn sign(&self, count: u64, body: &str) -> String {
        let mut mac = Hmac::<Sha256>::new_from_slice(&self.key).unwrap();
        mac.update(format!("{}\n{count}\n{body}", self.session).as_bytes());
        let sign: String = mac
            .finalize()
            .into_bytes()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        format!("{}.{count}.{sign}", self.session)
    }

    async fn raw(&self, sign: &str, body: &str) -> reqwest::Response {
        let r = self
            .http
            .post(format!("{}/api", self.base))
            .header("x-roy", sign);
        r.body(body.to_owned()).send().await.unwrap()
    }

    async fn ask(&mut self, body: Value) -> Value {
        self.count += 1;
        let body = body.to_string();
        let r = self.raw(&self.sign(self.count, &body), &body).await;
        assert_eq!(r.status(), 200);
        r.json().await.unwrap()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn only_a_phone_with_the_key() {
    let s = Swarm::new(&[("a.bin", noise(MB, 101))]).await;
    let e = s.engine().await;
    let engine = e.clone();
    let here = || vec![Ipv4Addr::LOCALHOST];
    let path = s.dir.path().join("remote.json");
    let remote = Remote::new(path.clone(), Arc::new(move || Some(engine.clone())), here);
    let v = remote.view();
    assert!(
        !v.on && v.links.is_empty() && v.code.is_empty(),
        "off until asked for"
    );
    remote.set(true).await.unwrap();
    let v = remote.view();
    let side = v.code.len().isqrt();
    assert!(side * side == v.code.len() && side > 20);
    let mut p = Phone::new(&v).await;

    // The page itself is no secret, and has no secret in it.
    let page = p.http.get(format!("{}/", p.base)).send().await.unwrap();
    assert!(
        page.headers()["content-security-policy"]
            .to_str()
            .unwrap()
            .contains("default-src 'none'")
    );
    assert!(
        !page
            .text()
            .await
            .unwrap()
            .contains(v.links[0].split_once("#k=").unwrap().1)
    );

    let list = p.ask(json!({ "do": "list" })).await;
    assert_eq!(list["torrents"], json!([]));

    // Unsigned, signed with another key, changed on the way, or sent a second time.
    let body = r#"{"do":"slow","on":true}"#;
    assert_eq!(p.raw("", body).await.status(), 401);
    let good = p.sign(50, body);
    assert_eq!(
        p.raw(&good, r#"{"do":"slow","on":false}"#).await.status(),
        401
    );
    assert_eq!(
        p.raw(&good.replace(".50.", ".51."), body).await.status(),
        401
    );
    let mut thief = Phone::new(&v).await;
    thief.key[0] ^= 1;
    assert_eq!(thief.raw(&thief.sign(1, body), body).await.status(), 401);
    assert!(!e.settings().slow);
    assert_eq!(p.raw(&good, body).await.status(), 200);
    assert!(e.settings().slow);
    assert_eq!(p.raw(&good, body).await.status(), 401, "a repeated request");
    p.count = 50;

    // A page on the internet that makes its own name lead here.
    let strange = p
        .http
        .post(format!("{}/hello", p.base))
        .header("host", "evil.example");
    assert_eq!(strange.send().await.unwrap().status(), 403);

    // No files of this computer, and no orders Roy does not know.
    for link in [
        "/etc/passwd",
        "C:\\a.torrent",
        "file:///a.torrent",
        s.file(),
    ] {
        let r = p.ask(json!({ "do": "add", "link": link })).await;
        assert!(
            r["error"].as_str().unwrap().contains("not a magnet"),
            "{link}"
        );
    }
    assert!(p.ask(json!({ "do": "remove", "id": 0 })).await["error"].is_string());

    p.ask(json!({ "do": "slow", "on": false })).await;
    p.ask(json!({ "do": "add", "link": s.magnet })).await;
    let (t, _) = wait(&e, "finish", |t| t.state == State::Seeding).await;
    let list = p.ask(json!({ "do": "list" })).await;
    assert_eq!(list["note"]["added"], "Album");
    assert_eq!(list["torrents"][0]["state"], "seeding");
    assert!(
        !list.to_string().contains(&t.folder.display().to_string()),
        "no folders"
    );
    p.ask(json!({ "do": "pause", "id": t.id })).await;
    wait(&e, "pause", |t| t.state == State::Done).await;
    p.ask(json!({ "do": "resume", "id": t.id })).await;
    wait(&e, "start", |t| t.state == State::Seeding).await;

    // Same address after a restart of Roy, or the phone would lose it.
    drop(remote);
    let engine = e.clone();
    tokio::time::sleep(Duration::from_millis(100)).await;
    let remote = Remote::new(path, Arc::new(move || Some(engine.clone())), here);
    remote.follow().await;
    assert_eq!(remote.view().links, v.links);

    // All phones out.
    remote.renew().await.unwrap();
    assert_ne!(remote.view().links, v.links);
    let again = Phone::new(&v).await;
    assert_eq!(again.raw(&again.sign(1, body), body).await.status(), 401);
    remote.set(false).await.unwrap();
    assert!(p.http.get(&p.base).send().await.is_err(), "nobody answers");
}
