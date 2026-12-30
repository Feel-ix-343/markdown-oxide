//! Mapping LSP document URIs to vault file paths.
//!
//! Clients can open documents that have no file behind them: VS Code sends
//! `untitled:Untitled-1`, and Neovim sends `file://` (an empty path) for an
//! unnamed buffer (`:enew`). The vault keys every note by a file path and
//! derives the note name from its file stem, so such documents cannot be
//! placed in the vault. They are ignored instead of crashing the server
//! (issue #536).

use std::fmt;
use std::path::PathBuf;

use tower_lsp::lsp_types::Url;

#[derive(Debug, PartialEq, Eq)]
pub enum DocumentPathError {
    /// The URI does not use the `file:` scheme (e.g. `untitled:`).
    NotAFile,
    /// The `file:` URI does not map to a local path.
    InvalidPath,
    /// The path has no usable file name, so it cannot be a note
    /// (e.g. `file://`, which maps to `/`).
    NoFileName,
}

impl fmt::Display for DocumentPathError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DocumentPathError::NotAFile => write!(f, "not a file: URI"),
            DocumentPathError::InvalidPath => write!(f, "URI is not a valid local file path"),
            DocumentPathError::NoFileName => write!(f, "path has no file name"),
        }
    }
}

/// Returns the local path of a document if it can be stored in the vault.
pub fn document_path(uri: &Url) -> Result<PathBuf, DocumentPathError> {
    if uri.scheme() != "file" {
        return Err(DocumentPathError::NotAFile);
    }

    let path = uri
        .to_file_path()
        .map_err(|_| DocumentPathError::InvalidPath)?;

    // Check the native stem: on Unix a valid note name need not be UTF-8.
    match path.file_stem() {
        Some(stem) if !stem.is_empty() => Ok(path),
        _ => Err(DocumentPathError::NoFileName),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path_of(uri: &str) -> Result<PathBuf, DocumentPathError> {
        document_path(&Url::parse(uri).unwrap())
    }

    #[test]
    fn untitled_uri_is_not_a_file() {
        assert_eq!(
            path_of("untitled:Untitled-1"),
            Err(DocumentPathError::NotAFile)
        );
    }

    #[test]
    fn other_schemes_are_not_files() {
        assert_eq!(
            path_of("vscode-notebook-cell:/a/b.md#cell"),
            Err(DocumentPathError::NotAFile)
        );
        assert_eq!(path_of("git:/a/b.md"), Err(DocumentPathError::NotAFile));
    }

    #[test]
    fn empty_file_uri_has_no_file_name() {
        // Neovim sends this for an unnamed buffer (issue #536).
        assert_eq!(path_of("file://"), Err(DocumentPathError::NoFileName));
        assert_eq!(path_of("file:///"), Err(DocumentPathError::NoFileName));
    }

    #[test]
    fn file_uri_maps_to_path() {
        assert_eq!(
            path_of("file:///vault/note.md"),
            Ok(PathBuf::from("/vault/note.md"))
        );
        assert_eq!(
            path_of("file:///outside/vault/other.md"),
            Ok(PathBuf::from("/outside/vault/other.md"))
        );
    }

    #[cfg(unix)]
    #[test]
    fn non_utf8_file_name_is_accepted() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;

        // `caf\xE9.md`: one 0xE9 byte, not UTF-8 `é`; Neovim percent-encodes it.
        assert_eq!(
            path_of("file:///vault/caf%E9.md"),
            Ok(PathBuf::from(OsStr::from_bytes(b"/vault/caf\xE9.md")))
        );
    }

    #[test]
    fn remote_file_uri_is_invalid() {
        assert_eq!(
            path_of("file://remote-host/note.md"),
            Err(DocumentPathError::InvalidPath)
        );
    }
}
