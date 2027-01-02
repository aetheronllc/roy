//! A tiny HTTP server that lets a media player read a file while it downloads.
//!
//! It listens on 127.0.0.1 only, and every URL carries a random token, so other
//! programs and web pages cannot guess their way to the files.

use std::{
    io::SeekFrom,
    sync::{Arc, Weak},
};

use axum::{
    Router,
    body::Body,
    extract::{Path, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::get,
};
use librqbit::{Session, api::TorrentIdOrHash};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio_util::io::ReaderStream;

pub struct StreamServer {
    base: String,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for StreamServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

struct Ctx {
    /// Weak, because a player may keep its connection long after the engine is gone.
    session: Weak<Session>,
    token: String,
}

impl StreamServer {
    pub async fn start(session: Arc<Session>) -> anyhow::Result<Self> {
        let mut raw = [0u8; 16];
        getrandom::fill(&mut raw).map_err(|e| anyhow::anyhow!("no randomness: {e}"))?;
        let token: String = raw.iter().map(|b| format!("{b:02x}")).collect();

        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
        let base = format!("http://{}/{token}", listener.local_addr()?);
        let session = Arc::downgrade(&session);
        let app = Router::new()
            .route("/{token}/{torrent}/{file}/{name}", get(serve))
            .with_state(Arc::new(Ctx { session, token }));
        let task = tokio::spawn(async move {
            if let Err(e) = axum::serve(listener, app).await {
                tracing::error!("stream server stopped: {e}");
            }
        });
        Ok(Self { base, task })
    }

    pub fn url(&self, torrent: usize, file: usize, name: &str) -> String {
        let name = utf8_percent_encode(name, NON_ALPHANUMERIC);
        format!("{}/{torrent}/{file}/{name}", self.base)
    }
}

async fn serve(
    State(ctx): State<Arc<Ctx>>,
    Path((token, torrent, file, name)): Path<(String, usize, usize, String)>,
    headers: HeaderMap,
) -> Response {
    if token != ctx.token {
        return StatusCode::NOT_FOUND.into_response();
    }
    let session = ctx.session.upgrade();
    let Some(handle) = session.and_then(|s| s.get(TorrentIdOrHash::Id(torrent))) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let files = handle.with_metadata(|m| m.file_infos.len()).unwrap_or(0);
    if file >= files {
        return StatusCode::NOT_FOUND.into_response();
    }
    let mut stream = match handle.stream(file).await {
        Ok(s) => s,
        Err(e) => return (StatusCode::CONFLICT, format!("{e:#}")).into_response(),
    };

    let len = stream.len();
    let wanted = headers.get(header::RANGE).and_then(|v| v.to_str().ok());
    let (status, from, to) = match wanted.map(|r| parse_range(r, len)) {
        None | Some(Range::Ignore) => (StatusCode::OK, 0, len),
        Some(Range::Part(from, to)) => (StatusCode::PARTIAL_CONTENT, from, to),
        Some(Range::Unsatisfiable) => {
            return (
                StatusCode::RANGE_NOT_SATISFIABLE,
                [(header::CONTENT_RANGE, format!("bytes */{len}"))],
            )
                .into_response();
        }
    };
    if from > 0
        && let Err(e) = stream.seek(SeekFrom::Start(from)).await
    {
        return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response();
    }

    let mime = mime_guess::from_path(&name).first_or_octet_stream();
    let mut resp = Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, mime.as_ref())
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_LENGTH, to - from);
    if status == StatusCode::PARTIAL_CONTENT {
        resp = resp.header(
            header::CONTENT_RANGE,
            format!("bytes {from}-{}/{len}", to - 1),
        );
    }
    let body = Body::from_stream(ReaderStream::with_capacity(
        stream.take(to - from),
        64 * 1024,
    ));
    resp.body(body)
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

#[derive(Debug, PartialEq)]
enum Range {
    /// Half-open, [from, to).
    Part(u64, u64),
    Unsatisfiable,
    /// Not a form we support; HTTP says to answer with the whole file.
    Ignore,
}

fn parse_range(h: &str, len: u64) -> Range {
    let Some((a, b)) = h
        .strip_prefix("bytes=")
        .and_then(|s| s.trim().split_once('-'))
    else {
        return Range::Ignore;
    };
    let (from, to) = match (a.parse::<u64>(), b.parse::<u64>()) {
        (Ok(a), Ok(b)) if a <= b => (a, b.saturating_add(1).min(len)),
        (Ok(a), _) if b.is_empty() => (a, len),
        (_, Ok(last)) if a.is_empty() && last > 0 => (len.saturating_sub(last), len),
        _ => return Range::Ignore,
    };
    if from >= len {
        Range::Unsatisfiable
    } else {
        Range::Part(from, to)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges() {
        assert_eq!(parse_range("bytes=0-99", 1000), Range::Part(0, 100));
        assert_eq!(parse_range("bytes=500-", 1000), Range::Part(500, 1000));
        assert_eq!(parse_range("bytes=-10", 1000), Range::Part(990, 1000));
        assert_eq!(parse_range("bytes=900-5000", 1000), Range::Part(900, 1000));
        assert_eq!(parse_range("bytes=1000-", 1000), Range::Unsatisfiable);
        assert_eq!(parse_range("bytes=0-0", 0), Range::Unsatisfiable);
        assert_eq!(parse_range("bytes=0-1,5-6", 1000), Range::Ignore);
        assert_eq!(parse_range("bytes=9-3", 1000), Range::Ignore);
        assert_eq!(parse_range("lines=1-2", 1000), Range::Ignore);
        assert_eq!(
            parse_range("bytes=0-18446744073709551615", 10),
            Range::Part(0, 10)
        );
    }
}
