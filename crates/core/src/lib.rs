//! LanLink core library.
//!
//! The UI crate must not contain any networking or cryptography: everything
//! lives here so it can be integration-tested without a window.

pub mod identity;
pub mod localsend;
pub mod node;
pub mod protocol;
pub mod store;
pub mod transport;

pub use node::{spawn_node, NodeConfig, NodeEvent, NodeHandle, PeerLink};
pub use protocol::*;
