#![recursion_limit = "256"]
//! Headless Model Context Protocol (MCP) server for SweepSpot.
//!
//! Exposes the full capabilities of `sph-core` and `sph-audio` over JSON-RPC 2.0 stdio with
//! zero GUI (`slint`) or async runtime dependencies.

pub mod cli;
pub mod compact;
pub mod hardware;
pub mod image_blocks;
pub mod prompts;
pub mod protocol;
pub mod resources;
pub mod safety;
pub mod state;
pub mod tools;

pub use cli::run_cli;
pub use hardware::HardwareProfile;
pub use protocol::Server;
pub use state::{ServerConfig, ServerState};
