use std::path::PathBuf;

use tower_lsp::lsp_types::Position;

use super::*;
use crate::index::tests::{p, root, t, vault, D};
use crate::index::Vault;

/// Target with paths instead of FileIds (comparable across vaults).
fn canon(v: &Vault, t: &Target) -> String {
    match t.file_id() {
        Some(f) => {
            format!(
                "{:?}@{}",
                std::mem::discriminant(t),
                v.path(f).unwrap().display()
            ) + &format!(
                "#{}",
                match t {
                    Target::Heading(_, i)
                    | Target::Block(_, i)
                    | Target::Tag(_, i)
                    | Target::Footnote(_, i)
                    | Target::LinkRefDef(_, i) => *i as i64,
                    _ => -1,
                }
            )
        }
        None => format!("{t:?}"),
    }
}

fn canon_locs(v: &Vault, locs: &[RefLoc]) -> Vec<(PathBuf, u32)> {
    locs.iter()
        .map(|l| (v.path(l.file).unwrap().to_path_buf(), l.idx))
        .collect()
}

/// Every query answer of `a` equals `b`'s (b is a fresh rebuild of a).
pub(crate) fn compare_queries(a: &Vault, b: &Vault, round: usize, step: usize) {
    let ta: Vec<String> = all_targets(a).iter().map(|t| canon(a, t)).collect();
    let tb: Vec<String> = all_targets(b).iter().map(|t| canon(b, t)).collect();
    assert_eq!(ta, tb, "all_targets differ (round {round} step {step})");
    for (x, y) in all_targets(a).iter().zip(all_targets(b).iter()) {
        assert_eq!(
            canon_locs(a, &references_to(a, x)),
            canon_locs(b, &references_to(b, y)),
            "references_to {} (round {round} step {step})",
            canon(a, x)
        );
        // brute-force cross-check of the index-driven backlinks
        assert_eq!(
            canon_locs(a, &references_to(a, x)),
            canon_locs(a, &brute_references_to(a, x)),
            "brute references_to {} (round {round} step {step})",
            canon(a, x)
        );
    }
    let ua: Vec<String> = unresolved_targets(a)
        .iter()
        .map(|t| format!("{t:?}"))
        .collect();
    assert_eq!(
        ua,
        brute_unresolved(a),
        "unresolved vs main-style string set (round {round} step {step})"
    );
    for (f, e) in a.files() {
        let g = b.file_id(&e.path).unwrap();
        for r in &e.doc.references {
            let ra: Vec<String> = resolve(a, f, r).iter().map(|t| canon(a, t)).collect();
            let rb: Vec<String> = resolve(b, g, r).iter().map(|t| canon(b, t)).collect();
            assert_eq!(ra, rb, "resolve {r:?}");
            let brute: Vec<String> = brute_resolve(a, f, r).iter().map(|t| canon(a, t)).collect();
            assert_eq!(ra, brute, "brute resolve {r:?} (round {round} step {step})");
        }
        assert_eq!(unresolved_in_file(a, f), unresolved_in_file(b, g));
    }
}

fn slug_variant(s: &str) -> Option<String> {
    let (f, h) = s.split_once('#')?;
    let v = format!("{f}#{}", h.replace(' ', "-"));
    (v != s).then_some(v)
}

