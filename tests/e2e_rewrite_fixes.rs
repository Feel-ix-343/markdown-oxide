//! End-to-end tests (real markdown-oxide over stdio JSON-RPC). See tests/e2e/README.md.

#[path = "e2e/harness.rs"]
mod harness;

#[path = "e2e/rewrite_fixes.rs"]
mod rewrite_fixes;
