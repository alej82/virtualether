//! VirtualEther server: multi-channel audio mixing over UDP.

pub mod config;
pub mod mixer;
pub mod server;
pub mod stream;

pub use config::{ChannelConfig, ServerConfig, StationConfig};
pub use mixer::ChannelBus;
pub use server::{run, spawn, ServerHandle};