/// `main`'s `select_referenceable_nodes(None)` unresolved tail, string-set version (without
/// the tag short names; see the report / REWRITE.md behaviour differences).
fn brute_unresolved(v: &Vault) -> Vec<String> {
    use std::collections::{BTreeMap, HashSet};
    let mut set: HashSet<String> = HashSet::new();
    for (f, _) in v.files() {
        for t in targets_in_file(v, f) {
            if matches!(
                t,
                Target::Tag(..) | Target::Footnote(..) | Target::LinkRefDef(..)
            ) {
                continue;
            }
            let rn = refname(v, &t).unwrap();
            let path = rn.path.clone().unwrap();
            let short = format!(
                "{}{}",
                path.rsplit('/').next().unwrap(),
                rn.infile
                    .as_ref()
                    .map(|i| format!("#{i}"))
                    .unwrap_or_default()
            );
            for x in [rn.full.clone(), short] {
                if let Some(s) = slug_variant(&x) {
                    set.insert(s);
                }
                set.insert(x);
            }
        }
    }
    let mut first: BTreeMap<String, (FileId, usize)> = BTreeMap::new();
    for (f, e) in v.files() {
        for (i, r) in e.doc.references.iter().enumerate() {
            if !r.kind.is_link() {
                continue;
            }
            let ent = first.entry(r.text.clone()).or_insert((f, i));
            if (f, i) < *ent {
                *ent = (f, i);
            }
        }
    }
    first
        .into_iter()
        .filter(|(text, _)| {
            // v2 fix: path links are normalized as resolution does (`./`, `/`, `%20`, `\ `).
            let (f, h) = match text.split_once('#') {
                Some((f, h)) => (f, Some(h)),
                None => (text.as_str(), None),
            };
            let path_text = f.contains('/').then(|| {
                let n = crate::index::normalize_path_link(f);
                let p = n
                    .strip_prefix("./")
                    .or_else(|| n.strip_prefix('/'))
                    .unwrap_or(&n)
                    .to_string();
                match h {
                    Some(h) => format!("{p}#{h}"),
                    None => p,
                }
            });
            [Some(text.clone()), path_text]
                .into_iter()
                .flatten()
                .all(|t| {
                    let norm = slug_variant(&t).unwrap_or(t.clone());
                    !set.contains(&t) && !set.contains(&norm)
                })
        })
        .map(|(_, (f, i))| {
            format!(
                "{:?}",
                super::unresolved_target_for(&v.doc(f).unwrap().references[i]).unwrap()
            )
        })
        .collect()
}

/// `main`'s `Reference::references` against one resolved target, written naively.
fn brute_references(v: &Vault, file: FileId, r: &Reference, t: &Target) -> bool {
    let rel = |f: &FileId| v.entry(*f).unwrap().rel.clone();
    let doc = |f: &FileId| v.doc(*f).unwrap();
    let lower_slug = |s: &str| s.to_lowercase().replace(' ', "-");
    match t {
        Target::File(f) => {
            matches!(r.kind, RefKind::WikiFile | RefKind::MdFile)
                && matches_path_or_file(&r.file, &rel(f))
        }
        Target::Heading(f, i) | Target::Block(f, i) => {
            let infile = match t {
                Target::Heading(..) => doc(f).headings[*i].text.clone(),
                _ => doc(f).block_ids[*i].index.clone(),
            };
            let kind_ok = match t {
                Target::Heading(..) => matches!(r.kind, RefKind::WikiHeading | RefKind::MdHeading),
                _ => matches!(r.kind, RefKind::WikiBlock | RefKind::MdBlock),
            };
            kind_ok
                && matches_path_or_file(&r.file, &rel(f))
                && lower_slug(r.infile.as_deref().unwrap()) == lower_slug(&infile)
        }
        Target::Tag(f, i) => {
            r.kind == RefKind::Tag && r.text == format!("#{}", doc(f).tags[*i].name)
        }
        Target::Footnote(f, i) => {
            r.kind == RefKind::Footnote && *f == file && r.text == doc(f).footnotes[*i].index
        }
        Target::LinkRefDef(f, i) => {
            r.kind == RefKind::LinkRef
                && *f == file
                && r.text.to_lowercase() == doc(f).link_ref_defs[*i].label.to_lowercase()
        }
        _ => false,
    }
}

fn brute_resolve(v: &Vault, file: FileId, r: &Reference) -> Vec<Target> {
    let mut files: Vec<_> = v.files().map(|(id, e)| (e.path.clone(), id)).collect();
    files.sort();
    let mut out: Vec<Target> = files
        .iter()
        .flat_map(|(_, f)| targets_in_file(v, *f))
        .filter(|t| brute_references(v, file, r, t))
        .collect();
    // tags across files: resolve orders by (path, index) which is the same as file order
    if out.is_empty() {
        out.extend(super::unresolved_target_for(r));
    }
    out
}

