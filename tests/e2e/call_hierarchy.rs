//! Call hierarchy for Markdown links (#472): `textDocument/prepareCallHierarchy`,
//! `callHierarchy/outgoingCalls` (forward links) and `callHierarchy/incomingCalls`
//! (backlinks).
//!
//! Every test runs on a copy of the study vault plus a few notes written into
//! the temp copy before the server starts. Their names occur nowhere in the
//! study vault, so the expected sets are complete and exact.

#[allow(unused_imports)]
use crate::harness::*;
use serde_json::{json, Value};

const ALPHA: &str = "CH alpha.md";
const ALPHA_TEXT: &str = "# CH alpha

Links: [[CH beta]] and [[CH beta#Beta heading]] and [md](<CH beta>).

## Alpha section

Self [[CH alpha]], missing [[CH nowhere]], again [[CH beta]].
";

const BETA: &str = "CH beta.md";
const BETA_TEXT: &str = "# CH beta

## Beta heading

A block. ^chblk
";

const GAMMA: &str = "CH gamma.md";
const GAMMA_TEXT: &str = "Back to [[CH alpha]] and [[CH beta#^chblk]].
";

fn start(name: &str) -> Server {
    let vault = TempVault::new(name);
    for (rel, text) in [(ALPHA, ALPHA_TEXT), (BETA, BETA_TEXT), (GAMMA, GAMMA_TEXT)] {
        vault.write(rel, text);
    }
    Server::spawn(vault, Options::default())
}

fn prepare(server: &mut Server, rel: &str, pos: (u32, u32)) -> Vec<Value> {
    let uri = server.uri(rel);
    let result = server.call(
        "textDocument/prepareCallHierarchy",
        json!({"textDocument": {"uri": uri}, "position": position(pos.0, pos.1)}),
    );
    result.as_array().cloned().unwrap_or_default()
}

fn prepare_one(server: &mut Server, rel: &str, pos: (u32, u32)) -> Value {
    let items = prepare(server, rel, pos);
    assert_eq!(items.len(), 1, "expected one item, got {items:?}");
    items[0].clone()
}

/// A position two characters into the first occurrence of `needle`.
fn inside(text: &str, needle: &str) -> (u32, u32) {
    let (l, c) = pos_of(text, needle);
    (l, c + 2)
}

/// `(name, file, kind)` of an item.
fn ident(server: &Server, item: &Value) -> (String, String, u64) {
    let uri = item["uri"].as_str().unwrap();
    let root = server.uri("");
    let file = uri.strip_prefix(root.as_str()).unwrap_or(uri);
    let file = file.trim_start_matches('/').replace("%20", " ");
    (
        item["name"].as_str().unwrap().to_string(),
        file,
        item["kind"].as_u64().unwrap(),
    )
}

/// `[(name, file, kind, fromRanges)]` of an outgoing (`to`) or incoming (`from`) result.
fn calls(server: &Server, result: &Value, key: &str) -> Vec<(String, String, u64, Vec<Value>)> {
    let mut v = result
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            let (n, f, k) = ident(server, &c[key]);
            (n, f, k, c["fromRanges"].as_array().unwrap().clone())
        })
        .collect::<Vec<_>>();
    v.sort_by(|a, b| (&a.1, &a.0).cmp(&(&b.1, &b.0)));
    v
}

const FILE: u64 = 1;
const STRUCT: u64 = 23;
const KEY: u64 = 20;

fn s(x: &str) -> String {
    x.to_string()
}

#[test]
fn prepare_picks_note_heading_block_or_link_target() {
    let mut server = start("ch-prepare");
    server.open(ALPHA);

    // Plain text: the note itself.
    let item = prepare_one(&mut server, ALPHA, pos_of(ALPHA_TEXT, "Links:"));
    assert_eq!(ident(&server, &item), (s("CH alpha"), s(ALPHA), FILE));

    // On a heading line: that heading, with its heading text as the selection.
    let item = prepare_one(&mut server, ALPHA, inside(ALPHA_TEXT, "## Alpha section"));
    assert_eq!(
        ident(&server, &item),
        (s("Alpha section"), s(ALPHA), STRUCT)
    );
    assert_eq!(item["selectionRange"]["start"], position(4, 0));

    // On a heading link: the target heading in the other note.
    let item = prepare_one(
        &mut server,
        ALPHA,
        inside(ALPHA_TEXT, "[[CH beta#Beta heading]]"),
    );
    assert_eq!(ident(&server, &item), (s("Beta heading"), s(BETA), STRUCT));

    // On a block link: the target block.
    server.open(GAMMA);
    let item = prepare_one(&mut server, GAMMA, inside(GAMMA_TEXT, "[[CH beta#^chblk]]"));
    assert_eq!(ident(&server, &item), (s("^chblk"), s(BETA), KEY));

    // On an unresolved link: nothing.
    let items = prepare(&mut server, ALPHA, inside(ALPHA_TEXT, "[[CH nowhere]]"));
    assert!(items.is_empty(), "{items:?}");
}

