//! End-to-end tests (real markdown-oxide over stdio JSON-RPC).

#[path = "e2e/harness.rs"]
mod harness;

#[path = "e2e/completion.rs"]
mod completion;

#[path = "e2e/code_actions.rs"]
mod code_actions;

#[path = "e2e/unicode_names.rs"]
mod unicode_names;
