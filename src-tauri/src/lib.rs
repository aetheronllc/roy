//! Roy, a light torrent client. `engine` does the work, `app` puts a window on it.

#![forbid(unsafe_code)]

pub mod app;
pub mod engine;
pub mod pieces;
pub mod settings;
pub mod stream;
