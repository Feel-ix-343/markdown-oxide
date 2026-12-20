//! Parser tests: `main`'s parser unit tests ported to the new types, plus tests for the
//! intentional fixes (#487, #471, #535, #540, no line cap).

use tower_lsp::lsp_types::{Position, Range};

use super::*;
use crate::model::{Heading, ParseOptions, ParsedDoc, RefKind, Reference};

fn p(text: &str) -> ParsedDoc {
    parse(text, "test", &ParseOptions::default())
}

fn r(sl: u32, sc: u32, el: u32, ec: u32) -> Range {
    Range {
        start: Position::new(sl, sc),
        end: Position::new(el, ec),
    }
}

fn link(kind: RefKind, text: &str, range: Range) -> Reference {
    let (file, infile) = match text.split_once('#') {
        Some((f, i)) if kind.is_link() => {
            (f.to_string(), Some(i.trim_start_matches('^').to_string()))
        }
        _ if kind.is_link() => (text.to_string(), None),
        _ => (String::new(), None),
    };
    Reference {
        kind,
        text: text.into(),
        file,
        infile,
        display: None,
        range,
        embed: false,
    }
}

fn with_display(mut r: Reference, d: &str) -> Reference {
    r.display = Some(d.into());
    r
}

fn refs_of(doc: &ParsedDoc, kind: RefKind) -> Vec<Reference> {
    doc.references
        .iter()
        .filter(|r| r.kind == kind)
        .cloned()
        .collect()
}

fn ref_texts(doc: &ParsedDoc) -> Vec<String> {
    doc.references.iter().map(|r| r.text.clone()).collect()
}

fn heading_pairs(doc: &ParsedDoc) -> Vec<(u8, String)> {
    doc.headings
        .iter()
        .map(|h| (h.level, h.text.clone()))
        .collect()
}

// ---------------------------------------------------------------------------------------
// main: vault_tests (links)
// ---------------------------------------------------------------------------------------

#[test]
fn wiki_link_parsing() {
    let doc = p("This is a [[link]] [[link 2]]\n[[link 3]]");
    assert_eq!(
        doc.references,
        vec![
            link(RefKind::WikiFile, "link", r(0, 10, 0, 18)),
            link(RefKind::WikiFile, "link 2", r(0, 19, 0, 29)),
            link(RefKind::WikiFile, "link 3", r(1, 0, 1, 10)),
        ]
    );
}

#[test]
fn wiki_link_heading_parsing() {
    let doc = p("This is a [[link#heading]]");
    assert_eq!(
        doc.references,
        vec![link(RefKind::WikiHeading, "link#heading", r(0, 10, 0, 26))]
    );
    assert_eq!(doc.references[0].file, "link");
    assert_eq!(doc.references[0].infile.as_deref(), Some("heading"));
}

#[test]
fn wiki_link_indexedblock_parsing() {
    let doc = p("This is a [[link#^index1]]");
    assert_eq!(
        doc.references,
        vec![link(RefKind::WikiBlock, "link#^index1", r(0, 10, 0, 26))]
    );
    assert_eq!(doc.references[0].infile.as_deref(), Some("index1"));
}

#[test]
fn wiki_link_parsin_with_display_text() {
    let doc = p("This is a [[link|but called different]] [[link 2|222]]\n[[link 3|333]]");
    assert_eq!(
        doc.references,
        vec![
            with_display(
                link(RefKind::WikiFile, "link", r(0, 10, 0, 39)),
                "but called different"
            ),
            with_display(link(RefKind::WikiFile, "link 2", r(0, 40, 0, 54)), "222"),
            with_display(link(RefKind::WikiFile, "link 3", r(1, 0, 1, 14)), "333"),
        ]
    );
}

#[test]
fn md_link_parsing() {
    let doc = p("Test text test text [link](path/to/link)");
    assert_eq!(
        doc.references,
        vec![with_display(
            link(RefKind::MdFile, "path/to/link", r(0, 20, 0, 40)),
            "link"
        )]
    );
    let doc = p("Test text test text [link](./path/to/link)");
    assert_eq!(
        doc.references,
        vec![with_display(
            link(RefKind::MdFile, "./path/to/link", r(0, 20, 0, 42)),
            "link"
        )]
    );
    let doc = p("Test text test text [link](./path/to/link.md)");
    assert_eq!(
        doc.references,
        vec![with_display(
            link(RefKind::MdFile, "./path/to/link", r(0, 20, 0, 45)),
            "link"
        )]
    );
}

#[test]
fn advanced_md_link_parsing() {
    let doc = p("Test text test text [link](<path to/link>)");
    assert_eq!(
        doc.references,
        vec![with_display(
            link(RefKind::MdFile, "path to/link", r(0, 20, 0, 42)),
            "link"
        )]
    );
    let doc = p("Test text test text [link](<path/to/link.md#heading>)");
    assert_eq!(
        doc.references,
        vec![with_display(
            link(RefKind::MdHeading, "path/to/link#heading", r(0, 20, 0, 53)),
            "link"
        )]
    );
}

#[test]
fn md_heading_link_parsing() {
    let doc = p("Test text test text [link](path/to/link#heading)");
    assert_eq!(
        doc.references,
        vec![with_display(
            link(RefKind::MdHeading, "path/to/link#heading", r(0, 20, 0, 48)),
            "link"
        )]
    );
    let doc = p("Test text test text [link](path/to/link.md#heading)");
    assert_eq!(
        doc.references,
        vec![with_display(
            link(RefKind::MdHeading, "path/to/link#heading", r(0, 20, 0, 51)),
            "link"
        )]
    );
}

#[test]
fn md_block_link_parsing() {
    let doc = p("Test text test text [link](path/to/link#^index1)");
    assert_eq!(
        doc.references,
        vec![with_display(
            link(RefKind::MdBlock, "path/to/link#^index1", r(0, 20, 0, 48)),
            "link"
        )]
    );
    let doc = p("Test text test text [link](path/to/link.md#^index1)");
    assert_eq!(
        doc.references,
        vec![with_display(
            link(RefKind::MdBlock, "path/to/link#^index1", r(0, 20, 0, 51)),
            "link"
        )]
    );
}