/// `main`'s `matches_reference`, naive scan over every reference of the vault.
fn brute_references_to(v: &Vault, t: &Target) -> Vec<RefLoc> {
    let mut out = vec![];
    for (f, e) in v.files() {
        for (i, r) in e.doc.references.iter().enumerate() {
            let hit = match t {
                Target::File(g) => {
                    r.kind.is_link() && matches_path_or_file(&r.file, &v.entry(*g).unwrap().rel)
                }
                Target::UnresolvedFile { text } => {
                    r.kind.is_link() && matches_path_or_file(&r.file, text)
                }
                Target::Tag(g, j) => {
                    let name = format!("#{}", v.doc(*g).unwrap().tags[*j].name);
                    let a: Vec<&str> = name.split('/').collect();
                    let b: Vec<&str> = r.text.split('/').collect();
                    r.kind == RefKind::Tag && b.get(0..a.len()) == Some(&a[..])
                }
                Target::UnresolvedHeading { file, heading } => {
                    matches!(r.kind, RefKind::WikiHeading | RefKind::MdHeading)
                        && matches_path_or_file(&r.file, file)
                        && infile_key(r.infile.as_deref().unwrap()) == infile_key(heading)
                }
                Target::UnresolvedBlock { file, index } => {
                    matches!(r.kind, RefKind::WikiBlock | RefKind::MdBlock)
                        && matches_path_or_file(&r.file, file)
                        && infile_key(r.infile.as_deref().unwrap()) == infile_key(index)
                }
                _ => brute_references(v, f, r, t),
            };
            if hit {
                out.push(RefLoc {
                    file: f,
                    idx: i as u32,
                });
            }
        }
    }
    sort_newest_first(v, &mut out);
    out
}

fn texts(v: &Vault, locs: &[RefLoc]) -> Vec<String> {
    locs.iter()
        .map(|l| v.reference(*l).unwrap().text.clone())
        .collect()
}

fn id(v: &Vault, rel: &str) -> FileId {
    v.file_id(&p(rel)).unwrap()
}

fn r<'a>(v: &'a Vault, rel: &str, idx: usize) -> &'a Reference {
    &v.doc(id(v, rel)).unwrap().references[idx]
}

// ---- matching primitives ----

#[test]
fn path_or_file_matching() {
    assert!(matches_path_or_file("Note", "dir/note"));
    assert!(matches_path_or_file("NOTE", "note"));
    assert!(
        !matches_path_or_file("dir/Note", "dir/note"),
        "path links are case-sensitive"
    );
    assert!(matches_path_or_file("dir/note", "dir/note"));
    assert!(matches_path_or_file("./dir/note", "dir/note"));
    assert!(matches_path_or_file("/dir/note", "dir/note"));
    assert!(
        !matches_path_or_file(".//dir/note", "dir/note"),
        "only one prefix stripped"
    );
    assert!(matches_path_or_file("dir/my%20note", "dir/my note"));
    assert!(matches_path_or_file("dir/my\\ note", "dir/my note"));
    assert!(
        !matches_path_or_file("my%20note", "my note"),
        "no decoding without '/'"
    );
    assert!(!matches_path_or_file("other/note", "dir/note"));
    assert!(matches_path_or_file("Ünïcode", "dir/ünÏcode"));
}

#[test]
fn label_and_infile_keys() {
    assert!(label_eq("Foo", "foo"));
    assert!(label_eq("a  b", "A\nb"));
    assert!(!label_eq("ab", "a b"));
    assert_eq!(infile_key("Two Words"), "two-words");
}

// ---- resolution ----

