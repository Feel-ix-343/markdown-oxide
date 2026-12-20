//! Index tests, plus a hand-built `ParsedDoc` helper shared with `query::tests`.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use tower_lsp::lsp_types::Range;

use super::*;
use crate::model::*;
use crate::text::LineIndex;

/// Builds a `ParsedDoc` by hand: every element is located by a needle substring of the text
/// (the n-th call with the same needle takes its n-th occurrence).
pub(crate) struct D {
    stem: String,
    doc: ParsedDoc,
    seen: HashMap<String, usize>,
}

impl D {
    pub(crate) fn new(stem: &str, text: &str) -> D {
        D {
            stem: stem.to_string(),
            doc: ParsedDoc {
                text: text.into(),
                lines: LineIndex::new(text),
                ..Default::default()
            },
            seen: HashMap::new(),
        }
    }

    fn range_of(&mut self, needle: &str) -> Range {
        let n = self.seen.entry(needle.to_string()).or_insert(0);
        let text = &self.doc.text;
        let off = text
            .match_indices(needle)
            .nth(*n)
            .unwrap_or_else(|| panic!("needle {needle:?} #{n} not in text"))
            .0;
        *n += 1;
        self.doc.lines.range(text, off..off + needle.len())
    }

    fn link(&mut self, needle: &str, inner: &str, wiki: bool) -> &mut D {
        let range = self.range_of(needle);
        let (target, display) = match inner.split_once('|') {
            Some((t, d)) => (t, Some(d.to_string())),
            None => (inner, None),
        };
        let (file, infile) = match target.split_once('#') {
            Some((f, i)) => (f, Some(i)),
            None => (target, None),
        };
        let file = file.strip_suffix(".md").unwrap_or(file);
        let file = if file.is_empty() {
            self.stem.clone()
        } else {
            file.to_string()
        };
        let (kind, text, infile) = match infile {
            None => (
                if wiki {
                    RefKind::WikiFile
                } else {
                    RefKind::MdFile
                },
                file.clone(),
                None,
            ),
            Some(i) if i.starts_with('^') => (
                if wiki {
                    RefKind::WikiBlock
                } else {
                    RefKind::MdBlock
                },
                format!("{file}#{i}"),
                Some(i[1..].to_string()),
            ),
            Some(i) => (
                if wiki {
                    RefKind::WikiHeading
                } else {
                    RefKind::MdHeading
                },
                format!("{file}#{i}"),
                Some(i.to_string()),
            ),
        };
        self.doc.references.push(Reference {
            kind,
            text,
            file,
            infile,
            display,
            range,
            embed: false,
        });
        self
    }