#[test]
fn md_link_with_trailing_parentheses_parsing() {
    // Issue #260: parentheses on a later line are not another link.
    let text = r#"
            Buggy cross [link](path/to/link#^index1):

            (this causes bug)
        "#;
    let doc = p(text);
    assert_eq!(
        doc.references,
        vec![with_display(
            link(RefKind::MdBlock, "path/to/link#^index1", r(1, 24, 1, 52)),
            "link"
        )]
    );
}

#[test]
fn footnote_link_parsing() {
    let doc = p("This is a footnote[^1]\n\n[^1]: This is not");
    assert_eq!(
        doc.references,
        vec![link(RefKind::Footnote, "^1", r(0, 18, 0, 22))]
    );
}

#[test]
fn multi_footnote_link_parsing() {
    let doc = p(
        "This is a footnote[^1][^2][^3]\n\n[^1]: This is not\n[^2]: This is not\n[^3]: This is not",
    );
    assert_eq!(
        doc.references,
        vec![
            link(RefKind::Footnote, "^1", r(0, 18, 0, 22)),
            link(RefKind::Footnote, "^2", r(0, 22, 0, 26)),
            link(RefKind::Footnote, "^3", r(0, 26, 0, 30)),
        ]
    );
}

#[test]
fn link_parsing_with_png() {
    // [[link.png]] is an attachment; [[link|display.png]] links to "link".
    let doc = p("This is a png [[link.png]] [[link|display.png]]");
    assert_eq!(
        doc.references,
        vec![with_display(
            link(RefKind::WikiFile, "link", r(0, 27, 0, 47)),
            "display.png"
        )]
    );
}

#[test]
fn wiki_link_with_dot_in_filename() {
    // #344 / #540: dots in names are kept.
    let doc = p("Link to [[Dr. Smith]] and [[file.name]] and [[v2.0 Release]]");
    assert_eq!(
        doc.references,
        vec![
            link(RefKind::WikiFile, "Dr. Smith", r(0, 8, 0, 21)),
            link(RefKind::WikiFile, "file.name", r(0, 26, 0, 39)),
            link(RefKind::WikiFile, "v2.0 Release", r(0, 44, 0, 60)),
        ]
    );
}

#[test]
fn wiki_link_with_dot_in_filename_and_heading() {
    let doc = p("Link to [[file.name#heading]]");
    assert_eq!(
        doc.references,
        vec![link(
            RefKind::WikiHeading,
            "file.name#heading",
            r(0, 8, 0, 29)
        )]
    );
}

#[test]
fn wiki_link_with_dot_in_filename_and_md_extension() {
    let doc = p("Link to [[file.name.md]]");
    assert_eq!(
        doc.references,
        vec![link(RefKind::WikiFile, "file.name", r(0, 8, 0, 24))]
    );
}

#[test]
fn md_link_with_dot_in_filename() {
    let doc = p("Link to [display](file.name)");
    assert_eq!(
        doc.references,
        vec![with_display(
            link(RefKind::MdFile, "file.name", r(0, 8, 0, 28)),
            "display"
        )]
    );
}

#[test]
fn md_link_with_dot_in_filename_and_heading() {
    let doc = p("Link to [display](file.name#heading)");
    assert_eq!(
        doc.references,
        vec![with_display(
            link(RefKind::MdHeading, "file.name#heading", r(0, 8, 0, 36)),
            "display"
        )]
    );
}

#[test]
fn md_link_with_dot_in_filename_and_md_extension() {
    let doc = p("Link to [display](file.name.md)");
    assert_eq!(
        doc.references,
        vec![with_display(
            link(RefKind::MdFile, "file.name", r(0, 8, 0, 31)),
            "display"
        )]
    );
}

#[test]
fn parsing_special_text() {
    let doc = p("’’’󰌶 is a [[link]] [[link 2]]\n[[link 3]]");
    assert_eq!(
        doc.references,
        vec![
            link(RefKind::WikiFile, "link", r(0, 10, 0, 18)),
            link(RefKind::WikiFile, "link 2", r(0, 19, 0, 29)),
            link(RefKind::WikiFile, "link 3", r(1, 0, 1, 10)),
        ]
    );
}

#[test]
fn parse_url_encoded_link() {
    let doc = p(" [f](file%20with%20spaces)");
    assert_eq!(
        doc.references,
        vec![with_display(
            link(RefKind::MdFile, "file with spaces", r(0, 1, 0, 26)),
            "f"
        )]
    );
}

#[test]
fn parse_weird_url_encoded_file_link() {
    let text = "[f](%D1%84%D0%B0%D0%B9%D0%BB%20with%20%C3%A9mojis%20%F0%9F%9A%80%20%26%20symbols%20%21%23%40%24%25%26%2A%28%29%2B%3D%7B%7D%7C%5C%22%5C%5C%3A%3B%3F)";
    let doc = p(text);
    let name = r##"файл with émojis 🚀 & symbols !#@$%&*()+={}|\"\\:;?"##;
    assert_eq!(
        doc.references,
        vec![Reference {
            kind: RefKind::MdFile,
            text: name.into(),
            file: name.into(),
            infile: None,
            display: Some("f".into()),
            range: r(0, 0, 0, 147),
            embed: false,
        }]
    );
}

// ---------------------------------------------------------------------------------------
// main: headings, block ids, tags, footnotes, link refs
// ---------------------------------------------------------------------------------------

#[test]
fn heading_parsing() {
    let text = "# This is a heading\n\nSome more text on the second line\n\nSome text under it\n\nsome mroe text\n\nmore text\n\n\n## This shoudl be a heading!";
    assert_eq!(
        p(text).headings,
        vec![
            Heading {
                text: "This is a heading".into(),
                level: 1,
                range: r(0, 0, 0, 19)
            },
            Heading {
                text: "This shoudl be a heading!".into(),
                level: 2,
                range: r(11, 0, 11, 28)
            },
        ]
    );
}

#[test]
fn heading_parsing_skips_frontmatter_comments() {
    let text = "---\ntitle: Some frontmatter\n# A comment\n---\n\n# The title\n\nA paragraph.\n\n## A Subheading\n\nAnother paragraph.";
    assert_eq!(
        p(text).headings,
        vec![
            Heading {
                text: "The title".into(),
                level: 1,
                range: r(5, 0, 5, 11)
            },
            Heading {
                text: "A Subheading".into(),
                level: 2,
                range: r(9, 0, 9, 15)
            },
        ]
    );
}

#[test]
fn indexed_block_parsing() {
    let text = r"# This is a heading

        Some more text on the second line fjasdkl fdkaslfjdaskl jfklas fjkldasj fkldsajfkld
        fasd fjkldasfjkldasfj kldasfj dklas
        afd asjklfdjasklfj dklasfjkdlasjfkldjasklfasd
        af djaskl
        f jdaskfjdklasfj kldsafjkldsa
        f jasdkfj dsaklfdsal ^12345

        Some text under it
        some mroe text
        more text";
    let doc = p(text);
    assert_eq!(doc.block_ids[0].index, "12345");
    assert_eq!(doc.block_ids[0].range, r(7, 29, 7, 35));
}

fn tag(name: &str, range: Range) -> crate::model::TagDef {
    crate::model::TagDef {
        name: name.into(),
        range,
    }
}

#[test]
fn test_comprehensive_tag_parsing() {
    let text = r##"# This is a heading

This is a #tag and another #tag/subtag

Chinese: #中文标签 #中文/子标签
Japanese: #テストtag #タグ/子タグ
Korean: #한국어 #한글/서브태그

Edge cases:
- Not a tag: word#notag [[link#not a tag]]
- Number start: #7invalid
- Special chars: #-/_/tag
- In quotes: "Text #引用中的标签 text"
- Complex: #MapOfContext/apworld

#正常标签
    "##;
    assert_eq!(
        p(text).tags,
        vec![
            tag("tag", r(2, 10, 2, 14)),
            tag("tag/subtag", r(2, 27, 2, 38)),
            tag("中文标签", r(4, 9, 4, 14)),
            tag("中文/子标签", r(4, 15, 4, 22)),
            tag("テストtag", r(5, 10, 5, 17)),
            tag("タグ/子タグ", r(5, 18, 5, 25)),
            tag("한국어", r(6, 8, 6, 12)),
            tag("한글/서브태그", r(6, 13, 6, 21)),
            tag("-/_/tag", r(11, 17, 11, 25)),
            tag("引用中的标签", r(12, 19, 12, 26)),
            tag("MapOfContext/apworld", r(13, 11, 13, 32)),
            tag("正常标签", r(15, 0, 15, 5)),
        ]
    );
}

#[test]
fn test_all_quote_types_in_tags() {
    let text = r##"
Chinese double quotes: #测试"引号"标签
English double quotes: #test"quotes"tag
English single quotes: #test'quotes'tag
Curly single quotes: #test'quotes'tag
Mixed quotes: #混合"quotes'测试'标签"
Plain tag: #plaintext
    "##;
    assert_eq!(
        p(text).tags,
        vec![
            tag("测试\"引号\"标签", r(1, 23, 1, 32)),
            tag("test\"quotes\"tag", r(2, 23, 2, 39)),
            tag("test'quotes'tag", r(3, 23, 3, 39)),
            tag("test'quotes'tag", r(4, 21, 4, 37)),
            tag("混合\"quotes'测试'标签\"", r(5, 14, 5, 31)),
            tag("plaintext", r(6, 11, 6, 21)),
        ]
    );
}

#[test]
fn tag_references_mirror_tags() {
    let doc = p("a #one and #two/sub");
    assert_eq!(
        doc.references,
        vec![
            link(RefKind::Tag, "#one", r(0, 2, 0, 6)),
            link(RefKind::Tag, "#two/sub", r(0, 11, 0, 19)),
        ]
    );
}

fn footnote(index: &str, text: &str, range: Range) -> crate::model::FootnoteDef {
    crate::model::FootnoteDef {
        index: index.into(),
        text: text.into(),
        range,
    }
}

#[test]
fn test_obsidian_footnote() {
    assert_eq!(
        p("[^1]: This is a footnote").footnotes,
        vec![footnote("^1", "This is a footnote", r(0, 0, 0, 24))]
    );
    let text = "# This is a heading\n\nReferenced[^1]\n\n[^1]: Footnote here\n\nContinued\n\n[^2]: Another footnote\n[^a]:Third footnot3\n";
    assert_eq!(
        p(text).footnotes,
        vec![
            footnote("^1", "Footnote here", r(4, 0, 4, 19)),
            footnote("^2", "Another footnote", r(8, 0, 8, 22)),
            footnote("^a", "Third footnot3", r(9, 0, 9, 19)),
        ]
    );
}

#[test]
fn parse_link_ref_def() {
    let doc = p("[ab]: ohreally");
    assert_eq!(
        doc.link_ref_defs,
        vec![crate::model::LinkRefDef {
            label: "ab".into(),
            url: "ohreally".into(),
            title: None,
            range: r(0, 0, 0, 14),
        }]
    );
}

#[test]
fn parse_link_ref() {
    let doc = p("This is a [link]j\n\n[link]: linktext");
    assert_eq!(
        doc.references,
        vec![link(RefKind::LinkRef, "link", r(0, 10, 0, 16))]
    );
}

#[test]
fn parse_full_reference_link_label() {
    // `[text][label]`: the label is the reference when the text is not a defined label.
    let doc =
        p("See [2-Category ref][2-category] and [one][]\n\n[2-category]: https://x\n[one]: y");
    assert_eq!(
        doc.references,
        vec![
            link(RefKind::LinkRef, "2-category", r(0, 20, 0, 32)),
            link(RefKind::LinkRef, "one", r(0, 37, 0, 42)),
        ]
    );
}

// ---------------------------------------------------------------------------------------
// main: parsing.rs (code blocks)
// ---------------------------------------------------------------------------------------

#[test]
fn test_code_block_parsing() {
    assert_eq!(
        p("```python\n# Comment\n\nx = 5\n```").code_ranges,
        vec![r(0, 0, 4, 3)]
    );
}

#[test]
fn test_code_block_parsing_later_in_file() {
    let text = "\n\n\n\n```python\n# Comment\n\nx = 5\n```\n\n\nfj aklfjd \n\n";
    assert_eq!(p(text).code_ranges, vec![r(4, 0, 8, 3)]);
}

#[test]
fn test_multiple_codeblocks() {
    let text = "\n\n\n\n```python\n# Comment\n\nx = 5\n```\n\n\n\n```python\n# Comment\n\nx = 5\n```\n\n\nfj aklfjd \n\n";
    assert_eq!(p(text).code_ranges, vec![r(4, 0, 8, 3), r(12, 0, 16, 3)]);
}

#[test]
fn test_multiple_codeblocks_odd() {
    let text = "\n\n\n\n```\n# Comment\n\nx = 5\n```\n\n\n\n``` python another\n# Comment\n\nx = 5\n```\n\n\nfj aklfjd \n\n";
    assert_eq!(p(text).code_ranges, vec![r(4, 0, 8, 3), r(12, 0, 16, 3)]);
}

#[test]
fn test_indented_fenced_codeblock_in_list_item() {
    let text = "1. List item\n\n   ```toml\n   [[not_a_wikilink]]\n   ```\n";
    let doc = p(text);
    assert_eq!(doc.code_ranges, vec![r(2, 3, 4, 6)]);
    assert!(doc.references.is_empty());
}

#[test]
fn test_short_code_block_parsing() {
    assert_eq!(
        p(" fjdlf jdlk  `test code block` jfkl dlk j").code_ranges,
        vec![r(0, 13, 0, 30)]
    );
}

#[test]
fn test_short_code_block_parsing_multiple() {
    assert_eq!(
        p(" fjdlf jdlk  `test code block` jfkl `dlk` j").code_ranges,
        vec![r(0, 13, 0, 30), r(0, 36, 0, 41)]
    );
}

#[test]
fn code_filtering_respects_options() {
    let text = "`[[a]] #t` [[b]]\n```\n[[c]] #u\n# not heading\n[^1]: no\nx ^blk\n```\n";
    let doc = p(text);
    assert_eq!(ref_texts(&doc), vec!["b"]);
    assert!(doc.tags.is_empty());
    assert!(doc.headings.is_empty());
    assert!(doc.footnotes.is_empty());
    assert!(doc.block_ids.is_empty());

    let refs = parse(
        text,
        "test",
        &ParseOptions {
            references_in_codeblocks: true,
            tags_in_codeblocks: false,
            ..Default::default()
        },
    );
    // Tag uses and tag targets both follow tags_in_codeblocks (main 5727a02b; tag uses used
    // to follow references_in_codeblocks).
    assert_eq!(ref_texts(&refs), vec!["a", "b", "c"]);
    assert!(refs.tags.is_empty());

    let tags = parse(
        text,
        "test",
        &ParseOptions {
            references_in_codeblocks: false,
            tags_in_codeblocks: true,
            ..Default::default()
        },
    );
    assert_eq!(ref_texts(&tags), vec!["b", "#t", "#u"]);
    assert_eq!(
        tags.tags
            .iter()
            .map(|t| t.name.as_str())
            .collect::<Vec<_>>(),
        vec!["t", "u"]
    );
    assert!(tags.headings.is_empty());
}

// ---------------------------------------------------------------------------------------
// main: metadata.rs + frontmatter tags
// ---------------------------------------------------------------------------------------

fn meta(text: &str) -> crate::model::Metadata {
    p(text).metadata.expect("metadata")
}

#[test]
fn test_aliases() {
    assert_eq!(
        meta("---\naliases: [\"alias1\", \"alias2\"]\n---").aliases,
        vec!["alias1", "alias2"]
    );
}

#[test]
fn test_alias_list() {
    assert_eq!(
        meta("---\naliases:\n    - alias1\n    - alias2\n---").aliases,
        vec!["alias1", "alias2"]
    );
}

#[test]
fn test_tags_single_string() {
    assert_eq!(meta("---\ntags: foo\n---").tags, vec!["foo"]);
}

#[test]
fn test_tags_comma_separated() {
    assert_eq!(
        meta("---\ntags: foo, bar, baz\n---").tags,
        vec!["foo", "bar", "baz"]
    );
}

#[test]
fn test_tags_inline_list() {
    assert_eq!(meta("---\ntags: [foo, bar]\n---").tags, vec!["foo", "bar"]);
}

#[test]
fn test_tags_block_list() {
    assert_eq!(
        meta("---\ntags:\n  - foo\n  - bar\n---").tags,
        vec!["foo", "bar"]
    );
}

#[test]
fn test_tag_singular_alias() {
    assert_eq!(meta("---\ntag: mytag\n---").tags, vec!["mytag"]);
}

#[test]
fn test_tags_empty_list() {
    assert!(meta("---\ntags: []\n---").tags.is_empty());
}

#[test]
fn test_tags_with_aliases() {
    let m = meta("---\naliases: [a1]\ntags: [t1, t2]\n---");
    assert_eq!(m.aliases, vec!["a1"]);
    assert_eq!(m.tags, vec!["t1", "t2"]);
}

#[test]
fn test_no_tags_field() {
    assert!(meta("---\naliases: [a1]\n---").tags.is_empty());
}

#[test]
fn test_tags_null_value() {
    let m = meta("---\ntags:\naliases: [a1]\n---");
    assert!(m.tags.is_empty());
    assert_eq!(m.aliases, vec!["a1"]);
}

#[test]
fn test_tags_explicit_null() {
    let m = meta("---\ntags: ~\naliases: [a1]\n---");
    assert!(m.tags.is_empty());
    assert_eq!(m.aliases, vec!["a1"]);
}

#[test]
fn invalid_yaml_has_no_metadata() {
    assert_eq!(p("---\naliases: [unclosed\n---\n").metadata, None);
    assert_eq!(p("no frontmatter").metadata, None);
}

fn fm_tags(doc: &ParsedDoc) -> Vec<crate::model::TagDef> {
    // Frontmatter tags come after body tags; body tags have ranges after the frontmatter.
    doc.tags
        .iter()
        .filter(|t| {
            t.range.start.line > 0
                && doc
                    .line(t.range.start.line as usize)
                    .is_some_and(|l| !l.contains('#'))
        })
        .cloned()
        .collect()
}

#[test]
fn test_frontmatter_tags_block_list() {
    let doc = p("---\ntags:\n  - foo\n  - bar\n---\n\nSome content here");
    assert_eq!(
        doc.tags,
        vec![tag("foo", r(2, 4, 2, 7)), tag("bar", r(3, 4, 3, 7))]
    );
    assert_eq!(
        doc.references,
        vec![
            link(RefKind::Tag, "#foo", r(2, 4, 2, 7)),
            link(RefKind::Tag, "#bar", r(3, 4, 3, 7)),
        ]
    );
}

#[test]
fn test_frontmatter_tags_inline_list() {
    let doc = p("---\ntags: [foo, bar]\n---\n\nSome content");
    assert_eq!(
        doc.tags,
        vec![tag("foo", r(1, 7, 1, 10)), tag("bar", r(1, 12, 1, 15))]
    );
}

#[test]
fn test_frontmatter_tags_single_string() {
    let doc = p("---\ntags: mytag\n---\n\nSome content");
    assert_eq!(doc.tags, vec![tag("mytag", r(1, 6, 1, 11))]);
}

#[test]
fn test_frontmatter_tags_not_duplicated_with_body_tags() {
    let doc = p("---\ntags: [foo]\n---\n\nSome #bar content");
    // Body tags first, then frontmatter tags.
    assert_eq!(
        doc.tags,
        vec![tag("bar", r(4, 5, 4, 9)), tag("foo", r(1, 7, 1, 10))]
    );
    assert_eq!(ref_texts(&doc), vec!["#bar", "#foo"]);
    assert_eq!(fm_tags(&doc).len(), 1);
}

#[test]
fn test_frontmatter_tag_named_tag() {
    let doc = p("---\ntags:\n  - tag\n  - foo\n---\n\nSome content");
    assert_eq!(
        doc.tags,
        vec![tag("tag", r(2, 4, 2, 7)), tag("foo", r(3, 4, 3, 7))]
    );
}

#[test]
fn test_frontmatter_no_tags() {
    let doc = p("---\naliases: [a1]\n---\n\nSome content");
    assert!(doc.tags.is_empty());
    assert_eq!(doc.metadata.unwrap().aliases, vec!["a1"]);
}

// ---------------------------------------------------------------------------------------
// No line cap (#480/#490; replaces main's 10k-cap tests)
// ---------------------------------------------------------------------------------------

#[test]
fn no_line_cap() {
    let text = format!(
        "{}[[inside]]\n[[past ten thousand]]\n# Late heading\n",
        "plain line\n".repeat(9_999)
    );
    let doc = p(&text);
    assert_eq!(ref_texts(&doc), vec!["inside", "past ten thousand"]);
    assert_eq!(doc.references[1].range, r(10_000, 0, 10_000, 21));
    assert_eq!(heading_pairs(&doc), vec![(1, "Late heading".to_string())]);
    assert_eq!(&*doc.text, text.as_str());
}

// ---------------------------------------------------------------------------------------
// #487 ATX headings
// ---------------------------------------------------------------------------------------

#[test]
fn seven_or_more_hashes_are_not_headings() {
    let doc = p("####### Seven hashes\n# Real heading\n######## Eight hashes\n## Also real\n");
    assert_eq!(
        heading_pairs(&doc),
        vec![(1, "Real heading".into()), (2, "Also real".into())]
    );
}

#[test]
fn headings_inside_blockquotes_and_list_items() {
    let text = "> # Quoted\n> [!note]\n> ## In callout\n> > ### Nested quote\n- # In list\n    * ## Nested list\n1. # Ordered\n>####### Seven in quote\n- ####### Seven in list\n    ## Indented code\ntext # Midline\n";
    assert_eq!(
        heading_pairs(&p(text)),
        vec![
            (1, "Quoted".into()),
            (2, "In callout".into()),
            (3, "Nested quote".into()),
            (1, "In list".into()),
            (2, "Nested list".into()),
            (1, "Ordered".into()),
            // main's #620 counts indented lines (list continuations) as headings too.
            (2, "Indented code".into()),
        ]
    );
    // The range starts at the `#` run so heading rename keeps the prefix.
    assert_eq!(p("> ## Quoted\n").headings[0].range, r(0, 2, 0, 11));
}

#[test]
fn midline_hash_is_not_a_heading() {
    let doc = p("a # b\nsome text ## not\n#nospace\n");
    assert!(doc.headings.is_empty());
}

#[test]
fn heading_range_excludes_trailing_whitespace_and_keeps_closing_hashes() {
    let doc = p("  ## Title #  \r\nnext");
    assert_eq!(
        doc.headings,
        vec![Heading {
            text: "Title #".into(),
            level: 2,
            range: r(0, 2, 0, 12)
        }]
    );
}

// ---------------------------------------------------------------------------------------
// #471 fenced code state machine
// ---------------------------------------------------------------------------------------

fn refs_and_tags(text: &str) -> (Vec<String>, Vec<String>) {
    let doc = p(text);
    (
        ref_texts(&doc),
        doc.tags.iter().map(|t| t.name.clone()).collect(),
    )
}

#[track_caller]
fn assert_fence_hides(text: &str, visible: &[&str]) {
    let (refs, tags) = refs_and_tags(text);
    assert!(
        !refs.iter().chain(tags.iter()).any(|r| r.contains("hidden")),
        "in-fence content was indexed: refs={refs:?} tags={tags:?}\n{text}"
    );
    for expected in visible {
        assert!(
            refs.iter().any(|r| r == expected),
            "expected {expected:?} to be indexed: refs={refs:?}\n{text}"
        );
    }
}

#[test]
fn indented_fenced_codeblock_in_list_is_not_a_wikilink() {
    let text = "# Title\n\n1. List item\n\n   ```toml\n   [[not_actually_a_wikilink_but_gives_unresolved_reference]]\n   ```\n\n2. Another list item\n";
    assert!(p(text).references.is_empty());
}

#[test]
fn unindented_fenced_codeblock_is_not_a_wikilink() {
    let text = "# Title\n\n1. List item\n\n```toml\n[[still_not_actually_a_wikilink]]\n```\n\n2. Another list item\n";
    assert!(p(text).references.is_empty());
}

#[test]
fn list_item_fence_hides_links_and_tags() {
    assert_fence_hides(
        "- item [[before]]\n  ```python\n  x = \"[[hidden]]\"  # not a #hiddentag\n  [md](hidden.md)\n  ```\n- next [[after]] #realtag\n",
        &["before", "after", "#realtag"],
    );
}

#[test]
fn ordered_list_item_fence_hides_links() {
    assert_fence_hides(
        "1. one\n   ```\n   [[hidden]] #hidden\n   ```\n2. two [[after]]\n10) ten\n    ```\n    [[hidden2]]\n    ```\n",
        &["after"],
    );
}

#[test]
fn nested_list_item_fence_hides_links() {
    assert_fence_hides(
        "- outer\n  - inner [[before]]\n    ```js\n    // [[hidden]] #hidden\n    ```\n  - sibling [[after]]\n",
        &["before", "after"],
    );
}

#[test]
fn fence_on_list_marker_line_hides_links() {
    assert_fence_hides("- ```\n  [[hidden]]\n  ```\n- [[after]]\n", &["after"]);
}

#[test]
fn tilde_fences_hide_links() {
    assert_fence_hides(
        "~~~\n[[hidden]]\n~~~\n\n- item\n  ~~~~ sh\n  echo #hidden [[hidden2]]\n  ~~~~\n[[after]]\n",
        &["after"],
    );
}

#[test]
fn long_backtick_fence_is_not_closed_by_shorter_fence() {
    assert_fence_hides(
        "- item\n  ````md\n  ```\n  [[hidden]]\n  ```\n  [[hidden2]] #hidden\n  ````\n[[after]]\n",
        &["after"],
    );
}

#[test]
fn tilde_fence_is_not_closed_by_backticks() {
    assert_fence_hides("~~~\n```\n[[hidden]]\n~~~\n[[after]]\n", &["after"]);
}

#[test]
fn fence_closed_at_different_indent() {
    assert_fence_hides(
        "- item\n  ```\n  [[hidden]]\n```\n[[after]]\n\n```\n[[hidden2]]\n    ```\n[[after2]]\n",
        &["after", "after2"],
    );
}

#[test]
fn closer_must_be_bare_fence() {
    assert_fence_hides("```\n```python\n[[hidden]]\n```\n[[after]]\n", &["after"]);
}

#[test]
fn unclosed_top_level_fence_runs_to_end_of_file() {
    assert_fence_hides(
        "[[before]]\n```\n[[hidden]]\n\n#hidden [[hidden2]]\n",
        &["before"],
    );
    let doc = p("[[before]]\n```\n[[hidden]]\n\n#hidden [[hidden2]]\n");
    assert_eq!(doc.code_ranges, vec![r(1, 0, 4, 19)]);
}

#[test]
fn unclosed_list_item_fence_ends_with_the_list_item() {
    assert_fence_hides(
        "- item\n  ```\n  [[hidden]]\n\n  #hidden\nOutside the list [[after]] #realtag\n",
        &["after", "#realtag"],
    );
}

#[test]
fn blockquote_fence_hides_links() {
    assert_fence_hides(
        "> quote [[before]]\n> ```\n> [[hidden]] #hidden\n> ```\n> after fence [[after]]\n\n> - quoted list\n>   ~~~\n>   [[hidden2]]\n>   ~~~\n",
        &["before", "after"],
    );
}

#[test]
fn unclosed_blockquote_fence_ends_with_the_blockquote() {
    assert_fence_hides("> ```\n> [[hidden]]\n\n[[after]]\n", &["after"]);
}

#[test]
fn inline_triple_backticks_are_not_a_fence() {
    assert_fence_hides(
        "```inline [[hidden]]``` [[after]]\n[[after2]]\n",
        &["after", "after2"],
    );
}

#[test]
fn links_adjacent_to_fences_are_indexed() {
    assert_fence_hides(
        "[[above]]\n```\n[[hidden]]\n```\n[[below]] #below\n- item [[item]]\n  ```\n  [[hidden2]]\n  ```\n  [[continuation]]\n",
        &["above", "below", "#below", "item", "continuation"],
    );
}

#[test]
fn crlf_fences_hide_links() {
    assert_fence_hides(
        "- item\r\n  ```\r\n  [[hidden]]\r\n  ```\r\n[[after]]\r\n",
        &["after"],
    );
}

#[test]
fn headings_in_fences_are_not_headings() {
    let doc = p("# Real\n```\n# Fake\n```\n- ~~~\n  ## Fake 2\n  ~~~\n## Real 2\n");
    assert_eq!(
        heading_pairs(&doc),
        vec![(1, "Real".into()), (2, "Real 2".into())]
    );
}

// ---------------------------------------------------------------------------------------
// #535 link reference definitions
// ---------------------------------------------------------------------------------------

fn defs(text: &str) -> Vec<(String, String, Option<String>)> {
    p(text)
        .link_ref_defs
        .into_iter()
        .map(|d| (d.label, d.url, d.title))
        .collect()
}

fn def(label: &str, url: &str, title: Option<&str>) -> (String, String, Option<String>) {
    (label.into(), url.into(), title.map(Into::into))
}

#[test]
fn lrd_single_line() {
    assert_eq!(
        defs("[foo]: /url \"title\"\n[bar]: https://example.com"),
        vec![
            def("foo", "/url", Some("title")),
            def("bar", "https://example.com", None)
        ]
    );
}

#[test]
fn lrd_destination_on_next_line() {
    let doc = p("See [ref].\n\n[ref]:\n  https://example.com/long\n");
    assert_eq!(doc.link_ref_defs.len(), 1);
    assert_eq!(doc.link_ref_defs[0].url, "https://example.com/long");
    assert_eq!(doc.link_ref_defs[0].range, r(2, 0, 3, 26));
}

#[test]
fn lrd_destination_and_title_on_own_lines() {
    assert_eq!(
        defs("[label]:\n  https://example.com/long/url\n  \"Optional title\"\n"),
        vec![def(
            "label",
            "https://example.com/long/url",
            Some("Optional title")
        )]
    );
}

#[test]
fn lrd_title_on_next_line_all_delimiters() {
    assert_eq!(
        defs("[a]: /a\n  'single'\n[b]: /b\n\"double\"\n[c]: /c\n   (paren)"),
        vec![
            def("a", "/a", Some("single")),
            def("b", "/b", Some("double")),
            def("c", "/c", Some("paren")),
        ]
    );
}

#[test]
fn lrd_multi_line_title() {
    assert_eq!(
        defs("[a]: /url '\ntitle\nline2\n'"),
        vec![def("a", "/url", Some("\ntitle\nline2\n"))]
    );
}

#[test]
fn lrd_invalid_title_on_next_line_keeps_definition() {
    let doc = p("[foo]: /url\n\"title\" ok\n");
    assert_eq!(doc.link_ref_defs.len(), 1);
    assert_eq!(doc.link_ref_defs[0].title, None);
    assert_eq!(doc.link_ref_defs[0].range, r(0, 0, 0, 11));
}

#[test]
fn lrd_invalid_title_on_same_line_is_not_a_definition() {
    assert!(defs("[foo]: /url \"title\" ok").is_empty());
    assert!(defs("[foo]: <bar>(baz)").is_empty());
}

#[test]
fn lrd_angle_destinations() {
    assert_eq!(
        defs("[a]: <my url>\n[b]:\n  <https://x.y/z> \"t\"\n[c]: <>"),
        vec![
            def("a", "my url", None),
            def("b", "https://x.y/z", Some("t")),
            def("c", "", None)
        ]
    );
    assert!(defs("[a]: <bad\nurl>").is_empty());
}

#[test]
fn lrd_wrapped_label() {
    assert_eq!(
        defs("[Foo\n  bar]: /url"),
        vec![def("Foo bar", "/url", None)]
    );
}

#[test]
fn lrd_blank_line_breaks_definition() {
    assert!(defs("[foo]:\n\n/url").is_empty());
    assert!(defs("[foo\n\nbar]: /url").is_empty());
    assert_eq!(
        defs("[foo]: /url\n\n\"title\""),
        vec![def("foo", "/url", None)]
    );
}

#[test]
fn lrd_inside_code_fence_ignored() {
    let text = "```\n[a]:\n  /in-fence\n```\n~~~~\n[b]: /x\n~~~~\n[c]:\n  /out";
    assert_eq!(defs(text), vec![def("c", "/out", None)]);
}

#[test]
fn lrd_fence_does_not_become_destination() {
    assert!(defs("[a]:\n```\ncode\n```").is_empty());
}

#[test]
fn lrd_indentation_limit() {
    assert_eq!(defs("   [a]: /a"), vec![def("a", "/a", None)]);
    assert!(defs("    [a]: /a").is_empty());
}

#[test]
fn lrd_footnotes_and_non_definitions_ignored() {
    assert!(defs("[^1]: a footnote").is_empty());
    assert!(defs("[]: /url").is_empty());
    assert!(defs("[ ]: /url").is_empty());
    assert!(defs("[a]:").is_empty());
    assert!(defs("[a] : /url").is_empty());
}

#[test]
fn lrd_escapes_and_parens() {
    assert_eq!(
        defs("[a\\]b]: /url(with(parens))\n[c]: /x\\)y\n[d]: /x\\ y"),
        vec![
            def("a\\]b", "/url(with(parens))", None),
            def("c", "/x\\)y", None)
        ]
    );
}

#[test]
fn lrd_crlf_line_endings() {
    assert_eq!(
        defs("[a]:\r\n  /url\r\n  'title'\r\n"),
        vec![def("a", "/url", Some("title"))]
    );
}

#[test]
fn lrd_normalize() {
    assert_eq!(normalize_label("  Foo \n\t BAR "), "foo bar");
}

#[test]
fn wrapped_link_ref_defs_resolve() {
    let text = "See [Foo  Bar] and [ref], not [other].\n\n[ref]:\n  https://example.com/long\n  \"Title\"\n\n[foo\n bar]: /x\n";
    let doc = p(text);
    let d = &doc.link_ref_defs;
    assert_eq!(d.len(), 2);
    assert_eq!(d[0].label, "ref");
    assert_eq!(d[0].url, "https://example.com/long");
    assert_eq!(d[0].title.as_deref(), Some("Title"));
    assert_eq!(d[0].range, r(2, 0, 4, 9));
    assert_eq!(d[1].label, "foo bar");
    assert_eq!(d[1].range.start, Position::new(6, 0));
    // `[other]` has no definition; the definitions' own labels are not references.
    assert_eq!(
        refs_of(&doc, RefKind::LinkRef)
            .iter()
            .map(|r| r.text.as_str())
            .collect::<Vec<_>>(),
        vec!["Foo Bar", "ref"]
    );
}

#[test]
fn link_ref_def_in_code_fence_ignored() {
    let doc = p("See [ref].\n\n```\n[ref]:\n  https://example.com\n```\n");
    assert!(doc.link_ref_defs.is_empty());
    assert!(refs_of(&doc, RefKind::LinkRef).is_empty());
}

#[test]
fn shortcut_refs_need_a_definition() {
    assert!(refs_of(&p("a [thing] b"), RefKind::LinkRef).is_empty());
    let doc = p("a [Thing] b\n\n[thing]: /x");
    assert_eq!(
        refs_of(&doc, RefKind::LinkRef),
        vec![link(RefKind::LinkRef, "Thing", r(0, 2, 0, 9))]
    );
}

// ---------------------------------------------------------------------------------------
// #540 dotted names
// ---------------------------------------------------------------------------------------

#[test]
fn dotted_wiki_links_parse_with_full_name() {
    let doc = p("[[v1.2 notes]] [[2026.12.15]] [[a.b.z]] [[v1.2 notes.md]] [[image.png]]");
    assert_eq!(
        ref_texts(&doc),
        vec!["v1.2 notes", "2026.12.15", "a.b.z", "v1.2 notes"]
    );
}

#[test]
fn dotted_note_names_are_not_attachments() {
    assert!(has_non_markdown_extension("image.png"));
    assert!(has_non_markdown_extension("folder/scan.PDF"));
    assert!(!has_non_markdown_extension("v1.2 notes"));
    assert!(!has_non_markdown_extension("2026.12.15"));
    assert!(!has_non_markdown_extension("a.b.z"));
    assert!(!has_non_markdown_extension("file.md"));
}

// ---------------------------------------------------------------------------------------
// Other conventions
// ---------------------------------------------------------------------------------------

#[test]
fn empty_file_part_uses_file_stem() {
    let doc = parse("[[#Heading]] [x](#^blk)", "note", &ParseOptions::default());
    assert_eq!(ref_texts(&doc), vec!["note#Heading", "note#^blk"]);
    assert_eq!(doc.references[0].file, "note");
    assert_eq!(doc.references[1].infile.as_deref(), Some("blk"));
}

#[test]
fn urls_and_data_are_not_links() {
    let doc = p("[a](http://x.com) [b](https://x.com/a#b) [c](data:abc) [d](real)");
    assert_eq!(ref_texts(&doc), vec!["real"]);
}

#[test]
fn md_ending_keeps_attachment_like_names() {
    assert_eq!(ref_texts(&p("[[image.png.md]]")), vec!["image.png"]);
}

#[test]
fn embeds_are_flagged() {
    let doc = p("![[pic note]] [[plain]] ![x](other)");
    assert_eq!(
        doc.references.iter().map(|r| r.embed).collect::<Vec<_>>(),
        vec![true, false, true]
    );
}

#[test]
fn reference_order_matches_main() {
    let text = "---\ntags: [fm]\n---\n[x][^1] #tag [m](md) [[wiki]]\n\n[x]: /u\n[^1]: note\n";
    let doc = p(text);
    let kinds: Vec<_> = doc.references.iter().map(|r| r.kind).collect();
    assert_eq!(
        kinds,
        vec![
            RefKind::WikiFile,
            RefKind::MdFile,
            RefKind::Tag,
            RefKind::Footnote,
            RefKind::LinkRef,
            RefKind::Tag
        ]
    );
    assert_eq!(doc.footnotes.len(), 1);
}

#[test]
fn block_id_and_footnote_ranges() {
    let doc = p("Some text ^abc-1\r\n[^n]: body\r\n");
    assert_eq!(doc.block_ids[0].index, "abc");
    assert_eq!(doc.block_ids[0].range, r(0, 10, 0, 14));
    assert_eq!(doc.footnotes, vec![footnote("^n", "body", r(1, 0, 1, 10))]);
}

#[test]
fn heading_slug() {
    assert_eq!(heading_to_slug("a b c"), "a-b-c");
}

// ---------------------------------------------------------------------------------------
// Robustness and performance
// ---------------------------------------------------------------------------------------

struct Lcg(u64);
impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.0 >> 33
    }
}

