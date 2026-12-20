//! YAML frontmatter: location, `aliases`/`tags` metadata, and source ranges of the tags.
//!
//! Semantics follow `main`: the frontmatter is `---\n` at the very start of the file up to the
//! first `\n---` (main's `^---\n(?<metadata>(\n|.)*?)\n---`); the metadata is deserialized
//! with serde_yaml and any error yields no metadata at all.

use std::ops::Range;

use serde::{de, Deserialize};

use crate::model::Metadata;

/// Location of the frontmatter block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Frontmatter {
    /// Byte span of the YAML between the `---` lines.
    pub body: Range<usize>,
    /// Byte offset just past the closing `---`.
    pub end: usize,
}

pub(crate) fn locate(text: &str) -> Option<Frontmatter> {
    if !text.starts_with("---\n") {
        return None;
    }
    let body_start = 4;
    let close = text[body_start..].find("\n---")? + body_start;
    Some(Frontmatter {
        body: body_start..close,
        end: close + 4,
    })
}

#[derive(Deserialize)]
struct RawMetadata {
    #[serde(default)]
    aliases: Vec<String>,
    #[serde(default, deserialize_with = "deserialize_tags", alias = "tag")]
    tags: Vec<String>,
}

/// Frontmatter tags may be `tags: foo`, `tags: foo, bar`, `tags: [foo, bar]`, a block list,
/// or null.
fn deserialize_tags<'de, D>(deserializer: D) -> Result<Vec<String>, D::Error>
where
    D: de::Deserializer<'de>,
{
    struct TagsVisitor;

    impl<'de> de::Visitor<'de> for TagsVisitor {
        type Value = Vec<String>;

        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("a string or list of strings")
        }

        fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
            Ok(Vec::new())
        }

        fn visit_none<E: de::Error>(self) -> Result<Self::Value, E> {
            Ok(Vec::new())
        }

        fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
            Ok(v.split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect())
        }

        fn visit_seq<A: de::SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
            let mut tags = Vec::new();
            while let Some(tag) = seq.next_element::<String>()? {
                let trimmed = tag.trim();
                if !trimmed.is_empty() {
                    tags.push(trimmed.to_string());
                }
            }
            Ok(tags)
        }
    }

    deserializer.deserialize_any(TagsVisitor)
}

/// Deserialize the frontmatter body. `None` on any YAML error (as on `main`).
pub(crate) fn metadata(body: &str) -> Option<Metadata> {
    let raw = serde_yaml::from_str::<RawMetadata>(body).ok()?;
    Some(Metadata {
        aliases: raw.aliases,
        tags: raw.tags,
    })
}

/// Byte spans of each frontmatter tag value, searched in order after the first `tags:` /
/// `tag:` key at a line start (main's `MDTag::from_frontmatter`). Tags that can't be found
/// verbatim are skipped.
pub(crate) fn tag_spans(
    text: &str,
    fm: &Frontmatter,
    tags: &[String],
) -> Vec<(Range<usize>, String)> {
    if tags.is_empty() {
        return Vec::new();
    }
    let body = &text[fm.body.clone()];
    let Some(key_end) = tags_key_end(body) else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(tags.len());
    let mut search = key_end;
    for tag in tags {
        if let Some(pos) = body[search..].find(tag.as_str()) {
            let start = search + pos;
            let end = start + tag.len();
            out.push((fm.body.start + start..fm.body.start + end, tag.clone()));
            search = end;
        }
    }
    out
}

/// End of the first `tags:` or `tag:` key that starts a line (`(?m)^tags?:`).
fn tags_key_end(body: &str) -> Option<usize> {
    let mut line_start = 0;
    loop {
        let line = &body[line_start..];
        for key in ["tags:", "tag:"] {
            if line.starts_with(key) {
                return Some(line_start + key.len());
            }
        }
        line_start += line.find('\n')? + 1;
    }
}