    /// `[[inner]]`
    pub(crate) fn wiki(&mut self, inner: &str) -> &mut D {
        let needle = format!("[[{inner}]]");
        self.link(&needle, inner, true)
    }
    /// `[display](inner)`
    pub(crate) fn md(&mut self, display: &str, inner: &str) -> &mut D {
        let needle = format!("[{display}]({inner})");
        self.link(&needle, inner, false)
    }
    /// Body tag `#name`: a reference and a tag target.
    pub(crate) fn tag(&mut self, name: &str) -> &mut D {
        let range = self.range_of(&format!("#{name}"));
        self.doc.references.push(Reference {
            kind: RefKind::Tag,
            text: format!("#{name}"),
            file: String::new(),
            infile: None,
            display: None,
            range,
            embed: false,
        });
        self.doc.tags.push(TagDef {
            name: name.to_string(),
            range,
        });
        self
    }
    /// `[^idx]` (idx without `^`)
    pub(crate) fn footnote_ref(&mut self, idx: &str) -> &mut D {
        let range = self.range_of(&format!("[^{idx}]"));
        self.doc.references.push(Reference {
            kind: RefKind::Footnote,
            text: format!("^{idx}"),
            file: String::new(),
            infile: None,
            display: None,
            range,
            embed: false,
        });
        self
    }
    /// `[label]`
    pub(crate) fn link_ref(&mut self, label: &str) -> &mut D {
        let range = self.range_of(&format!("[{label}]"));
        self.doc.references.push(Reference {
            kind: RefKind::LinkRef,
            text: label.to_string(),
            file: String::new(),
            infile: None,
            display: None,
            range,
            embed: false,
        });
        self
    }
    /// `#.. text` heading line (needle = the whole heading from the first `#`).
    pub(crate) fn heading(&mut self, needle: &str) -> &mut D {
        let range = self.range_of(needle);
        let level = needle.chars().take_while(|c| *c == '#').count() as u8;
        self.doc.headings.push(Heading {
            text: needle.trim_start_matches('#').trim().to_string(),
            level,
            range,
        });
        self
    }
    /// `^id` block id
    pub(crate) fn block(&mut self, id: &str) -> &mut D {
        let range = self.range_of(&format!("^{id}"));
        self.doc.block_ids.push(BlockId {
            index: id.to_string(),
            range,
        });
        self
    }
    /// `[^idx]: text` definition (needle = whole line).
    pub(crate) fn footnote_def(&mut self, idx: &str, text: &str) -> &mut D {
        let range = self.range_of(&format!("[^{idx}]: {text}"));
        self.doc.footnotes.push(FootnoteDef {
            index: format!("^{idx}"),
            text: text.to_string(),
            range,
        });
        self
    }
    /// `[label]: url`
    pub(crate) fn link_ref_def(&mut self, label: &str, url: &str) -> &mut D {
        let range = self.range_of(&format!("[{label}]: {url}"));
        self.doc.link_ref_defs.push(LinkRefDef {
            label: label.to_string(),
            url: url.to_string(),
            title: None,
            range,
        });
        self
    }
    pub(crate) fn build(&mut self) -> ParsedDoc {
        std::mem::take(&mut self.doc)
    }
}

pub(crate) fn root() -> PathBuf {
    PathBuf::from("/vault")
}

pub(crate) fn p(rel: &str) -> PathBuf {
    root().join(format!("{rel}.md"))
}

pub(crate) fn t(secs: u64) -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(secs)
}

pub(crate) fn vault() -> Vault {
    Vault::new(&root(), ParseOptions::default())
}

fn texts_of(v: &Vault, locs: &[RefLoc]) -> Vec<String> {
    let mut out: Vec<String> = locs
        .iter()
        .map(|l| v.reference(*l).unwrap().text.clone())
        .collect();
    out.sort();
    out
}

#[test]
fn rel_path_strips_only_md() {
    let r = root();
    assert_eq!(rel_path_of(&r, &r.join("a/b.md")).as_deref(), Some("a/b"));
    assert_eq!(rel_path_of(&r, &r.join("v1.2.md")).as_deref(), Some("v1.2"));
    assert_eq!(rel_path_of(&r, &r.join("x.txt")).as_deref(), Some("x.txt"));
}

#[test]
fn link_key_normalizes_path_links_only() {
    assert_eq!(link_key("Foo"), "foo");
    assert_eq!(link_key("a/My%20Note"), "my note");
    assert_eq!(link_key("./a/My\\ Note"), "my note");
    assert_eq!(link_key("My%20Note"), "my%20note");
}