fn sample() -> Vault {
    let mut v = vault();
    v.insert_parsed(
        &p("dir/Target"),
        D::new("Target", "# Heading One\ntext ^blk\n#tag/sub\n#tag\n")
            .heading("# Heading One")
            .block("blk")
            .tag("tag/sub")
            .tag("tag")
            .build(),
        t(10),
    );
    v.insert_parsed(
        &p("src"),
        D::new(
            "src",
            "[[target]] [[dir/Target]] [[Target#heading one]] [[target#Heading-One]] [[Target#^blk]] \
             [[missing]] [[Target#Nope]] [[Target#^nope]] [x](dir/Target.md) [[dir/target]] #tag #tag/sub #ta [^1] [lbl] [[Target#blk]]\n\
             [^1]: foot\n[LBL]: http://x\n",
        )
        .wiki("target")
        .wiki("dir/Target")
        .wiki("Target#heading one")
        .wiki("target#Heading-One")
        .wiki("Target#^blk")
        .wiki("missing")
        .wiki("Target#Nope")
        .wiki("Target#^nope")
        .md("x", "dir/Target.md")
        .wiki("dir/target")
        .tag("tag")
        .tag("tag/sub")
        .tag("ta")
        .footnote_ref("1")
        .link_ref("lbl")
        .wiki("Target#blk")
        .footnote_def("1", "foot")
        .link_ref_def("LBL", "http://x")
        .build(),
        t(20),
    );
    v
}

#[test]
fn resolve_file_links() {
    let v = sample();
    let s = id(&v, "src");
    let tg = id(&v, "dir/Target");
    assert_eq!(resolve(&v, s, r(&v, "src", 0)), vec![Target::File(tg)]);
    assert_eq!(resolve(&v, s, r(&v, "src", 1)), vec![Target::File(tg)]);
    assert_eq!(
        resolve(&v, s, r(&v, "src", 8)),
        vec![Target::File(tg)],
        "md link .md stripped"
    );
    assert_eq!(
        resolve(&v, s, r(&v, "src", 9)),
        vec![Target::UnresolvedFile {
            text: "dir/target".into()
        }],
        "path links are case-sensitive"
    );
    assert_eq!(
        resolve(&v, s, r(&v, "src", 5)),
        vec![Target::UnresolvedFile {
            text: "missing".into()
        }]
    );
    assert!(is_unresolved(&v, s, r(&v, "src", 5)));
    assert!(!is_unresolved(&v, s, r(&v, "src", 0)));
}

#[test]
fn resolve_heading_and_block_links() {
    let v = sample();
    let s = id(&v, "src");
    let tg = id(&v, "dir/Target");
    assert_eq!(
        resolve(&v, s, r(&v, "src", 2)),
        vec![Target::Heading(tg, 0)],
        "case-insensitive"
    );
    assert_eq!(
        resolve(&v, s, r(&v, "src", 3)),
        vec![Target::Heading(tg, 0)],
        "slug form"
    );
    assert_eq!(resolve(&v, s, r(&v, "src", 4)), vec![Target::Block(tg, 0)]);
    assert_eq!(
        resolve(&v, s, r(&v, "src", 6)),
        vec![Target::UnresolvedHeading {
            file: "Target".into(),
            heading: "Nope".into()
        }]
    );
    assert_eq!(
        resolve(&v, s, r(&v, "src", 7)),
        vec![Target::UnresolvedBlock {
            file: "Target".into(),
            index: "nope".into()
        }]
    );
    // Fix (#153): a heading link whose infile equals a block id does not resolve to the
    // block (main matched headings and blocks interchangeably).
    assert_eq!(
        resolve(&v, s, r(&v, "src", 15)),
        vec![Target::UnresolvedHeading {
            file: "Target".into(),
            heading: "blk".into()
        }]
    );
}

#[test]
fn resolve_tags_exact_and_same_file_kinds() {
    let v = sample();
    let s = id(&v, "src");
    let tg = id(&v, "dir/Target");
    let tag = |n: usize| resolve(&v, s, r(&v, "src", n));
    // src's own body tags are tag targets too
    assert_eq!(tag(10), vec![Target::Tag(tg, 1), Target::Tag(s, 0)]);
    assert_eq!(tag(11), vec![Target::Tag(tg, 0), Target::Tag(s, 1)]);
    assert_eq!(
        tag(12),
        vec![Target::Tag(s, 2)],
        "#ta is not a prefix match"
    );
    assert_eq!(tag(13), vec![Target::Footnote(s, 0)]);
    assert_eq!(
        tag(14),
        vec![Target::LinkRefDef(s, 0)],
        "link refs case-insensitive"
    );
    assert!(!is_unresolved(&v, s, r(&v, "src", 12)));
    assert_eq!(unresolved_in_file(&v, s), vec![5, 6, 7, 9, 15]);
}

