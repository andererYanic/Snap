//! Snap-Kern: Daemon, Index, Dateioperationen, Netzwerk, Sicherungen.
#![deny(clippy::undocumented_unsafe_blocks)]

pub mod analysis;
pub mod api;
pub mod background;
pub mod backoff;
pub mod backup;
pub mod clipboard;
#[cfg(target_os = "linux")]
mod clipsync;
pub mod config;
pub mod content;
pub mod daemon;
pub mod database;
pub mod docs;
pub mod docx;
pub mod drop;
pub mod events;
pub mod fileops;
pub mod index;
pub mod indexer;
pub mod intent;
pub mod ipc;
pub mod ledger;
pub mod links;
pub mod live;
pub mod media;
pub mod network;
pub mod office;
pub mod pairing;
pub mod pdfsign;
pub mod photos;
pub mod pins;
pub mod push;
pub mod raw;
pub mod remote_ops;
pub mod remote_thumbs;
pub mod ring;
pub mod secure_fs;
pub mod security;
pub mod settings;
pub mod shares;
pub mod stream;
pub mod sync;
pub mod twoway;
pub mod upload;
pub mod vault;
pub mod worker;

pub use config::Config;
pub use daemon::Daemon;
pub use database::{DatabaseManager, DeviceInfo, FileRecord, PeerInfo, PendingJob, RemoteFile};
pub use network::P2pNetwork;