#[test]
fn outgoing_calls_are_forward_links_grouped_by_target() {
    let mut server = start("ch-outgoing");
    server.open(ALPHA);
    let a = ALPHA_TEXT;

    let note = prepare_one(&mut server, ALPHA, pos_of(a, "Links:"));
    let result = server.call("callHierarchy/outgoingCalls", json!({"item": note}));
    assert_eq!(
        calls(&server, &result, "to"),
        vec![
            // Self link; the unresolved [[CH nowhere]] is skipped.
            (
                s("CH alpha"),
                s(ALPHA),
                FILE,
                vec![range_of(a, "[[CH alpha]]")]
            ),
            (
                s("Beta heading"),
                s(BETA),
                STRUCT,
                vec![range_of(a, "[[CH beta#Beta heading]]")]
            ),
            (
                s("CH beta"),
                s(BETA),
                FILE,
                vec![
                    range_of(a, "[[CH beta]]"),
                    range_of(a, "[md](<CH beta>)"),
                    range_of_nth(a, "[[CH beta]]", 1),
                ]
            ),
        ]
    );

    // A heading item only has the links inside its section.
    let section = prepare_one(&mut server, ALPHA, inside(a, "## Alpha section"));
    let result = server.call("callHierarchy/outgoingCalls", json!({"item": section}));
    assert_eq!(
        calls(&server, &result, "to"),
        vec![
            (
                s("CH alpha"),
                s(ALPHA),
                FILE,
                vec![range_of(a, "[[CH alpha]]")]
            ),
            (
                s("CH beta"),
                s(BETA),
                FILE,
                vec![range_of_nth(a, "[[CH beta]]", 1)]
            ),
        ]
    );
}

#[test]
fn incoming_calls_are_backlinks_grouped_by_source_note() {
    let mut server = start("ch-incoming");
    server.open(ALPHA);
    server.open(BETA);
    let a = ALPHA_TEXT;
    let g = GAMMA_TEXT;

    // Note A: from C and from A's own self link.
    let note = prepare_one(&mut server, ALPHA, pos_of(a, "Links:"));
    let result = server.call("callHierarchy/incomingCalls", json!({"item": note}));
    assert_eq!(
        calls(&server, &result, "from"),
        vec![
            (
                s("CH alpha"),
                s(ALPHA),
                FILE,
                vec![range_of(a, "[[CH alpha]]")]
            ),
            (
                s("CH gamma"),
                s(GAMMA),
                FILE,
                vec![range_of(g, "[[CH alpha]]")]
            ),
        ]
    );

    // Note B: heading and block links roll up to the note.
    let note = prepare_one(&mut server, BETA, pos_of(BETA_TEXT, "A block"));
    assert_eq!(ident(&server, &note), (s("CH beta"), s(BETA), FILE));
    let result = server.call("callHierarchy/incomingCalls", json!({"item": note}));
    assert_eq!(
        calls(&server, &result, "from"),
        vec![
            (
                s("CH alpha"),
                s(ALPHA),
                FILE,
                vec![
                    range_of(a, "[[CH beta]]"),
                    range_of(a, "[[CH beta#Beta heading]]"),
                    range_of(a, "[md](<CH beta>)"),
                    range_of_nth(a, "[[CH beta]]", 1),
                ]
            ),
            (
                s("CH gamma"),
                s(GAMMA),
                FILE,
                vec![range_of(g, "[[CH beta#^chblk]]")]
            ),
        ]
    );

    // Heading B#Beta heading: only the heading link.
    let heading = prepare_one(&mut server, BETA, inside(BETA_TEXT, "## Beta heading"));
    let result = server.call("callHierarchy/incomingCalls", json!({"item": heading}));
    assert_eq!(
        calls(&server, &result, "from"),
        vec![(
            s("CH alpha"),
            s(ALPHA),
            FILE,
            vec![range_of(a, "[[CH beta#Beta heading]]")]
        )]
    );

    // Block B#^chblk: only C's block link.
    let block = prepare_one(&mut server, GAMMA, inside(g, "[[CH beta#^chblk]]"));
    let result = server.call("callHierarchy/incomingCalls", json!({"item": block}));
    assert_eq!(
        calls(&server, &result, "from"),
        vec![(
            s("CH gamma"),
            s(GAMMA),
            FILE,
            vec![range_of(g, "[[CH beta#^chblk]]")]
        )]
    );
}