#[test]
fn footnotes_and_link_refs_are_same_file() {
    let mut v = sample();
    v.insert_parsed(
        &p("other"),
        D::new("other", "[^1] [lbl]")
            .footnote_ref("1")
            .link_ref("lbl")
            .build(),
        t(1),
    );
    let o = id(&v, "other");
    assert!(resolve(&v, o, r(&v, "other", 0)).is_empty());
    assert!(resolve(&v, o, r(&v, "other", 1)).is_empty());
    assert!(
        !is_unresolved(&v, o, r(&v, "other", 0)),
        "footnotes are never unresolved"
    );
    let s = id(&v, "src");
    assert_eq!(
        texts(&v, &references_to(&v, &Target::Footnote(s, 0))),
        vec!["^1"]
    );
    assert_eq!(
        texts(&v, &references_to(&v, &Target::LinkRefDef(s, 0))),
        vec!["lbl"]
    );
}

// ---- backlinks ----

#[test]
fn file_backlinks_include_heading_and_block_links() {
    let v = sample();
    let tg = id(&v, "dir/Target");
    let got = texts(&v, &references_to(&v, &Target::File(tg)));
    assert_eq!(
        got,
        // one file: main's within-file order reversed (wiki links, then the md link)
        vec![
            "Target#blk",
            "dir/Target",
            "Target#^nope",
            "Target#Nope",
            "Target#^blk",
            "target#Heading-One",
            "Target#heading one",
            "dir/Target",
            "target"
        ]
    );
}

#[test]
fn heading_block_backlinks() {
    let v = sample();
    let tg = id(&v, "dir/Target");
    assert_eq!(
        texts(&v, &references_to(&v, &Target::Heading(tg, 0))),
        vec!["target#Heading-One", "Target#heading one"]
    );
    assert_eq!(
        texts(&v, &references_to(&v, &Target::Block(tg, 0))),
        vec!["Target#^blk"],
        "heading links never back-link a block (#153)"
    );
}

#[test]
fn tag_backlinks_are_segment_prefix() {
    let v = sample();
    let tg = id(&v, "dir/Target");
    // Tag(tg,1) = #tag: matches #tag and #tag/sub in both files, not #ta
    let mut got = texts(&v, &references_to(&v, &Target::Tag(tg, 1)));
    got.sort();
    assert_eq!(got, vec!["#tag", "#tag", "#tag/sub", "#tag/sub"]);
    let got = texts(&v, &references_to(&v, &Target::Tag(tg, 0)));
    assert_eq!(got, vec!["#tag/sub", "#tag/sub"]);
}

#[test]
fn unresolved_backlinks() {
    let mut v = sample();
    v.insert_parsed(
        &p("more"),
        D::new("more", "[[Missing]] [[missing#h]]")
            .wiki("Missing")
            .wiki("missing#h")
            .build(),
        t(30),
    );
    let got = texts(
        &v,
        &references_to(
            &v,
            &Target::UnresolvedFile {
                text: "missing".into(),
            },
        ),
    );
    assert_eq!(
        got,
        vec!["missing#h", "Missing", "missing"],
        "newest file first, last-first within a file; any link kind"
    );
    let got = texts(
        &v,
        &references_to(
            &v,
            &Target::UnresolvedHeading {
                file: "missing".into(),
                heading: "H".into(),
            },
        ),
    );
    assert_eq!(got, vec!["missing#h"]);
}

#[test]
fn references_sorted_newest_first_reversed_within_file() {
    let mut v = vault();
    v.insert_parsed(&p("t"), D::new("t", "").build(), t(0));
    v.insert_parsed(
        &p("old"),
        D::new("old", "[[t]] [[t#a]]").wiki("t").wiki("t#a").build(),
        t(1),
    );
    v.insert_parsed(
        &p("new"),
        D::new("new", "[[t]] [[T]]").wiki("t").wiki("T").build(),
        t(9),
    );
    let tid = id(&v, "t");
    let locs = references_to(&v, &Target::File(tid));
    let got: Vec<(PathBuf, u32)> = canon_locs(&v, &locs);
    assert_eq!(
        got,
        vec![(p("new"), 1), (p("new"), 0), (p("old"), 1), (p("old"), 0)]
    );
}

