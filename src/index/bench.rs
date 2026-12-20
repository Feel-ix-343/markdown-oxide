//! Helpers for benchmarks and timing tests (not used by the server).

use std::fmt::Write as _;
use std::path::Path;
use std::time::{Duration, Instant};

use super::Vault;
use crate::model::ParseOptions;

/// Write a synthetic vault of `notes` files with about `lines` lines each under `dir`
/// (100 notes per folder): headings, wikilinks (some to missing notes), md links, tags,
/// block ids, footnotes and a fenced code block.
pub fn generate_vault(dir: &Path, notes: usize, lines: usize) {
    use rayon::prelude::*;
    (0..notes).into_par_iter().for_each(|i| {
        let folder = dir.join(format!("f{}", i / 100));
        let _ = std::fs::create_dir_all(&folder);
        let path = if i == 0 {
            dir.join("note0.md")
        } else {
            folder.join(format!("note{i}.md"))
        };
        let mut s = String::with_capacity(lines * 48);
        let _ = writeln!(s, "---\ntags: [gen, n{}]\n---", i % 10);
        let mut l = 3;
        while l < lines {
            let j = (i * 31 + l * 17) % notes.max(1);
            match l % 10 {
                0 => {
                    let _ = writeln!(s, "## Section {l}");
                }
                1 => {
                    let _ = writeln!(
                        s,
                        "See [[note{j}]] and [[note{j}#Section {}]] here.",
                        (l / 10) * 10
                    );
                }
                2 => {
                    let _ = writeln!(
                        s,
                        "A [md link](f{}/note{j}.md) and #tag{}/sub{} text.",
                        j / 100,
                        l % 7,
                        l % 3
                    );
                }
                3 => {
                    let _ = writeln!(s, "Paragraph with a block id ^b{l}");
                }
                4 => {
                    let _ = writeln!(
                        s,
                        "Missing [[ghost{}]] link and a footnote[^{}].",
                        l % 13,
                        l % 5
                    );
                }
                5 => {
                    let _ = writeln!(s, "```\n[[not a link]] #nottag\n```");
                    l += 2;
                }
                _ => {
                    let _ = writeln!(
                        s,
                        "Lorem ipsum dolor sit amet, consectetur adipiscing elit {l}."
                    );
                }
            }
            l += 1;
        }
        let _ = writeln!(s, "\n[^1]: a footnote");
        let _ = std::fs::write(path, s);
    });
}

/// Cold build of `root` (discover + parallel read/parse + index). Returns the vault and the
/// wall time.
pub fn time_build(root: &Path, opts: ParseOptions) -> (Vault, Duration) {
    let t = Instant::now();
    let paths = super::discover_with(root, &[]);
    let v = Vault::build_from_paths(root, opts, paths, &|_, _| {});
    (v, t.elapsed())
}

/// Phase timings of a cold build: (discover, parallel read+parse, serial index merge).
pub fn time_build_phases(root: &Path, opts: ParseOptions) -> (Vault, [Duration; 3]) {
    let t = Instant::now();
    let paths = super::discover_with(root, &[]);
    let d = t.elapsed();
    let t = Instant::now();
    let loaded = super::walk::load_all(root, opts, paths, &|_, _| {});
    let p = t.elapsed();
    let t = Instant::now();
    let v = super::walk::assemble(root, opts, loaded);
    (v, [d, p, t.elapsed()])
}
