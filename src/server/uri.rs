//! URI handling (#536). Only `file:` URIs that map to a path with a file name are accepted.
//! Everything else (`untitled:`, `file:///`, `file://host/` without a name, other schemes) is
//! rejected: notifications become no-ops and requests return `Ok(None)`.

use std::path::{Path, PathBuf};

use tower_lsp::lsp_types::Url;

/// `file:` URI -> path, or None.
pub fn to_path(uri: &Url) -> Option<PathBuf> {
    if uri.scheme() != "file" {
        return None;
    }
    let path = uri.to_file_path().ok()?;
    path.file_name()?;
    Some(path)
}

/// Same as [`to_path`] for the string URIs of `workspace/did{Create,Rename,Delete}Files`.
pub fn str_to_path(uri: &str) -> Option<PathBuf> {
    to_path(&Url::parse(uri).ok()?)
}

/// Path -> `file:` URI.
pub fn from_path(path: &Path) -> Option<Url> {
    Url::from_file_path(path).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    #[test]
    fn accepts_file_uris_with_a_name() {
        assert_eq!(
            to_path(&u("file:///home/a/note.md")),
            Some(PathBuf::from("/home/a/note.md"))
        );
        assert_eq!(
            to_path(&u("file:///home/a/my%20note.md")),
            Some(PathBuf::from("/home/a/my note.md"))
        );
        assert_eq!(
            to_path(&u("file:///home/a/2024.01.02.md")),
            Some(PathBuf::from("/home/a/2024.01.02.md"))
        );
    }

    #[test]
    fn rejects_untitled_and_unnamed() {
        assert_eq!(to_path(&u("untitled:Untitled-1")), None);
        assert_eq!(to_path(&u("file:///")), None);
        assert_eq!(to_path(&u("https://example.com/a.md")), None);
        assert_eq!(str_to_path("not a uri"), None);
        assert_eq!(str_to_path("untitled:x"), None);
    }

    #[test]
    fn str_variant() {
        assert_eq!(
            str_to_path("file:///a/b.md"),
            Some(PathBuf::from("/a/b.md"))
        );
    }
}
