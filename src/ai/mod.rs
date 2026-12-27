//! Language models: the tools they get, the MCP server that offers these to
//! other programs, and the assistant in the dashboard.

pub mod assistant;
#[cfg(all(feature = "claude", not(target_os = "android")))]
mod claude;
pub mod llm;
pub mod mcp;
pub mod tools;