#[test]
fn never_panics_on_garbage() {
    const PIECES: &[&str] = &[
        "[", "]", "[[", "]]", "(", ")", "<", ">", "#", "##", "^", "|", "!", "`", "```", "~~~",
        "\n", "\r\n", " ", "   ", "\t", "-", "* ", "1. ", "> ", ":", "\"", "'", "\\", "%", "%2",
        "%F0", ".md", ".png", "a", "z9", "é", "中文", "🚀", "󰌶", "’", "---\n", "tags: ", "[^",
        "]:", "http://", "\u{0}", "\u{3000}",
    ];
    let mut rng = Lcg(0x5eed);
    for _ in 0..3000 {
        let n = (rng.next() % 60) as usize;
        let mut s = String::new();
        if rng.next() % 4 == 0 {
            s.push_str("---\n");
        }
        for _ in 0..n {
            s.push_str(PIECES[(rng.next() as usize) % PIECES.len()]);
        }
        let opts = ParseOptions {
            references_in_codeblocks: rng.next() % 2 == 0,
            tags_in_codeblocks: rng.next() % 2 == 0,
            ..Default::default()
        };
        let doc = parse(&s, "stem", &opts);
        // Every range must be convertible back into the text.
        let check = |range: &Range| {
            let a = doc.lines.offset(&s, range.start).expect("start in text");
            let b = doc.lines.offset(&s, range.end).expect("end in text");
            assert!(a <= b, "inverted range {range:?} in {s:?}");
        };
        doc.references.iter().for_each(|r| check(&r.range));
        doc.headings.iter().for_each(|h| check(&h.range));
        doc.tags.iter().for_each(|t| check(&t.range));
        doc.code_ranges.iter().for_each(check);
        doc.link_ref_defs.iter().for_each(|d| check(&d.range));
    }
    // Random bytes that happen to be valid UTF-8.
    for _ in 0..2000 {
        let n = (rng.next() % 200) as usize;
        let bytes: Vec<u8> = (0..n).map(|_| (rng.next() % 256) as u8).collect();
        let s = String::from_utf8_lossy(&bytes);
        let _ = parse(&s, "", &ParseOptions::default());
    }
}