#[test]
fn insert_and_lookups() {
    let mut v = vault();
    let a = v.insert_parsed(
        &p("dir/Alpha"),
        D::new("Alpha", "[[beta]] [[dir/Beta#H]] [x](Beta) #t/x #t\n# H\n")
            .wiki("beta")
            .wiki("dir/Beta#H")
            .md("x", "Beta")
            .tag("t/x")
            .tag("t")
            .heading("# H")
            .build(),
        t(1),
    );
    assert_eq!(v.len(), 1);
    assert_eq!(v.files_by_key("alpha"), &[a]);
    assert_eq!(v.file_by_rel("dir/alpha"), Some(a));
    assert_eq!(v.entry(a).unwrap().rel, "dir/Alpha");
    assert_eq!(v.entry(a).unwrap().key, "alpha");
    assert_eq!(v.link_refs_by_key("beta").len(), 3);
    assert_eq!(texts_of(&v, &v.tag_refs("t", false)), vec!["#t"]);
    assert_eq!(texts_of(&v, &v.tag_refs("t", true)), vec!["#t", "#t/x"]);
    assert_eq!(texts_of(&v, &v.tag_refs("t/x", true)), vec!["#t/x"]);
    assert!(v.tag_refs("t/", true).is_empty());
    assert_eq!(v.tag_names(), vec!["t", "t/x"]);
    assert_eq!(v.ref_text_count(RefKind::WikiFile, "beta", a), 1);
    assert_eq!(v.ref_text_count(RefKind::MdFile, "Beta", a), 1);
    assert_eq!(v.ref_text_count(RefKind::WikiFile, "Beta", a), 0);
    assert_eq!(v.distinct_link_texts().len(), 3);
    assert!(v.is_resolved_name("dir/Alpha"));
    assert!(v.is_resolved_name("Alpha"));
    assert!(v.is_resolved_name("Alpha#H"));
    assert!(!v.is_resolved_name("alpha"));
    // Path links are normalized like resolution does (main compared the raw text).
    assert!(v.is_resolved_name("./dir/Alpha"));
    assert!(v.is_resolved_name("/dir/Alpha#H"));
    assert!(!v.is_resolved_name("./dir/alpha"));
    assert!(!v.is_resolved_name("./other/Alpha"));
}

#[test]
fn tag_prefix_scan_does_not_overmatch() {
    let mut v = vault();
    v.insert_parsed(
        &p("a"),
        D::new("a", "#ab #a-b #a/b #a/b/c #a")
            .tag("ab")
            .tag("a-b")
            .tag("a/b")
            .tag("a/b/c")
            .tag("a")
            .build(),
        t(1),
    );
    assert_eq!(
        texts_of(&v, &v.tag_refs("a", true)),
        vec!["#a", "#a/b", "#a/b/c"]
    );
    assert_eq!(
        texts_of(&v, &v.tag_refs("a/b", true)),
        vec!["#a/b", "#a/b/c"]
    );
    assert_eq!(texts_of(&v, &v.tag_refs("a", false)), vec!["#a"]);
}

#[test]
fn upsert_replaces_contributions() {
    let mut v = vault();
    let id = v.insert_parsed(
        &p("a"),
        D::new("a", "[[x]] #old").wiki("x").tag("old").build(),
        t(1),
    );
    let g = v.generation();
    let id2 = v.insert_parsed(
        &p("a"),
        D::new("a", "[[y]] #new").wiki("y").tag("new").build(),
        t(2),
    );
    assert_eq!(id, id2);
    assert!(v.generation() > g);
    assert_eq!(v.len(), 1);
    assert!(v.link_refs_by_key("x").is_empty());
    assert_eq!(v.link_refs_by_key("y").len(), 1);
    assert!(v.tag_refs("old", true).is_empty());
    assert_eq!(v.tag_names(), vec!["new"]);
    assert_eq!(v.ref_text_count(RefKind::WikiFile, "x", id), 0);
    assert_eq!(v.entry(id).unwrap().mtime, t(2));
}

#[test]
fn remove_and_slot_reuse() {
    let mut v = vault();
    let a = v.insert_parsed(&p("a"), D::new("a", "[[b]]").wiki("b").build(), t(1));
    let b = v.insert_parsed(&p("b"), D::new("b", "#x").tag("x").build(), t(1));
    assert_ne!(a, b);
    assert!(v.remove(&p("a")));
    assert!(!v.remove(&p("a")));
    assert_eq!(v.len(), 1);
    assert!(v.file_id(&p("a")).is_none());
    assert!(v.entry(a).is_none());
    assert!(v.link_refs_by_key("b").is_empty());
    assert!(v.files_by_key("a").is_empty());
    assert_eq!(v.files().count(), 1);
    let c = v.insert_parsed(&p("c"), D::new("c", "").build(), t(1));
    assert_eq!(c, a, "freed slot is reused");
    assert_eq!(v.path(c), Some(p("c").as_path()));
    assert_eq!(v.len(), 2);
}