// ---- all_targets / unresolved targets ----

#[test]
fn all_targets_order_and_unresolved_tail() {
    let v = sample();
    let all = all_targets(&v);
    let tg = id(&v, "dir/Target");
    let s = id(&v, "src");
    // dir/Target.md sorts before src.md
    assert_eq!(
        &all[0..5],
        &[
            Target::File(tg),
            Target::Heading(tg, 0),
            Target::Block(tg, 0),
            Target::Tag(tg, 0),
            Target::Tag(tg, 1),
        ]
    );
    assert_eq!(all[5], Target::File(s));
    let unresolved: Vec<&Target> = all.iter().filter(|t| t.is_unresolved()).collect();
    assert_eq!(
        unresolved,
        vec![
            &Target::UnresolvedHeading {
                file: "Target".into(),
                heading: "Nope".into()
            },
            &Target::UnresolvedBlock {
                file: "Target".into(),
                index: "nope".into()
            },
            &Target::UnresolvedHeading {
                file: "Target".into(),
                heading: "blk".into()
            },
            // `main` checks texts against refnames case-sensitively: "Target#heading one" and
            // "dir/target" are listed although the first resolves
            &Target::UnresolvedHeading {
                file: "Target".into(),
                heading: "heading one".into()
            },
            &Target::UnresolvedFile {
                text: "dir/target".into()
            },
            &Target::UnresolvedFile {
                text: "missing".into()
            },
            &Target::UnresolvedFile {
                text: "target".into()
            },
            &Target::UnresolvedHeading {
                file: "target".into(),
                heading: "Heading-One".into()
            },
        ]
    );
    assert!(all
        .iter()
        .skip_while(|t| !t.is_unresolved())
        .all(|t| t.is_unresolved()));
}

#[test]
fn all_targets_slug_forms_count_as_resolved() {
    let mut v = vault();
    v.insert_parsed(
        &p("n"),
        D::new("n", "# Two Words\n").heading("# Two Words").build(),
        t(0),
    );
    v.insert_parsed(
        &p("m"),
        D::new("m", "[[n#Two Words]] [[n#Two-Words]] [[n#Two-Words-X]]")
            .wiki("n#Two Words")
            .wiki("n#Two-Words")
            .wiki("n#Two-Words-X")
            .build(),
        t(0),
    );
    let un: Vec<Target> = all_targets(&v)
        .iter()
        .filter(|t| t.is_unresolved())
        .cloned()
        .collect();
    assert_eq!(
        un,
        vec![Target::UnresolvedHeading {
            file: "n".into(),
            heading: "Two-Words-X".into()
        }]
    );
}

#[test]
fn all_targets_cached_by_generation() {
    let mut v = sample();
    let a = all_targets(&v);
    let b = all_targets(&v);
    assert!(Arc::ptr_eq(&a, &b));
    v.remove(&p("src"));
    let c = all_targets(&v);
    assert!(!Arc::ptr_eq(&a, &c));
    assert!(c.iter().all(|t| !t.is_unresolved()));
    assert_eq!(c.len(), 5);
}

// ---- positions ----

#[test]
fn reference_and_target_at() {
    let v = sample();
    let s = id(&v, "src");
    let tg = id(&v, "dir/Target");
    let (loc, rf) = reference_at(&v, s, Position::new(0, 0)).unwrap();
    assert_eq!((loc.idx, rf.text.as_str()), (0, "target"));
    assert_eq!(
        reference_at(&v, s, Position::new(0, 9)).unwrap().0.idx,
        0,
        "end inclusive"
    );
    assert!(reference_at(&v, s, Position::new(5, 0)).is_none());
    assert_eq!(
        target_at(&v, tg, Position::new(0, 3)),
        Target::Heading(tg, 0)
    );
    assert_eq!(target_at(&v, tg, Position::new(1, 6)), Target::Block(tg, 0));
    assert_eq!(target_at(&v, tg, Position::new(2, 2)), Target::Tag(tg, 0));
    assert_eq!(target_at(&v, tg, Position::new(4, 0)), Target::File(tg));
    assert_eq!(
        target_at(&v, s, Position::new(1, 2)),
        Target::Footnote(s, 0)
    );
    assert_eq!(
        target_at(&v, s, Position::new(2, 2)),
        Target::LinkRefDef(s, 0)
    );
    assert_eq!(targets_in_file(&v, s).len(), 1 + 3 + 1 + 1);
}