fn big_note(lines: usize) -> String {
    let mut s = String::from("---\naliases: [big]\ntags: [perf, test]\n---\n");
    for i in 0..lines {
        match i % 10 {
            0 => s.push_str(&format!("## Heading {i}\n")),
            1 => s.push_str(&format!(
                "Text with [[Note {i}]] and [[Other#Section {i}]] and [md](path/n{i}.md) #tag{i} [^{i}]\n"
            )),
            2 => s.push_str("```rust\n"),
            3 => s.push_str("let x = \"[[in code]]\"; // #notatag\n"),
            4 => s.push_str("```\n"),
            5 => s.push_str(&format!("- item `code [[x]]` with ![[embed {i}]] ^blk{i}\n")),
            6 => s.push_str(&format!("[^{}]: footnote text\n", i - 5)),
            7 => s.push_str(&format!("> quote [ref{}] and ’’ unicode 中文 [[链接 {i}]]\n", i % 7)),
            8 => s.push_str(&format!("[ref{}]: https://example.com/{i}\n", i % 7)),
            _ => s.push_str("plain prose line without anything special in it at all.\n"),
        }
    }
    s
}

#[test]
fn ten_k_line_note_timing() {
    let text = big_note(10_000);
    // First call compiles the regexes; report the best steady-state run.
    let mut doc = parse(&text, "big", &ParseOptions::default());
    let mut elapsed = std::time::Duration::MAX;
    for _ in 0..20 {
        let start = std::time::Instant::now();
        doc = parse(&text, "big", &ParseOptions::default());
        elapsed = elapsed.min(start.elapsed());
    }
    eprintln!(
        "parsed {} lines / {} bytes: {} refs, {} headings in {:?}",
        doc.len_lines(),
        text.len(),
        doc.references.len(),
        doc.headings.len(),
        elapsed
    );
    assert_eq!(doc.headings.len(), 1000);
    assert!(!ref_texts(&doc).iter().any(|t| t == "in code" || t == "x"));
}