#[test]
fn rename_keeps_id_and_rekeys() {
    let mut v = vault();
    let a = v.insert_parsed(
        &p("a"),
        D::new("a", "[[b]] #t").wiki("b").tag("t").build(),
        t(5),
    );
    let g = v.generation();
    assert_eq!(v.rename(&p("a"), &p("sub/z")), Some(a));
    assert!(v.generation() > g);
    assert!(v.file_id(&p("a")).is_none());
    assert_eq!(v.file_id(&p("sub/z")), Some(a));
    assert!(v.files_by_key("a").is_empty());
    assert_eq!(v.files_by_key("z"), &[a]);
    assert_eq!(v.file_by_rel("sub/z"), Some(a));
    assert_eq!(v.entry(a).unwrap().mtime, t(5));
    assert_eq!(v.link_refs_by_key("b").len(), 1);
    assert!(v.is_resolved_name("sub/z") && !v.is_resolved_name("a"));
    assert_eq!(v.rename(&p("nope"), &p("x")), None);
}

#[test]
fn rename_onto_existing_replaces_it() {
    let mut v = vault();
    let a = v.insert_parsed(&p("a"), D::new("a", "[[q]]").wiki("q").build(), t(1));
    let _b = v.insert_parsed(&p("b"), D::new("b", "[[r]]").wiki("r").build(), t(1));
    assert_eq!(v.rename(&p("a"), &p("b")), Some(a));
    assert_eq!(v.len(), 1);
    assert!(v.link_refs_by_key("r").is_empty());
    assert_eq!(v.link_refs_by_key("q").len(), 1);
    fresh_equals(&v);
}

#[test]
fn footnote_counts_are_per_file() {
    let mut v = vault();
    let a = v.insert_parsed(
        &p("a"),
        D::new("a", "[^1] [^1]")
            .footnote_ref("1")
            .footnote_ref("1")
            .build(),
        t(1),
    );
    let b = v.insert_parsed(&p("b"), D::new("b", "[^1]").footnote_ref("1").build(), t(1));
    assert_eq!(v.ref_text_count(RefKind::Footnote, "^1", a), 2);
    assert_eq!(v.ref_text_count(RefKind::Footnote, "^1", b), 1);
}

#[test]
fn distinct_link_texts_representative_survives_removal() {
    let mut v = vault();
    v.insert_parsed(
        &p("a"),
        D::new("a", "[[x]] [[x]]").wiki("x").wiki("x").build(),
        t(1),
    );
    v.insert_parsed(
        &p("b"),
        D::new("b", "#t [[x]]").tag("t").wiki("x").build(),
        t(1),
    );
    let d = v.distinct_link_texts();
    assert_eq!(d.len(), 1);
    assert_eq!(v.path(d[0].file), Some(p("a").as_path()));
    assert_eq!(d[0].idx, 0);
    v.remove(&p("a"));
    let d = v.distinct_link_texts();
    assert_eq!(d.len(), 1);
    assert_eq!(v.path(d[0].file), Some(p("b").as_path()));
    assert_eq!(d[0].idx, 1);
    assert_eq!(v.ref_text_count(RefKind::WikiFile, "x", d[0].file), 1);
}

/// Rebuild the vault from its current files (sorted by path) and compare every index.
pub(crate) fn fresh_equals(v: &Vault) -> Vault {
    v.check_invariants();
    let mut files: Vec<_> = v.files().map(|(_, e)| e.clone()).collect();
    files.sort_by(|a, b| a.path.cmp(&b.path));
    let mut fresh = Vault::new(v.root(), v.parse_options());
    for e in files {
        fresh.insert_parsed(&e.path, (*e.doc).clone(), e.mtime);
    }
    assert_eq!(v.debug_snapshot(), fresh.debug_snapshot());
    fresh
}

