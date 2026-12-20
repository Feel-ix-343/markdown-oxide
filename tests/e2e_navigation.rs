//! End-to-end tests (real markdown-oxide over stdio JSON-RPC). See tests/e2e/README.md.

#[path = "e2e/harness.rs"]
mod harness;

#[path = "e2e/navigation.rs"]
mod navigation;

#[path = "e2e/editing.rs"]
mod editing;

#[path = "e2e/commands.rs"]
mod commands;

#[path = "e2e/config.rs"]
mod config;
