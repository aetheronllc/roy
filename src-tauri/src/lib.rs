//! Roy, a light torrent client. `engine` does the work, `app` puts a window on it.

#![forbid(unsafe_code)]

pub mod app;
pub mod engine;
pub mod net;
pub mod pieces;
pub mod safety;
pub mod settings;
pub mod share;
pub mod storage;
pub mod stream;
pub mod update;