fn random_doc(rng: &mut Lcg, pieces: &[&str], n: usize) -> String {
    (0..n)
        .map(|_| pieces[(rng.next() as usize) % pieces.len()])
        .collect()
}

#[test]
fn hand_written_matchers_equal_main_regexes() {
    const PIECES: &[&str] = &[
        "[", "]", "[[", "]]", "|", "#", "#^", "^", ".md", ".m", ".", "a", "b c", "\n", " ", " ^",
        "x_1", "é", "中", "\r", "md", "-", "[^", "]:", ":", "(", "\t", "^1",
    ];
    let mut rng = Lcg(42);
    for _ in 0..20_000 {
        let n = (rng.next() % 24) as usize;
        let s = random_doc(&mut rng, PIECES, n);
        let mut hand = Vec::new();
        let mut i = 0;
        while let Some(off) = s[i..].find("[[") {
            let st = i + off;
            match super::inline::wiki_at(&s, st) {
                Some(m) => {
                    hand.push((st, m.end, m.filepath, m.has_md_ending, m.infile, m.display));
                    i = m.end;
                }
                None => i = st + 1,
            }
        }
        let re: Vec<_> = super::inline::WIKI_LINK_RE
            .captures_iter(&s)
            .map(|c| {
                let full = c.get(0).unwrap();
                (
                    full.start(),
                    full.end(),
                    c.name("filepath").map(|m| m.as_str()),
                    c.name("ending").is_some(),
                    c.name("infileref").map(|m| m.as_str()),
                    c.name("display").map(|m| m.as_str()),
                )
            })
            .collect();
        assert_eq!(hand, re, "wikilinks differ for {s:?}");

        let hand_ids = super::inline::block_ids(&s);
        let re_ids: Vec<_> = super::inline::BLOCK_ID_RE
            .captures_iter(&s)
            .map(|c| {
                (
                    c.get(1).unwrap().range(),
                    c.name("index").unwrap().as_str().to_string(),
                )
            })
            .collect();
        assert_eq!(hand_ids, re_ids, "block ids differ for {s:?}");

        let hand_fn: Vec<_> = super::inline::footnote_ref_matches(&s)
            .into_iter()
            .map(|m| (m.full, m.bracket_before, m.colon_after))
            .collect();
        let re_fn: Vec<_> = super::inline::FOOTNOTE_REF_RE
            .captures_iter(&s)
            .map(|c| {
                (
                    c.name("full").unwrap().range(),
                    c.name("start").unwrap().as_str() == "[",
                    c.name("end").unwrap().as_str() == ":",
                )
            })
            .collect();
        assert_eq!(hand_fn, re_fn, "footnote refs differ for {s:?}");

        let hand_lr = super::inline::link_ref_matches(&s);
        let re_lr: Vec<_> = super::inline::LINK_REF_RE
            .captures_iter(&s)
            .map(|c| c.name("full").unwrap().range())
            .collect();
        assert_eq!(hand_lr, re_lr, "link refs differ for {s:?}");
    }
}