// ---- names, ranges, paths ----

#[test]
fn refnames_ranges_paths() {
    let v = sample();
    let tg = id(&v, "dir/Target");
    let s = id(&v, "src");
    let rn = |t: Target| refname(&v, &t).unwrap();
    assert_eq!(
        rn(Target::File(tg)),
        Refname {
            full: "dir/Target".into(),
            path: Some("dir/Target".into()),
            infile: None
        }
    );
    assert_eq!(rn(Target::Heading(tg, 0)).full, "dir/Target#Heading One");
    assert_eq!(
        rn(Target::Heading(tg, 0)).infile.as_deref(),
        Some("Heading One")
    );
    assert_eq!(rn(Target::Block(tg, 0)).full, "dir/Target#^blk");
    assert_eq!(rn(Target::Block(tg, 0)).infile.as_deref(), Some("^blk"));
    assert_eq!(
        rn(Target::Tag(tg, 0)),
        Refname {
            full: "#tag/sub".into(),
            path: Some("tag/sub".into()),
            infile: None
        }
    );
    assert_eq!(
        rn(Target::Footnote(s, 0)),
        Refname {
            full: "^1".into(),
            path: None,
            infile: None
        }
    );
    assert_eq!(rn(Target::LinkRefDef(s, 0)).full, "LBL");
    assert_eq!(
        rn(Target::UnresolvedBlock {
            file: "a".into(),
            index: "x".into()
        })
        .full,
        "a#^x"
    );
    assert_eq!(
        rn(Target::UnresolvedHeading {
            file: "a".into(),
            heading: "H".into()
        })
        .path
        .as_deref(),
        Some("a")
    );

    assert_eq!(
        target_range(&v, &Target::File(tg)),
        Some(Range::new(Position::new(0, 0), Position::new(0, 1)))
    );
    assert_eq!(
        target_range(&v, &Target::Heading(tg, 0)),
        Some(Range::new(Position::new(0, 0), Position::new(0, 13)))
    );
    assert_eq!(
        target_range(&v, &Target::UnresolvedFile { text: "x".into() }),
        None
    );

    assert_eq!(target_path(&v, &Target::Heading(tg, 0)), p("dir/Target"));
    assert_eq!(
        target_path(&v, &Target::UnresolvedFile { text: "a/b".into() }),
        root().join("a/b")
    );
    assert_eq!(
        target_path(
            &v,
            &Target::UnresolvedHeading {
                file: "q".into(),
                heading: "h".into()
            }
        ),
        root().join("q")
    );
    assert_eq!(rel_path(&v, &p("x/y")).as_deref(), Some("x/y"));
}

// ---- previews ----

#[test]
fn previews() {
    let mut v = vault();
    let text: String = (0..20)
        .map(|i| format!("line {i}\n"))
        .collect::<String>()
        .replacen("line 2\n", "# H\n", 1)
        .replacen("line 5\n", "x ^b\n", 1)
        .replacen("line 7\n", "#t7\n", 1)
        + "[^1]: fn\n[r]: url\n";
    v.insert_parsed(
        &p("f"),
        D::new("f", &text)
            .heading("# H")
            .block("b")
            .footnote_def("1", "fn")
            .link_ref_def("r", "url")
            .tag("t7")
            .build(),
        t(0),
    );
    v.insert_parsed(
        &p("one"),
        D::new("one", "# only #x")
            .heading("# only #x")
            .tag("x")
            .build(),
        t(0),
    );
    let f = id(&v, "f");
    let one = id(&v, "one");
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    assert_eq!(
        preview(&v, &Target::File(f)),
        Some(Preview::Text(lines[0..=13].concat()))
    );
    assert_eq!(
        preview(&v, &Target::Heading(f, 0)),
        Some(Preview::Text(lines[2..=12].concat()))
    );
    assert_eq!(
        preview(&v, &Target::Block(f, 0)),
        Some(Preview::Text("x ^b\n".into()))
    );
    assert_eq!(
        preview(&v, &Target::Footnote(f, 0)),
        Some(Preview::Text("[^1]: fn\n".into()))
    );
    assert_eq!(
        preview(&v, &Target::LinkRefDef(f, 0)),
        Some(Preview::Text("[r]: url\n".into()))
    );
    assert_eq!(preview(&v, &Target::Tag(f, 0)), None);
    assert_eq!(preview(&v, &Target::File(one)), Some(Preview::Empty));
    assert_eq!(preview(&v, &Target::Heading(one, 0)), Some(Preview::Empty));
    assert_eq!(
        preview(&v, &Target::Tag(one, 0)),
        Some(Preview::Empty),
        "main checks single-line first"
    );
    assert_eq!(
        preview(&v, &Target::UnresolvedFile { text: "f".into() }),
        None
    );
}

