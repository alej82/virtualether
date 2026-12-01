//! VirtualEther client: virtual audio device bridge and session handling.

pub mod audio;
pub mod session;

pub use audio::{AudioBackend, DeviceNames, NullBackend, PipewireBackend, PulseBackend};
pub use session::{join, record, resolve, status, BackendKind, ClientConfig, SessionOptions};