#[test]
fn hand_written_heading_matches_issue_487_regex() {
    const PIECES: &[&str] = &[
        " ",
        "  ",
        "\t",
        ">",
        "> ",
        "-",
        "*",
        "+",
        "1",
        "1234567890",
        ".",
        ")",
        "#",
        "##",
        "####",
        "a",
        "x y",
        "é",
    ];
    let mut rng = Lcg(7);
    for _ in 0..50_000 {
        let n = (rng.next() % 12) as usize;
        let line = random_doc(&mut rng, PIECES, n);
        let hand = super::block::heading_parts(&line);
        let re = super::block::HEADING_RE.captures(&line).map(|c| {
            let st = c.name("starter").unwrap();
            (st.start(), st.len() as u8, c.name("text").unwrap().start())
        });
        assert_eq!(hand, re, "heading differs for {line:?}");
    }
}

#[test]
fn wikilink_brackets_in_two_code_spans_are_not_a_link() {
    // #269
    let doc = p("Do not use `[[` and `]]` here. Real: [[Sourdough]].\n");
    assert_eq!(ref_texts(&doc), vec!["Sourdough".to_string()]);
}

#[test]
fn md_links_with_uri_schemes_are_not_references() {
    // #413
    let doc = p("[call](tel:+12345678901) [mail](mailto:a@example.org) [n](Re: notes) [x](C:/a)\n");
    assert_eq!(
        ref_texts(&doc),
        vec!["Re: notes".to_string(), "C:/a".to_string()]
    );
}

