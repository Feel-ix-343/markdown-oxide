//! In-process facade over the index and features, for tests and benchmarks (no stdio).
//! Owner: server worker. Shape:
//!
//! ```ignore
//! let mut ws = Workspace::load(root, settings);   // or Workspace::new + open()
//! ws.open(path, text); ws.change(path, text); ws.close(path); ws.remove(path);
//! ws.completion(path, pos); ws.hover(path, pos); ...  // one method per feature
//! ```

use std::path::PathBuf;

use crate::config::Settings;
use crate::features::Ctx;
use crate::index::Vault;

pub struct Workspace {
    pub vault: Vault,
    pub settings: Settings,
    pub open_files: Vec<PathBuf>,
}

impl Workspace {
    pub fn ctx(&self) -> Ctx<'_> {
        Ctx { vault: &self.vault, settings: &self.settings, open_files: &self.open_files }
    }
}
