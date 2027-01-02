//! Which way Roy reaches the internet: directly, only through a VPN, or only through a proxy.
//!
//! With a VPN or a proxy the rule is "this way or not at all". Whatever cannot be sent that way
//! is switched off, and while the way itself is missing nothing is sent.

use std::{net::Ipv4Addr, time::Duration};

use anyhow::{Context, bail};
use network_interface::{Addr, NetworkInterface, NetworkInterfaceConfig};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use serde::Serialize;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
};

use crate::{
    feeds::is_local,
    settings::{RouteKind, Settings},
};

#[derive(Clone, Debug, PartialEq)]
pub enum Route {
    Direct,
    /// Every socket is tied to this interface.
    Vpn(Link),
    /// A `socks5h://` address, so that names are looked up on the other side too.
    Proxy(String),
    /// The VPN is down or the proxy is not set up. Nothing goes out.
    Blocked,
}

/// A network interface with an address on it, which is what a connected VPN looks like.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Link {
    pub name: String,
    pub index: u32,
    /// None for an interface that has IPv6 only.
    pub v4: Option<Ipv4Addr>,
    /// By its name this is a VPN and not a network card.
    pub vpn: bool,
}

/// Interfaces that are up, VPNs first.
pub fn links() -> Vec<Link> {
    let mut all: Vec<Link> = NetworkInterface::show()
        .unwrap_or_default()
        .into_iter()
        .filter(|i| !i.internal)
        .filter_map(|i| {
            let v4 = i.addr.iter().find_map(|a| match a {
                Addr::V4(a) if !a.ip.is_link_local() && !a.ip.is_loopback() => Some(a.ip),
                _ => None,
            });
            let v6 = i
                .addr
                .iter()
                .any(|a| matches!(a, Addr::V6(a) if !a.ip.is_unicast_link_local() && !a.ip.is_loopback()));
            (v4.is_some() || v6).then(|| Link {
                vpn: looks_like_vpn(&i.name),
                name: i.name,
                index: i.index,
                v4,
            })
        })
        .collect();
    all.sort_by(|a, b| b.vpn.cmp(&a.vpn).then_with(|| a.name.cmp(&b.name)));
    all.dedup_by(|a, b| a.name == b.name);
    all
}

fn looks_like_vpn(name: &str) -> bool {
    const SIGNS: &[&str] = &[
        "vpn",
        "tun",
        "tap",
        "wg",
        "awg",
        "ppp",
        "wireguard",
        "amnezia",
        "nord",
        "proton",
        "mullvad",
        "tailscale",
        "warp",
        "outline",
        "zerotier",
        "ipsec",
    ];
    let name = name.to_lowercase();
    SIGNS.iter().any(|s| name.contains(s))
}

impl Route {
    /// The way the settings ask for, as things are right now.
    pub fn now(s: &Settings) -> Self {
        match s.route {
            RouteKind::Direct => Self::Direct,
            RouteKind::Vpn => links()
                .into_iter()
                .find(|l| l.name == s.vpn)
                // Windows ties sockets to an interface for IPv4 only.
                .filter(|l| !cfg!(windows) || l.v4.is_some())
                .map_or(Self::Blocked, Self::Vpn),
            RouteKind::Proxy => proxy_url(s).map_or(Self::Blocked, Self::Proxy),
        }
    }