#[test]
fn parallel_parse_equals_serial_parse() {
    const PIECES: &[&str] = &[
        "[[",
        "]]",
        "[",
        "]",
        "(",
        ")",
        "](",
        "|",
        "#",
        "#^",
        " ^",
        "^",
        ".md",
        "a",
        "b c",
        "\n",
        "\n",
        "\n",
        " ",
        "x_1",
        "é",
        "中",
        "\r",
        "-",
        "[^",
        "]:",
        ":",
        "`",
        "```\n",
        "# ",
        "## H ",
        "#tag",
        " #t/x",
        "[[Note]]",
        "[[N#H|d]]",
        "[l](L%20n.md#h)",
        "[^1]",
        "[lab]: /u\n",
        "[lab]",
        "---\n",
        "> ",
        "- ",
        "\t",
        "~~~\n",
    ];
    let mut rng = Lcg(99);
    for round in 0..40 {
        let n = if round % 4 == 0 {
            120_000
        } else {
            (rng.next() % 3000) as usize
        };
        let mut text = random_doc(&mut rng, PIECES, n);
        if round % 8 == 1 {
            text = format!("{}{text}", big_note(3_000));
        }
        for opts in [
            ParseOptions::default(),
            ParseOptions {
                references_in_codeblocks: true,
                tags_in_codeblocks: true,
                ..Default::default()
            },
            ParseOptions {
                max_indexed_lines: 40,
                ..Default::default()
            },
        ] {
            let serial = super::parse_impl(text.as_str().into(), "stem", &opts, false);
            let parallel = super::parse_impl(text.as_str().into(), "stem", &opts, true);
            assert!(serial == parallel, "parallel parse differs (round {round})");
            assert_eq!(serial, parse(&text, "stem", &opts));
        }
    }
}

