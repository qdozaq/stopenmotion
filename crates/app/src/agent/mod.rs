//! How agents and scripts use the app: the command line and the MCP server, both through the control API of
//! the app that runs, and what they need to find their way: a catalog of all actions and pictures.

pub mod catalog;
pub mod cli;
pub mod mcp;
pub mod picture;
pub mod remote;