/// xorshift64*: no `rand` dependency.
pub(crate) struct Rng(u64);
impl Rng {
    pub(crate) fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    pub(crate) fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    pub(crate) fn pick<'a>(&mut self, xs: &'a [&'a str]) -> &'a str {
        xs[self.below(xs.len())]
    }
}

const NAMES: &[&str] = &[
    "a",
    "B",
    "c",
    "dir/a",
    "dir/C",
    "x/y/b",
    "Note One",
    "dir/Note One",
];
/// Link file parts: every note name plus path-link spellings (`./`, `/`, `\ `, wrong case).
const LINKS: &[&str] = &[
    "a",
    "B",
    "c",
    "dir/a",
    "dir/C",
    "x/y/b",
    "Note One",
    "dir/Note One",
    "./dir/a",
    "/x/y/b",
    "dir/Note\\ One",
    "Dir/a",
    "b",
    "note one",
    "ghost",
    "dir/ghost",
];
const HEADINGS: &[&str] = &["H", "Two Words", "two words", "Other"];
const TAGS: &[&str] = &["t", "t/x", "t/x/y", "u", "tx"];
const BLOCKS: &[&str] = &["b1", "b2"];

/// A random hand-built doc for file `name` using the shared vocabulary.
pub(crate) fn random_doc(rng: &mut Rng, name: &str) -> ParsedDoc {
    let stem = name.rsplit('/').next().unwrap();
    let mut text = String::new();
    let mut ops: Vec<(u8, String)> = vec![];
    for _ in 0..rng.below(8) {
        let kind = rng.below(9) as u8;
        let s = match kind {
            0 => format!("[[{}]]", rng.pick(LINKS)),
            1 => format!("[[{}#{}]]", rng.pick(LINKS), rng.pick(HEADINGS)),
            2 => format!("[[{}#^{}]]", rng.pick(LINKS), rng.pick(BLOCKS)),
            3 => format!("[l]({})", rng.pick(LINKS).replace(' ', "%20")),
            4 => format!("#{}", rng.pick(TAGS)),
            5 => format!("# {}", rng.pick(HEADINGS)),
            6 => format!("^{}", rng.pick(BLOCKS)),
            7 => format!("[[#{}]]", rng.pick(HEADINGS)),
            _ => format!("[^{}]", rng.below(2)),
        };
        text.push_str(&s);
        text.push('\n');
        ops.push((kind, s));
    }
    let mut d = D::new(stem, &text);
    for (kind, s) in ops {
        match kind {
            0 | 1 | 2 | 7 => {
                d.wiki(&s[2..s.len() - 2]);
            }
            3 => {
                d.md("l", &s[4..s.len() - 1]);
            }
            4 => {
                d.tag(&s[1..]);
            }
            5 => {
                d.heading(&s);
            }
            6 => {
                d.block(&s[1..]);
            }
            _ => {
                d.footnote_ref(&s[2..s.len() - 1]);
            }
        }
    }
    // md links carry url-decoded file parts in the model
    let mut doc = d.build();
    for r in &mut doc.references {
        r.file = r.file.replace("%20", " ");
        if r.kind == RefKind::MdFile {
            r.text = r.file.clone();
        }
    }
    doc
}

#[test]
fn randomized_incremental_matches_rebuild() {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    for round in 0..60 {
        let mut v = vault();
        for step in 0..60 {
            let name = rng.pick(NAMES);
            match rng.below(10) {
                0..=5 => {
                    let doc = random_doc(&mut rng, name);
                    v.insert_parsed(&p(name), doc, t(rng.below(5) as u64));
                }
                6 | 7 => {
                    v.remove(&p(name));
                }
                _ => {
                    let to = rng.pick(NAMES);
                    v.rename(&p(name), &p(to));
                }
            }
            if step % 7 == 0 || step == 59 {
                let fresh = fresh_equals(&v);
                crate::query::tests::compare_queries(&v, &fresh, round, step);
            }
        }
    }
}

#[test]
fn discover_skips_hidden_logseq_and_excluded() {
    let dir = tempdir("discover");
    let root = dir.join(".vault"); // hidden root is still allowed
    for f in [
        "a.md",
        "sub/b.md",
        ".hidden/c.md",
        "logseq/d.md",
        "Archive/e.md",
        "sub/Archive/f.md",
        ".g.md",
        "h.txt",
        "i.MD",
        "deep/er/j.md",
    ] {
        let path = root.join(f);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "x\n").unwrap();
    }
    let got: Vec<String> = discover_with(&root, &["Archive".to_string()])
        .iter()
        .map(|p| rel_path_of(&root, p).unwrap())
        .collect();
    assert_eq!(got, vec!["a", "deep/er/j", "sub/b"]);