#[test]
fn max_indexed_lines_parses_only_the_first_lines() {
    let text = format!(
        "{}[[inside cap]] #in\n[[outside cap]] #out\n# Late\n",
        "plain line\n".repeat(99)
    );
    let opts = ParseOptions {
        max_indexed_lines: 100,
        ..Default::default()
    };
    let doc = parse(&text, "long", &opts);
    assert_eq!(ref_texts(&doc), vec!["inside cap", "#in"]);
    assert!(doc.headings.is_empty());
    // The whole text stays available (previews, line access).
    assert_eq!(&*doc.text, text.as_str());
    assert_eq!(doc.len_lines(), 103);
    assert_eq!(doc.references[0].range.start.line, 99);
    // 0 = every line.
    let all = parse(&text, "long", &ParseOptions::default());
    assert_eq!(all.references.len(), 4);
    assert_eq!(all.headings.len(), 1);
}

// ---------------------------------------------------------------------------------------
// main #633 link parsing fixes (#289, #292, #418, #591)
// ---------------------------------------------------------------------------------------

#[test]
fn empty_md_link_does_not_swallow_following_paren() {
    // #289: `[]()` is a complete link to the note itself; a later `)` is not part of it.
    let doc =
        p("An empty link: []()\nand a closing paren on the next line)\n\nInside ([]()) too.\n");
    assert_eq!(
        doc.references,
        vec![
            link(RefKind::MdFile, "test", r(0, 15, 0, 19)),
            link(RefKind::MdFile, "test", r(3, 8, 3, 12)),
        ]
        .into_iter()
        .map(|l| with_display(l, ""))
        .collect::<Vec<_>>()
    );
}

#[test]
fn bare_md_link_destination_allows_balanced_parens_only() {
    let doc = p("[a](foo(bar)) [b](x#h (1)) [c](unbalanced(paren)\n");
    assert_eq!(ref_texts(&doc), vec!["foo(bar)", "x#h (1)"]);
}

#[test]
fn md_link_destination_does_not_span_lines() {
    assert_eq!(
        ref_texts(&p("[a](first\nsecond)\n[b](<first\nsecond>)\n")),
        Vec::<String>::new()
    );
}

#[test]
fn angle_md_link_destination_allows_spaces_and_parens() {
    // #591: `[golang](<#original (golang)>)` targets the heading `original (golang)`.
    let doc = p("[golang](<#original (golang)>) [n](<my note.md#Sec (2)>) [m](<other note>)\n");
    assert_eq!(
        doc.references,
        vec![
            with_display(
                link(RefKind::MdHeading, "test#original (golang)", r(0, 0, 0, 30)),
                "golang"
            ),
            with_display(
                link(RefKind::MdHeading, "my note#Sec (2)", r(0, 31, 0, 56)),
                "n"
            ),
            with_display(link(RefKind::MdFile, "other note", r(0, 57, 0, 74)), "m"),
        ]
    );
}

#[test]
fn dotted_names_with_code_extensions_are_notes() {
    // #292: `[[meeting.log]]` links the note `meeting.log.md`; only attachment types are
    // dropped.
    let doc = p("[[meeting.log]] [[notes.py]] [x](config.yaml) [[scan.pdf]] [[doc.odt]]\n");
    assert_eq!(
        ref_texts(&doc),
        vec!["meeting.log", "notes.py", "config.yaml"]
    );
    for note in [
        "meeting.log",
        "notes.py",
        "a.rs",
        "b.json",
        "c.html",
        "d.toml",
    ] {
        assert!(!has_non_markdown_extension(note), "{note}");
    }
    for attachment in ["a.png", "b.PDF", "c.odt", "d.epub", "e.sqlite", "f.zip"] {
        assert!(has_non_markdown_extension(attachment), "{attachment}");
    }
}

#[test]
fn link_parts_are_trimmed() {
    // #418: `[[note | Custom]]` and `[[ note ]]` link `note`, as in Obsidian.
    let doc = p("[[note|Custom]] [[note | Custom]] [[ note ]] [[ note # Head | D ]] [[ ]]\n");
    let got: Vec<_> = doc
        .references
        .iter()
        .map(|r| (r.text.as_str(), r.infile.as_deref(), r.display.as_deref()))
        .collect();
    assert_eq!(
        got,
        vec![
            ("note", None, Some("Custom")),
            ("note", None, Some("Custom")),
            ("note", None, None),
            ("note#Head", Some("Head"), Some("D")),
            ("test", None, None),
        ]
    );
}