    /// For everything Roy asks the web itself, and for HTTP trackers.
    pub fn client(&self) -> anyhow::Result<reqwest::Client> {
        let b = reqwest::Client::builder()
            .user_agent(concat!("Roy/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(90))
            .redirect(reqwest::redirect::Policy::custom(|step| {
                // A stranger's page must not lead to the router or to this very computer.
                let local = |u: &url::Url| match u.host() {
                    Some(url::Host::Ipv4(a)) => is_local(a.into()),
                    Some(url::Host::Ipv6(a)) => is_local(a.into()),
                    Some(url::Host::Domain(d)) => !d.contains('.'),
                    None => true,
                };
                if step.previous().len() > 10 {
                    step.error("too many redirects")
                } else if local(step.url()) && !step.previous().iter().all(local) {
                    step.error("the page leads to the local network")
                } else {
                    step.follow()
                }
            }));
        let b = match self {
            Self::Direct => b,
            #[cfg(not(windows))]
            Self::Vpn(l) => b.no_proxy().interface(&l.name),
            // Windows sends from an address only through the interface that has it.
            #[cfg(windows)]
            Self::Vpn(l) => b
                .no_proxy()
                .local_address(std::net::IpAddr::from(l.v4.context("no IPv4 address")?)),
            Self::Proxy(url) => b.proxy(reqwest::Proxy::all(url)?),
            Self::Blocked => bail!(crate::engine::BLOCKED),
        };
        Ok(b.build()?)
    }
}

/// Checks the proxy settings and puts them together.
pub fn proxy_url(s: &Settings) -> anyhow::Result<String> {
    let (host, port) = s
        .proxy
        .trim()
        .rsplit_once(':')
        .context("the proxy address needs a port")?;
    let port: u16 = port.parse().context("the proxy address needs a port")?;
    let odd = |c: char| c.is_whitespace() || "/@?#\\".contains(c);
    if host.is_empty() || port == 0 || host.contains(odd) {
        bail!("this is not a proxy address");
    }
    let (user, pass) = (s.proxy_user.as_str(), s.proxy_pass.as_str());
    if user.is_empty() != pass.is_empty() {
        bail!("the proxy needs both a login and a password, or neither");
    }
    let escape = |s| utf8_percent_encode(s, NON_ALPHANUMERIC);
    let login = match user {
        "" => String::new(),
        _ => format!("{}:{}@", escape(user), escape(pass)),
    };
    let url = url::Url::parse(&format!("socks5h://{login}{host}:{port}"))
        .map_err(|_| anyhow::anyhow!("this is not a proxy address"))?;
    Ok(url.to_string())
}

/// Says hello to the proxy, and logs in if there is a login. Goes no further than the proxy.
pub async fn check_proxy(s: &Settings) -> anyhow::Result<()> {
    proxy_url(s)?;
    let talk = async {
        let mut c = TcpStream::connect(s.proxy.trim())
            .await
            .context("the proxy does not answer")?;
        let (user, pass) = (s.proxy_user.as_bytes(), s.proxy_pass.as_bytes());
        let login = !user.is_empty();
        c.write_all(if login { &[5, 2, 0, 2] } else { &[5, 1, 0] })
            .await?;
        let mut answer = [0; 2];
        c.read_exact(&mut answer)
            .await
            .context("this is not a SOCKS5 proxy")?;
        match answer {
            [5, 0] => Ok(()),
            [5, 2] if login => {
                let len = |b: &[u8]| u8::try_from(b.len()).context("too long for a proxy");
                let mut ask = vec![1, len(user)?];
                ask.extend(user);
                ask.push(len(pass)?);
                ask.extend(pass);
                c.write_all(&ask).await?;
                c.read_exact(&mut answer)
                    .await
                    .context("the proxy refused the login or password")?;
                if answer[1] != 0 {
                    bail!("the proxy refused the login or password");
                }
                Ok(())
            }
            [5, _] => bail!("the proxy wants a login and password"),
            _ => bail!("this is not a SOCKS5 proxy"),
        }
    };
    tokio::time::timeout(Duration::from_secs(10), talk)
        .await
        .context("the proxy does not answer")?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(proxy: &str, user: &str, pass: &str) -> anyhow::Result<String> {
        proxy_url(&Settings {
            proxy: proxy.into(),
            proxy_user: user.into(),
            proxy_pass: pass.into(),
            ..Default::default()
        })
    }

    #[test]
    fn proxy_addresses() {
        assert_eq!(
            url("10.0.0.1:1080", "", "").unwrap(),
            "socks5h://10.0.0.1:1080"
        );
        assert_eq!(url(" [::1]:9050 ", "", "").unwrap(), "socks5h://[::1]:9050");
        assert_eq!(
            url("proxy.example:1080", "me", "s3cret-!").unwrap(),
            "socks5h://me:s3cret%2D%21@proxy.example:1080"
        );
        for bad in [
            "",
            "host",
            "host:",
            "host:0",
            "host:99999",
            ":1080",
            "a b:1",
            "x@host:1",
            "h/p:1",
        ] {
            assert!(url(bad, "", "").is_err(), "{bad}");
        }
        assert!(url("h:1", "me", "").is_err());
        assert_eq!(
            url("h:1", "me", "p@s:/").unwrap(),
            "socks5h://me:p%40s%3A%2F@h:1"
        );
    }

    #[test]
    fn a_missing_way_out_blocks_everything() {
        let mut s = Settings {
            route: RouteKind::Vpn,
            vpn: "no-such-vpn".into(),
            ..Default::default()
        };
        assert_eq!(Route::now(&s), Route::Blocked);
        s.route = RouteKind::Proxy;
        assert_eq!(Route::now(&s), Route::Blocked);
        assert!(Route::Blocked.client().is_err());
    }

    #[test]
    fn vpn_names() {
        for n in [
            "wg0",
            "utun4",
            "tun0",
            "WireGuard Tunnel",
            "ProtonVPN",
            "ppp0",
            "awg0",
        ] {
            assert!(looks_like_vpn(n), "{n}");
        }
        for n in [
            "eth0",
            "Ethernet",
            "Wi-Fi",
            "en0",
            "wlan0",
            "Беспроводная сеть",
        ] {
            assert!(!looks_like_vpn(n), "{n}");
        }
    }
}