    let mut seen = std::sync::Mutex::new(vec![]);
    let v = Vault::build_from_paths(
        &root,
        ParseOptions::default(),
        discover_with(&root, &[]),
        &|d, n| seen.lock().unwrap().push((d, n)),
    );
    assert_eq!(v.len(), 5);
    let seen = seen.get_mut().unwrap();
    assert_eq!(seen.first(), Some(&(0, 5)));
    assert_eq!(seen.last(), Some(&(5, 5)));
    let id = v.file_id(&root.join("sub/b.md")).unwrap();
    assert_eq!(v.entry(id).unwrap().rel, "sub/b");
    assert_eq!(&*v.doc(id).unwrap().text, "x\n");
    assert!(v.entry(id).unwrap().mtime > SystemTime::UNIX_EPOCH);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn upsert_reads_mtime_from_disk_or_now() {
    let dir = tempdir("upsert");
    let f = dir.join("n.md");
    std::fs::write(&f, "").unwrap();
    let disk = std::fs::metadata(&f).unwrap().modified().unwrap();
    let mut v = Vault::new(&dir, ParseOptions::default());
    let id = v.upsert(&f, "hello\n");
    assert_eq!(v.entry(id).unwrap().mtime, disk);
    assert_eq!(&*v.doc(id).unwrap().text, "hello\n");
    let before = SystemTime::now();
    let id2 = v.upsert(&dir.join("missing.md"), "x");
    assert!(v.entry(id2).unwrap().mtime >= before);
    std::fs::remove_dir_all(&dir).ok();
}

// ---- parse-dependent (pass once `parse::parse` lands) ----

#[test]
fn parsed_upsert_indexes_links_and_tags() {
    let mut v = vault();
    let id = v.upsert(
        &p("a"),
        "# Head\n[[b]] [[b#Head]] [x](c.md) #tag/sub\n[^1]\n\n[^1]: note\n",
    );
    let doc = v.doc(id).unwrap();
    assert_eq!(doc.headings.len(), 1);
    assert_eq!(v.link_refs_by_key("b").len(), 2);
    assert_eq!(v.link_refs_by_key("c").len(), 1);
    assert_eq!(v.tag_refs("tag", true).len(), 1);
    assert_eq!(v.tag_names(), vec!["tag/sub"]);
    assert_eq!(v.ref_text_count(RefKind::Footnote, "^1", id), 1);
}

#[test]
fn parsed_rename_reparses_selflinks() {
    let mut v = vault();
    let id = v.upsert(&p("a"), "# H\n[[#H]]\n");
    assert_eq!(v.doc(id).unwrap().references[0].file, "a");
    v.rename(&p("a"), &p("z"));
    assert_eq!(v.doc(id).unwrap().references[0].file, "z");
    assert_eq!(v.link_refs_by_key("z").len(), 1);
    assert!(v.link_refs_by_key("a").is_empty());
}

// ---- timing / bench helpers ----

pub(crate) fn tempdir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!(
        "moxide-index-{tag}-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn timing_build_and_reindex() {
    let reuse = std::env::var("MOXIDE_BENCH_DIR").ok().map(PathBuf::from);
    let dir = reuse.clone().unwrap_or_else(|| tempdir("timing"));
    // MOXIDE_BENCH_NOTES=10000 cargo test --release --lib timing -- --nocapture
    let n: usize = std::env::var("MOXIDE_BENCH_NOTES")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(2000);
    if !dir.join("note0.md").exists() {
        super::bench::generate_vault(&dir, n, 200);
    }
    let t0 = std::time::Instant::now();
    let (v, phases) = super::bench::time_build_phases(&dir, ParseOptions::default());
    let build = t0.elapsed();
    eprintln!("index timing phases (discover, read+parse, merge): {phases:?}");
    if reuse.is_none() {
        assert_eq!(v.len(), n);
    }
    let mut v = v;
    let path = dir.join("note0.md");
    let text = std::fs::read_to_string(&path).unwrap();
    let t1 = std::time::Instant::now();
    v.upsert(&path, &text);
    let reindex = t1.elapsed();
    for _ in 0..3 {
        let t = std::time::Instant::now();
        let doc = crate::parse::parse(&text, "note0", &ParseOptions::default());
        let tp = t.elapsed();
        let t = std::time::Instant::now();
        v.insert_parsed(&path, doc, SystemTime::now());
        eprintln!(
            "re-index split: parse {tp:?}, insert_parsed {:?}",
            t.elapsed()
        );
    }
    let t6 = std::time::Instant::now();
    let d = v.distinct_link_texts();
    eprintln!("distinct_link_texts ({}): {:?}", d.len(), t6.elapsed());
    let t6 = std::time::Instant::now();
    let u = crate::query::unresolved_targets(&v);
    eprintln!("unresolved_targets ({}): {:?}", u.len(), t6.elapsed());
    let t2 = std::time::Instant::now();
    let all = crate::query::all_targets(&v);
    let targets = t2.elapsed();
    // after an edit: only the touched groups are re-checked
    v.upsert(&path, &text);
    let t7 = std::time::Instant::now();
    let u2 = v.unresolved_link_texts();
    eprintln!(
        "unresolved after one edit ({}): {:?}",
        u2.len(),
        t7.elapsed()
    );
    let t7 = std::time::Instant::now();
    let all2 = crate::query::all_targets(&v);
    eprintln!(
        "all_targets after one edit ({}): {:?}",
        all2.len(),
        t7.elapsed()
    );
    let t3 = std::time::Instant::now();
    let fid = v.file_id(&path).unwrap();
    let un = crate::query::unresolved_in_file(&v, fid);
    let backlinks = crate::query::references_to(&v, &crate::query::Target::File(fid));
    let q = t3.elapsed();
    let big: String = text.repeat(100_000 / 200);
    let t5 = std::time::Instant::now();
    let _ = crate::parse::parse(&big, "note0", &ParseOptions::default());
    eprintln!("parse alone of 100k-line note: {:?}", t5.elapsed());
    let t4 = std::time::Instant::now();
    v.upsert(&path, &big);
    let big_reindex = t4.elapsed();
    eprintln!(
        "index timing: build {n} notes x 200 lines: {build:?}; re-index one note: {reindex:?}; \
         all_targets ({} targets): {targets:?}; unresolved_in_file ({}) + backlinks ({}): {q:?}; \
         re-index 100k-line note: {big_reindex:?}",
        all.len(),
        un.len(),
        backlinks.len()
    );
    assert!(build < Duration::from_secs(20));
    if reuse.is_none() {
        std::fs::remove_dir_all(&dir).ok();
    } else {
        std::fs::write(&path, &text).ok();
    }
}

#[allow(dead_code)]
fn _assert_send_sync() {
    fn is<T: Send + Sync>() {}
    is::<Vault>();
}