#[test]
fn heading_preview_near_end_of_file() {
    let mut v = vault();
    v.insert_parsed(
        &p("f"),
        D::new("f", "a\n# H\nb").heading("# H").build(),
        t(0),
    );
    let f = id(&v, "f");
    assert_eq!(
        preview(&v, &Target::Heading(f, 0)),
        Some(Preview::Text("# H\nb".into()))
    );
}

// ---- parse-dependent (pass once `parse::parse` lands) ----

#[test]
fn parsed_end_to_end_resolution() {
    let mut v = vault();
    v.upsert(&p("notes/Alpha"), "# Intro\nSome text ^b1\n#topic/rust\n");
    v.upsert(
        &p("beta"),
        "[[alpha]] [[Alpha#intro]] [[alpha#^b1]] [md](notes/Alpha.md) [[ghost]] #topic\n",
    );
    let b = id(&v, "beta");
    let a = id(&v, "notes/Alpha");
    let refs = &v.doc(b).unwrap().references;
    assert_eq!(refs.len(), 6);
    assert_eq!(resolve(&v, b, &refs[0]), vec![Target::File(a)]);
    assert_eq!(resolve(&v, b, &refs[1]), vec![Target::Heading(a, 0)]);
    assert_eq!(resolve(&v, b, &refs[2]), vec![Target::Block(a, 0)]);
    // order: wikilinks, md links, tags
    assert_eq!(resolve(&v, b, &refs[4]), vec![Target::File(a)]);
    assert_eq!(unresolved_in_file(&v, b), vec![3]);
    assert_eq!(references_to(&v, &Target::File(a)).len(), 4);
    let topic_rust = Target::Tag(a, 0);
    assert_eq!(references_to(&v, &topic_rust).len(), 1);
    assert!(
        resolve(&v, b, &refs[5]).iter().all(|t| *t != topic_rust),
        "tag resolution is exact"
    );
}

#[test]
fn block_links_and_heading_links_do_not_cross_match() {
    // #153: a block id equal to a heading's text.
    let tv = crate::features::ui::test_util::TestVault::new(&[(
        "n.md",
        "# moonrise\n\nText ^moonrise\n\n[[#^moonrise]] [[#moonrise]]\n",
    )]);
    let v = &tv.vault;
    let f = v.file_id(&tv.path("n.md")).unwrap();
    let doc = v.doc(f).unwrap();
    let block_link = doc
        .references
        .iter()
        .find(|r| r.text.contains('^'))
        .unwrap();
    let heading_link = doc
        .references
        .iter()
        .find(|r| r.text == "n#moonrise")
        .unwrap();
    assert_eq!(super::resolve(v, f, block_link), vec![Target::Block(f, 0)]);
    assert_eq!(
        super::resolve(v, f, heading_link),
        vec![Target::Heading(f, 0)]
    );
    let refs = |t: &Target| {
        references_to(v, t)
            .into_iter()
            .map(|l| v.reference(l).unwrap().text.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(refs(&Target::Block(f, 0)), vec!["n#^moonrise"]);
    assert_eq!(refs(&Target::Heading(f, 0)), vec!["n#moonrise"]);
}
