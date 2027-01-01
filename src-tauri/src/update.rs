//! Asks GitHub whether there is a newer Roy. Sends nothing but the request itself, and only
//! tells the user: downloading and installing stays up to them.

use std::time::Duration;

use serde::Deserialize;

const LATEST: &str = "https://api.github.com/repos/aetheronllc/roy/releases/latest";
pub const PAGE: &str = "https://github.com/aetheronllc/roy/releases/latest";

pub async fn check() -> anyhow::Result<Option<String>> {
    #[derive(Deserialize)]
    struct Release {
        tag_name: String,
    }
    let bytes = reqwest::Client::builder()
        .user_agent(concat!("Roy/", env!("CARGO_PKG_VERSION")))
        .timeout(Duration::from_secs(20))
        .build()?
        .get(LATEST)
        .send()
        .await?
        .error_for_status()?
        .bytes()
        .await?;
    let r: Release = serde_json::from_slice(&bytes)?;
    Ok(newer(env!("CARGO_PKG_VERSION"), &r.tag_name))
}

/// The version in `tag` if it is later than `current`. Anything odd is no news.
fn newer(current: &str, tag: &str) -> Option<String> {
    let parse = |s: &str| -> Option<[u32; 3]> {
        let mut parts = s.trim_start_matches('v').split('.').map(|p| p.parse().ok());
        let v = [parts.next()??, parts.next()??, parts.next()??];
        parts.next().is_none().then_some(v)
    };
    let [a, b, c] = parse(tag)?;
    ([a, b, c] > parse(current)?).then(|| format!("{a}.{b}.{c}"))
}

#[cfg(test)]
mod tests {
    use super::newer;

    #[test]
    fn compares_versions() {
        assert_eq!(newer("0.2.0", "v0.3.0").as_deref(), Some("0.3.0"));
        assert_eq!(newer("0.9.0", "v0.10.0").as_deref(), Some("0.10.0"));
        for same_or_older in ["v0.2.0", "v0.1.9", "0.0.1"] {
            assert_eq!(newer("0.2.0", same_or_older), None);
        }
        for odd in ["", "latest", "v1", "v1.2.3-beta", "v1.2.3.4", "v<b>.1.1"] {
            assert_eq!(newer("0.2.0", odd), None, "{odd}");
        }
    }
}
