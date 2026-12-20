//! tower-lsp transport layer: state, handlers, scheduling. Owner: server worker. See REWRITE.md.
//!
//! State is one `Arc<RwLock<Vault>>` plus settings and the open editor buffers. Every CPU-bound
//! step (parsing, index updates, feature queries) runs in `spawn_blocking`, so the async core
//! threads stay free for stdin/stdout, `shutdown` and `$/cancelRequest`. Notifications that change
//! the vault (didOpen/didChange, file events) queue for the write lock before their first
//! `.await` and parse under it: the tokio RwLock is FIFO, so every later request sees the edit.
//! Stdin is read by a dedicated thread that frames whole LSP messages (large didChange bodies
//! arrive in one piece instead of ~8 KiB blocking reads).
//!
//! Startup: `initialize` answers at once with an empty vault. `initialized` starts a background
//! build (no lock held), which then swaps itself in under one write lock after replaying the
//! open buffers and any disk events that arrived meanwhile. Diagnostics are held back until
//! that first full index exists.

pub mod commands;
pub mod uri;

use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, SystemTime};

use indexmap::IndexMap;
use rayon::prelude::*;
use serde_json::Value;
use tokio::sync::{OwnedRwLockWriteGuard, RwLock};
use tower_lsp::jsonrpc::{Error, ErrorCode, Result};
use tower_lsp::lsp_types::*;
use tower_lsp::{Client, LanguageServer, LspService, Server};

use crate::config::Settings;
use crate::features::{self, Ctx};
use crate::index::Vault;
use crate::model::{ParseOptions, ParsedDoc};

/// Maximum number of LSP requests processed concurrently by the server.
///
/// The forked `tower-lsp` defaults this to 4. That is far too low: a few slow requests
/// saturate every slot, the server's bounded message queue fills, and the stdin reader
/// blocks, at which point `shutdown` and `$/cancelRequest` are never read and the server
/// appears to hang.
pub const MAX_REQUEST_CONCURRENCY: usize = 256;

/// Debounce window for diagnostics: only the latest change in a quiet window is computed.
pub const DIAGNOSTICS_DEBOUNCE_MS: u64 = 300;

/// After `shutdown`, exit on our own if no `exit` notification arrives within this window.
const SHUTDOWN_EXIT_GRACE: Duration = Duration::from_secs(2);

const INDEX_PROGRESS_TOKEN: &str = "markdown-oxide/indexing";

/// Run the language server on stdin/stdout.
/// How long a request waits for the startup index before answering from a partial vault.
const INDEX_GRACE: std::time::Duration = std::time::Duration::from_secs(5);

pub async fn serve_stdio() {
    let stdin = ThreadStdin::spawn();
    let stdout = tokio::io::stdout();
    let (service, socket) = LspService::new(Backend::new);
    Server::new(stdin, stdout, socket)
        .concurrency_level(MAX_REQUEST_CONCURRENCY)
        .serve(service)
        .await;
    // `serve` returns after the `exit` notification (or EOF). Exit right away so that
    // background work (a startup index still running) can't keep the process alive.
    std::process::exit(0);
}

/// Stdin read by a dedicated OS thread with blocking reads, handed to the async side one
/// whole LSP message at a time. `tokio::io::stdin` runs every read as its own blocking-pool
/// task and a pipe yields about 8 KiB per read, so a 5 MB `didChange` took ~150 ms just to
/// arrive. The bytes are passed through unchanged; tower-lsp still does all decoding.
struct ThreadStdin {
    rx: tokio::sync::mpsc::Receiver<Vec<u8>>,
    cur: Vec<u8>,
    pos: usize,
}

impl ThreadStdin {
    fn spawn() -> ThreadStdin {
        let (tx, rx) = tokio::sync::mpsc::channel::<Vec<u8>>(64);
        std::thread::Builder::new()
            .name("stdin-reader".into())
            .spawn(move || {
                let mut stdin = std::io::BufReader::with_capacity(1 << 16, std::io::stdin().lock());
                while let Some(chunk) = read_message(&mut stdin) {
                    if chunk.is_empty() || tx.blocking_send(chunk).is_err() {
                        break;
                    }
                }
            })
            .expect("spawn stdin reader thread");
        ThreadStdin {
            rx,
            cur: Vec::new(),
            pos: 0,
        }
    }
}

/// Read the next LSP message (header lines up to the blank line, then `Content-Length` body
/// bytes) and return its raw bytes. Without a usable `Content-Length` the header bytes are
/// returned as they are (tower-lsp reports the error). On EOF returns what was read, then
/// `None` (or an empty chunk) on the next call.
fn read_message(r: &mut impl std::io::BufRead) -> Option<Vec<u8>> {
    let mut msg = Vec::new();
    let mut len: Option<usize> = None;
    loop {
        let start = msg.len();
        match r.read_until(b'\n', &mut msg) {
            Ok(0) => return Some(msg),
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return Some(msg),
        }
        let line = &msg[start..];
        if line == b"\r\n" || line == b"\n" {
            break;
        }
        if let Some((name, v)) = std::str::from_utf8(line)
            .ok()
            .and_then(|l| l.split_once(':'))
        {
            if name.trim().eq_ignore_ascii_case("content-length") {
                len = v.trim().parse().ok();
            }
        }
        if !line.ends_with(b"\n") {
            // EOF inside the header
            return Some(msg);
        }
    }
    let Some(len) = len else {
        return Some(msg);
    };
    let start = msg.len();
    msg.resize(start + len, 0);
    let mut got = 0;
    while got < len {
        match r.read(&mut msg[start + got..]) {
            Ok(0) => break,
            Ok(n) => got += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
    msg.truncate(start + got);
    Some(msg)
}

impl tokio::io::AsyncRead for ThreadStdin {
    fn poll_read(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        out: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        use std::task::Poll;
        let this = &mut *self;
        while this.pos >= this.cur.len() {
            match this.rx.poll_recv(cx) {
                Poll::Ready(Some(chunk)) => {
                    this.cur = chunk;
                    this.pos = 0;
                }
                // Sender gone: EOF (zero bytes read).
                Poll::Ready(None) => return Poll::Ready(Ok(())),
                Poll::Pending => return Poll::Pending,
            }
        }
        let n = out.remaining().min(this.cur.len() - this.pos);
        out.put_slice(&this.cur[this.pos..this.pos + n]);
        this.pos += n;
        Poll::Ready(Ok(()))
    }
}

/// An editor buffer. `version` is our own monotonic counter (not the client's), used to drop
/// stale inserts when notifications race.
#[derive(Debug, Clone)]
struct OpenDoc {
    uri: Url,
    text: Arc<str>,
    version: u64,
}

/// A change on disk reported by the file watcher or `workspace/did*Files`.
#[derive(Debug, Clone)]
enum DiskEvent {
    /// Created or changed (file or directory).
    Upsert(PathBuf),
    /// Deleted (file or directory).
    Remove(PathBuf),
    Rename(PathBuf, PathBuf),
}

/// A disk event with its files already read and parsed (done outside the lock).
struct Prepared {
    event: DiskEvent,
    docs: Vec<(PathBuf, ParsedDoc, SystemTime)>,
}

struct Shared {
    vault: Arc<RwLock<Vault>>,
    settings: OnceLock<Arc<Settings>>,
    root: OnceLock<PathBuf>,
    open: Mutex<IndexMap<PathBuf, OpenDoc>>,
    next_version: AtomicU64,
    /// Bumped on every change; debounces diagnostics.
    diag_gen: AtomicU64,
    /// The first full index has been swapped in.
    indexed: AtomicBool,
    /// Signalled when `indexed` becomes true.
    index_ready: tokio::sync::Notify,
    /// Disk events seen while the background build runs (Some until it is swapped in).
    pending: Mutex<Option<Vec<DiskEvent>>>,
    work_done_progress: AtomicBool,
}

#[derive(Clone)]
pub struct Backend {
    client: Client,
    shared: Arc<Shared>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Parse `text` for `path`; the doc shares `text` (no copy).
fn parse_text(path: &Path, text: Arc<str>, opts: &ParseOptions) -> ParsedDoc {
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    crate::parse::parse_shared(text, &stem, opts)
}

fn file_mtime(path: &Path) -> SystemTime {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .unwrap_or_else(|_| SystemTime::now())
}

fn is_md(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()) == Some("md")
}

/// Would `Vault::build` index this path? `.md` under the root, no hidden or `logseq`
/// component, no directory named in `excluded_folders` (`main`'s walk filter).
fn indexable(root: &Path, settings: &Settings, path: &Path) -> bool {
    if !is_md(path) {
        return false;
    }
    let Ok(rel) = path.strip_prefix(root) else {
        return false;
    };
    let comps: Vec<&std::ffi::OsStr> = rel
        .components()
        .filter_map(|c| match c {
            Component::Normal(n) => Some(n),
            _ => None,
        })
        .collect();
    let n = comps.len();
    comps.iter().enumerate().all(|(i, name)| {
        let Some(name) = name.to_str() else {
            return true;
        };
        if name.starts_with('.') || name == "logseq" {
            return false;
        }
        let is_dir = i + 1 < n;
        !(is_dir && settings.excluded_folders.iter().any(|e| e == name))
    })
}

/// Read and parse every indexable file at `path` (a file, or a directory walked recursively).
fn load_path(
    root: &Path,
    settings: &Settings,
    opts: &ParseOptions,
    path: &Path,
) -> Vec<(PathBuf, ParsedDoc, SystemTime)> {
    let paths: Vec<PathBuf> = if path.is_dir() {
        walkdir::WalkDir::new(path)
            .into_iter()
            .flatten()
            .filter(|e| e.file_type().is_file())
            .map(|e| e.into_path())
            .filter(|p| indexable(root, settings, p))
            .collect()
    } else if indexable(root, settings, path) {
        vec![path.to_path_buf()]
    } else {
        vec![]
    };
    paths
        .into_par_iter()
        .filter_map(|p| {
            let text = std::fs::read_to_string(&p).ok()?;
            let doc = parse_text(&p, text.into(), opts);
            let mtime = file_mtime(&p);
            Some((p, doc, mtime))
        })
        .collect()
}

fn prepare(root: &Path, settings: &Settings, opts: &ParseOptions, event: DiskEvent) -> Prepared {
    let docs = match &event {
        DiskEvent::Upsert(p) => load_path(root, settings, opts, p),
        DiskEvent::Rename(_, to) => load_path(root, settings, opts, to),
        DiskEvent::Remove(_) => vec![],
    };
    Prepared { event, docs }
}

/// Paths of vault files strictly under directory `dir`.
fn files_under(vault: &Vault, dir: &Path) -> Vec<PathBuf> {
    vault
        .files()
        .filter(|(_, e)| e.path != dir && e.path.starts_with(dir))
        .map(|(_, e)| e.path.clone())
        .collect()
}

fn remove_path(vault: &mut Vault, path: &Path) {
    if vault.remove(path) || is_md(path) {
        return;
    }
    // Possibly a directory: drop everything under it.
    for p in files_under(vault, path) {
        vault.remove(&p);
    }
}

fn commit(
    vault: &mut Vault,
    root: &Path,
    settings: &Settings,
    prepared: Prepared,
    open: &HashSet<PathBuf>,
) {
    let insert_docs = |vault: &mut Vault, docs: Vec<(PathBuf, ParsedDoc, SystemTime)>| {
        for (p, doc, mtime) in docs {
            // The editor buffer wins over the disk.
            if !open.contains(&p) {
                vault.insert_parsed(&p, doc, mtime);
            }
        }
    };
    match prepared.event {
        DiskEvent::Upsert(p) => {
            if prepared.docs.is_empty() && !p.exists() {
                remove_path(vault, &p);
            } else {
                insert_docs(vault, prepared.docs);
            }
        }
        DiskEvent::Remove(p) => remove_path(vault, &p),
        DiskEvent::Rename(from, to) => {
            if vault.file_id(&from).is_some() {
                if indexable(root, settings, &to) {
                    vault.rename(&from, &to);
                } else {
                    vault.remove(&from);
                }
                return;
            }
            let children = files_under(vault, &from);
            if children.is_empty() {
                insert_docs(vault, prepared.docs);
                return;
            }
            for old in children {
                let Ok(suffix) = old.strip_prefix(&from) else {
                    continue;
                };
                let new = to.join(suffix);
                if indexable(root, settings, &new) {
                    vault.rename(&old, &new);
                } else {
                    vault.remove(&old);
                }
            }
        }
    }
}

/// The advertised capabilities: `main`'s at b979c1a7. `formatting` is the `formatting` setting
/// (formatting providers are only advertised when it is on, #624).
pub fn server_capabilities(formatting: bool) -> ServerCapabilities {
    let file_op_reg = FileOperationRegistrationOptions {
        filters: std::iter::once(FileOperationFilter {
            pattern: FileOperationPattern {
                options: None,
                glob: "**/*.md".into(),
                matches: None,
            },
            ..Default::default()
        })
        .collect(),
    };

    ServerCapabilities {
        text_document_sync: Some(TextDocumentSyncCapability::Kind(TextDocumentSyncKind::FULL)),
        completion_provider: Some(CompletionOptions {
            resolve_provider: Some(false),
            trigger_characters: Some(vec![
                "[".into(),
                " ".into(),
                "(".into(),
                "#".into(),
                ">".into(),
            ]),
            work_done_progress_options: Default::default(),
            all_commit_characters: None,
            completion_item: None,
        }),
        inlay_hint_provider: Some(OneOf::Left(true)),
        definition_provider: Some(OneOf::Left(true)),
        references_provider: Some(OneOf::Left(true)),
        call_hierarchy_provider: Some(CallHierarchyServerCapability::Simple(true)),
        rename_provider: Some(OneOf::Left(true)),
        hover_provider: Some(HoverProviderCapability::Simple(true)),
        document_symbol_provider: Some(OneOf::Left(true)),
        workspace_symbol_provider: Some(OneOf::Left(true)),
        code_action_provider: Some(CodeActionProviderCapability::Simple(true)),
        document_formatting_provider: formatting.then_some(OneOf::Left(true)),
        document_range_formatting_provider: formatting.then_some(OneOf::Left(true)),
        workspace: Some(WorkspaceServerCapabilities {
            file_operations: Some(WorkspaceFileOperationsServerCapabilities {
                did_create: Some(file_op_reg.clone()),
                did_rename: Some(file_op_reg.clone()),
                did_delete: Some(file_op_reg.clone()),
                ..Default::default()
            }),
            ..Default::default()
        }),
        code_lens_provider: Some(CodeLensOptions {
            resolve_provider: None,
        }),
        execute_command_provider: Some(ExecuteCommandOptions {
            commands: commands::ADVERTISED_COMMANDS
                .iter()
                .map(|c| c.to_string())
                .collect(),
            ..Default::default()
        }),
        semantic_tokens_provider: Some(SemanticTokensServerCapabilities::SemanticTokensOptions(
            SemanticTokensOptions {
                full: Some(SemanticTokensFullOptions::Bool(true)),
                range: Some(false),
                legend: SemanticTokensLegend {
                    token_types: vec![SemanticTokenType::DECORATOR, SemanticTokenType::COMMENT],
                    token_modifiers: vec![
                        SemanticTokenModifier::DECLARATION,
                        SemanticTokenModifier::DEPRECATED,
                    ],
                },
                ..Default::default()
            },
        )),
        ..Default::default()
    }
}

impl Backend {
    pub fn new(client: Client) -> Backend {
        Backend {
            client,
            shared: Arc::new(Shared {
                vault: Arc::new(RwLock::new(Vault::new(
                    Path::new(""),
                    ParseOptions::default(),
                ))),
                settings: OnceLock::new(),
                root: OnceLock::new(),
                open: Mutex::new(IndexMap::new()),
                next_version: AtomicU64::new(0),
                diag_gen: AtomicU64::new(0),
                indexed: AtomicBool::new(false),
                index_ready: tokio::sync::Notify::new(),
                pending: Mutex::new(Some(Vec::new())),
                work_done_progress: AtomicBool::new(false),
            }),
        }
    }

    fn settings(&self) -> Result<Arc<Settings>> {
        self.shared
            .settings
            .get()
            .cloned()
            .ok_or_else(|| Error::new(ErrorCode::ServerError(1)))
    }

    fn root(&self) -> Result<PathBuf> {
        self.shared
            .root
            .get()
            .cloned()
            .ok_or_else(|| Error::new(ErrorCode::ServerError(0)))
    }

    fn parse_options(&self) -> ParseOptions {
        self.shared
            .settings
            .get()
            .map(|s| ParseOptions::from_settings(s))
            .unwrap_or_default()
    }

    fn open_paths(&self) -> Vec<PathBuf> {
        lock(&self.shared.open).keys().cloned().collect()
    }

    /// Text of the open editor buffer for `path`, if the file is open.
    fn open_text(&self, path: &Path) -> Option<Arc<str>> {
        lock(&self.shared.open).get(path).map(|d| d.text.clone())
    }

    fn open_set(shared: &Shared) -> HashSet<PathBuf> {
        lock(&shared.open).keys().cloned().collect()
    }

    /// file: URI -> path; logs and returns None for anything else (#536).
    async fn path_of(&self, uri: &Url) -> Option<PathBuf> {
        let path = uri::to_path(uri);
        if path.is_none() {
            self.client
                .log_message(MessageType::LOG, format!("Ignoring non-file URI: {uri}"))
                .await;
        }
        path
    }

    /// During the background startup index, hold a request for up to `INDEX_GRACE` so that
    /// small and medium vaults (fully indexed well within it) always answer from the full
    /// index, exactly like `main` (which indexed inside `initialize`). On huge vaults the
    /// request then answers from the partial vault instead of waiting for the whole build.
    async fn wait_for_index(&self) {
        if self.shared.indexed.load(Ordering::SeqCst) {
            return;
        }
        let notified = self.shared.index_ready.notified();
        if self.shared.indexed.load(Ordering::SeqCst) {
            return;
        }
        let _ = tokio::time::timeout(INDEX_GRACE, notified).await;
    }

    /// Run a read-only feature query against the vault, off the async core threads.
    async fn query<T, F>(&self, f: F) -> Result<T>
    where
        T: Send + 'static,
        F: FnOnce(Ctx<'_>) -> T + Send + 'static,
    {
        self.wait_for_index().await;
        let settings = self.settings()?;
        let open_files = self.open_paths();
        let guard = self.shared.vault.clone().read_owned().await;
        let res = tokio::task::spawn_blocking(move || {
            f(Ctx {
                vault: &guard,
                settings: &settings,
                open_files: &open_files,
            })
        })
        .await;
        match res {
            Ok(v) => Ok(v),
            Err(e) => {
                self.client
                    .log_message(MessageType::ERROR, format!("Request failed: {e:?}"))
                    .await;
                Err(Error::internal_error())
            }
        }
    }

    /// Schedule a debounced diagnostics pass (no-op until the first full index exists).
    fn schedule_diagnostics(&self) {
        if !self.shared.indexed.load(Ordering::SeqCst) {
            return;
        }
        let generation = self.shared.diag_gen.fetch_add(1, Ordering::SeqCst) + 1;
        let backend = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(DIAGNOSTICS_DEBOUNCE_MS)).await;
            if backend.shared.diag_gen.load(Ordering::SeqCst) != generation {
                return;
            }
            if let Err(e) = backend.publish_diagnostics().await {
                backend
                    .client
                    .log_message(
                        MessageType::ERROR,
                        format!("Failed calculating diagnostics {:?}", e),
                    )
                    .await;
            }
        });
    }

    async fn publish_diagnostics(&self) -> Result<()> {
        let timer = std::time::Instant::now();
        self.client
            .log_message(MessageType::LOG, "Diagnostics Started")
            .await;

        let docs: Vec<(PathBuf, Url)> = lock(&self.shared.open)
            .iter()
            .map(|(p, d)| (p.clone(), d.uri.clone()))
            .collect();

        let diagnostics = self
            .query(move |ctx| {
                docs.par_iter()
                    .filter_map(|(path, uri)| {
                        features::diagnostics::diagnostics(&ctx, path).map(|d| (uri.clone(), d))
                    })
                    .collect::<Vec<_>>()
            })
            .await?;

        for (uri, diags) in diagnostics {
            self.client.publish_diagnostics(uri, diags, None).await;
        }

        self.client
            .log_message(MessageType::LOG, "Diagnostics Done")
            .await;
        self.client
            .log_message(
                MessageType::LOG,
                format!("Diagnostics Done took {}ms", timer.elapsed().as_millis()),
            )
            .await;
        Ok(())
    }

    fn refresh_semantic_tokens(&self) {
        let enabled = self
            .shared
            .settings
            .get()
            .map(|s| s.semantic_tokens)
            .unwrap_or(false);
        if !enabled || !self.shared.indexed.load(Ordering::SeqCst) {
            return;
        }
        let client = self.client.clone();
        tokio::spawn(async move {
            let _ = client.semantic_tokens_refresh().await;
        });
    }

    fn after_mutation(&self) {
        self.schedule_diagnostics();
        self.refresh_semantic_tokens();
    }

    /// didOpen / didChange: record the buffer, parse it and insert it, under the vault write
    /// lock. Queueing for the lock is the first `.await` of the handler: the tokio RwLock is
    /// FIFO, so a request sent after this notification answers from the new text (tower-lsp
    /// runs handlers concurrently; parsing before taking the lock let a completion sent right
    /// after a didChange answer from the previous version). Parsing one file takes
    /// milliseconds, and readers have to wait for it anyway to get a current answer.
    async fn update_document(
        &self,
        path: PathBuf,
        uri: Url,
        text: String,
        first_log: Option<&str>,
    ) {
        let guard = self.shared.vault.clone().write_owned().await;
        if let Some(msg) = first_log {
            self.client.log_message(MessageType::LOG, msg).await;
        }
        self.client
            .log_message(MessageType::LOG, "Update Vault Started")
            .await;

        let text: Arc<str> = text.into();
        let version = self.shared.next_version.fetch_add(1, Ordering::SeqCst) + 1;
        lock(&self.shared.open).insert(
            path.clone(),
            OpenDoc {
                uri,
                text: text.clone(),
                version,
            },
        );

        let opts = self.parse_options();
        let shared = self.shared.clone();
        let res = tokio::task::spawn_blocking(move || {
            let mut guard = guard;
            let doc = parse_text(&path, text, &opts);
            let mtime = file_mtime(&path);
            // A newer buffer for this path has been recorded: its own insert will win.
            let current = lock(&shared.open).get(&path).map(|d| d.version);
            if current.map_or(true, |v| v == version) {
                guard.insert_parsed(&path, doc, mtime);
            }
        })
        .await;

        if let Err(e) = res {
            self.client
                .log_message(MessageType::ERROR, format!("Update Vault failed: {e:?}"))
                .await;
            return;
        }

        self.client
            .log_message(MessageType::LOG, "Update Vault Done")
            .await;
        self.after_mutation();
    }

    /// Queue for the vault write lock. Disk-event handlers call this before their first
    /// other `.await`: the tokio RwLock is FIFO, so every request that arrives after the
    /// notification then answers from the updated vault (as on `main`, which rebuilt the
    /// vault inside the handler). Reading and parsing the changed files therefore happens
    /// under the lock; that costs a few ms for typical events and keeps answers ordered.
    async fn lock_for_disk_events(&self) -> OwnedRwLockWriteGuard<Vault> {
        self.shared.vault.clone().write_owned().await
    }

    /// Apply disk events incrementally (never a rebuild).
    async fn handle_disk_events(&self, events: Vec<DiskEvent>) {
        if events.is_empty() {
            return;
        }
        let guard = self.lock_for_disk_events().await;
        self.handle_disk_events_locked(guard, events).await;
    }

    async fn handle_disk_events_locked(
        &self,
        mut guard: OwnedRwLockWriteGuard<Vault>,
        events: Vec<DiskEvent>,
    ) {
        if events.is_empty() {
            return;
        }
        let (Ok(root), Ok(settings)) = (self.root(), self.settings()) else {
            return;
        };
        if let Some(pending) = lock(&self.shared.pending).as_mut() {
            pending.extend(events.iter().cloned());
        }
        let opts = self.parse_options();
        let shared = self.shared.clone();
        let res = async {
            let (r, s) = (root.clone(), settings.clone());
            let prepared = tokio::task::spawn_blocking(move || {
                events
                    .into_iter()
                    .map(|e| prepare(&r, &s, &opts, e))
                    .collect::<Vec<_>>()
            })
            .await?;
            let shared2 = shared.clone();
            tokio::task::spawn_blocking(move || {
                let open = Self::open_set(&shared2);
                for p in prepared {
                    commit(&mut guard, &root, &settings, p, &open);
                }
            })
            .await
        }
        .await;
        if let Err(e) = res {
            self.client
                .log_message(MessageType::ERROR, format!("File update failed: {e:?}"))
                .await;
            return;
        }
        self.after_mutation();
    }

    /// Background startup index: build without the lock, then swap in.
    async fn index_vault(&self) {
        let (Ok(root), Ok(settings)) = (self.root(), self.settings()) else {
            return;
        };
        let timer = std::time::Instant::now();

        let progress = if self.shared.work_done_progress.load(Ordering::SeqCst) {
            let token = NumberOrString::String(INDEX_PROGRESS_TOKEN.into());
            let created = self
                .client
                .send_request::<request::WorkDoneProgressCreate>(WorkDoneProgressCreateParams {
                    token: token.clone(),
                })
                .await;
            match created {
                Ok(()) => Some(
                    self.client
                        .progress(token, "Indexing vault")
                        .with_percentage(0)
                        .begin()
                        .await,
                ),
                Err(_) => None,
            }
        } else {
            None
        };

        // Percentages flow from the rayon build through a channel to a reporter task.
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<u32>();
        let reporter = tokio::spawn(async move {
            let mut last = 0;
            while let Some(pct) = rx.recv().await {
                // At most ~20 reports, whatever the build's callback rate.
                if pct >= last + 5 || (pct == 100 && last < 100) {
                    last = pct;
                    if let Some(p) = &progress {
                        p.report(pct).await;
                    }
                }
            }
            progress
        });
        let (r, s) = (root.clone(), settings.clone());
        let built = tokio::task::spawn_blocking(move || {
            let report = move |done: usize, total: usize| {
                let pct = if total == 0 {
                    100
                } else {
                    (done * 100 / total) as u32
                };
                let _ = tx.send(pct.min(100));
            };
            Vault::build_with_progress(&r, &s, &report)
        })
        .await;
        // The sender was dropped with the closure, so the reporter ends.
        let progress = reporter.await.ok().flatten();

        let opts = ParseOptions::from_settings(&settings);
        let shared = self.shared.clone();
        let count = match built {
            Ok(mut new_vault) => {
                let guard = self.shared.vault.clone().write_owned().await;
                let swapped = tokio::task::spawn_blocking(move || {
                    let mut guard = guard;
                    // Disk events seen during the build, then the editor buffers on top.
                    // Lock order: vault, `pending`, then `open` (as in `did_close`).
                    let mut pending = lock(&shared.pending);
                    let events = pending.take().unwrap_or_default();
                    let open_docs: Vec<(PathBuf, Arc<str>)> = lock(&shared.open)
                        .iter()
                        .map(|(p, d)| (p.clone(), d.text.clone()))
                        .collect();
                    drop(pending);
                    let open: HashSet<PathBuf> = open_docs.iter().map(|(p, _)| p.clone()).collect();
                    for e in events {
                        let prepared = prepare(&root, &settings, &opts, e);
                        commit(&mut new_vault, &root, &settings, prepared, &open);
                    }
                    for (p, text) in open_docs {
                        let doc = parse_text(&p, text, &opts);
                        new_vault.insert_parsed(&p, doc, file_mtime(&p));
                    }
                    let n = new_vault.len();
                    *guard = new_vault;
                    shared.indexed.store(true, Ordering::SeqCst);
                    n
                })
                .await;
                match swapped {
                    Ok(n) => Some(n),
                    Err(e) => {
                        self.client
                            .log_message(
                                MessageType::ERROR,
                                format!("Failed to swap in vault: {e:?}"),
                            )
                            .await;
                        None
                    }
                }
            }
            Err(e) => {
                self.client
                    .log_message(
                        MessageType::ERROR,
                        format!("Vault construction failed: {e:?}"),
                    )
                    .await;
                None
            }
        };
        // Whatever happened, stop buffering events and stop holding back diagnostics.
        lock(&self.shared.pending).take();
        self.shared.indexed.store(true, Ordering::SeqCst);
        self.shared.index_ready.notify_waiters();

        let elapsed = timer.elapsed().as_millis();
        if let Some(progress) = progress {
            let msg = match count {
                Some(n) => format!("Indexed {n} files in {elapsed}ms"),
                None => format!("Indexing failed after {elapsed}ms"),
            };
            progress.finish_with_message(msg).await;
        }
        self.client
            .log_message(
                MessageType::LOG,
                format!("Vault Construction took {elapsed}ms"),
            )
            .await;

        self.after_mutation();
    }
}

#[tower_lsp::async_trait]
impl LanguageServer for Backend {
    async fn initialize(&self, i: InitializeParams) -> Result<InitializeResult> {
        #[allow(deprecated)]
        let root_uri = i.root_uri.clone();
        self.client
            .log_message(
                MessageType::LOG,
                format!(
                    "Initializing with root_uri: {:?}, workspace_folders: {:?}",
                    root_uri, i.workspace_folders
                ),
            )
            .await;

        const FALLBACK_WARNING: &str =
            "No root_uri or workspace_folders provided, falling back to current_dir. \
             This may indicate misconfigured LSP client root_markers or root_dir.";

        // root_uri first, then workspace_folders, then current_dir.
        let root_dir = if let Some(ref uri) = root_uri {
            uri.to_file_path()
                .or(Err(Error::new(ErrorCode::InvalidParams)))?
        } else if let Some(folder) = i.workspace_folders.as_ref().and_then(|f| f.first()) {
            folder
                .uri
                .to_file_path()
                .or(Err(Error::new(ErrorCode::InvalidParams)))?
        } else {
            self.client
                .log_message(MessageType::WARNING, FALLBACK_WARNING)
                .await;
            std::env::current_dir().or(Err(Error::new(ErrorCode::InvalidParams)))?
        };

        self.client
            .log_message(MessageType::LOG, format!("Using root_dir: {:?}", root_dir))
            .await;

        let settings = match Settings::new(&root_dir, &i.capabilities) {
            Ok(settings) => settings,
            Err(e) => {
                self.client
                    .log_message(
                        MessageType::ERROR,
                        format!("Failed to read settings {:?}", e),
                    )
                    .await;
                return Err(Error::new(ErrorCode::ServerError(1)));
            }
        };

        let wdp = i
            .capabilities
            .window
            .as_ref()
            .and_then(|w| w.work_done_progress)
            .unwrap_or(false);
        self.shared.work_done_progress.store(wdp, Ordering::SeqCst);

        let formatting = settings.formatting;

        // Non-blocking: an empty vault now; `initialized` builds the real one.
        *self.shared.vault.write().await =
            Vault::new(&root_dir, ParseOptions::from_settings(&settings));
        let _ = self.shared.root.set(root_dir);
        let _ = self.shared.settings.set(Arc::new(settings));

        Ok(InitializeResult {
            server_info: None,
            capabilities: server_capabilities(formatting),
        })
    }

    async fn initialized(&self, _: InitializedParams) {
        let Ok(settings) = self.settings() else {
            self.client
                .log_message(
                    MessageType::ERROR,
                    "Failed to read settings in initialized callback",
                )
                .await;
            return;
        };
        self.client
            .log_message(MessageType::LOG, format!("Settings: {:?}", settings))
            .await;

        // Start indexing before anything that waits on the client.
        let backend = self.clone();
        tokio::spawn(async move { backend.index_vault().await });

        let Ok(root_path) = self.root() else {
            self.client
                .log_message(
                    MessageType::ERROR,
                    "Failed to read vault root_dir in initialized callback",
                )
                .await;
            return;
        };

        if Url::from_directory_path(&root_path).is_err() {
            self.client
                .log_message(
                    MessageType::ERROR,
                    format!("Failed to convert root_dir to URI: {:?}", root_path),
                )
                .await;
            return;
        }

        let Ok(value) = serde_json::to_value(DidChangeWatchedFilesRegistrationOptions {
            watchers: vec![FileSystemWatcher {
                glob_pattern: GlobPattern::String("**/*.md".into()),
                kind: None,
            }],
        }) else {
            self.client
                .log_message(
                    MessageType::ERROR,
                    "Failed to serialize file watcher registration options",
                )
                .await;
            return;
        };

        let registration = Registration {
            id: "myserver-fileWatcher".to_string(),
            method: "workspace/didChangeWatchedFiles".to_string(),
            register_options: Some(value),
        };

        if let Err(e) = self.client.register_capability(vec![registration]).await {
            self.client
                .log_message(
                    MessageType::ERROR,
                    format!(
                        "Failed to register file watcher capability: {:?}. \
                         File watching will not work. Ensure your editor supports \
                         workspace/didChangeWatchedFiles dynamic registration.",
                        e
                    ),
                )
                .await;
        }
    }

    async fn shutdown(&self) -> Result<()> {
        // Fix: `main` called `process::exit(0)` inside this handler, so `shutdown` was never
        // answered. We reply and let the `exit` notification end the process (see
        // `serve_stdio`). Like `main`, the process still ends shortly after `shutdown` even if
        // the client never sends `exit`, so clients that relied on that keep working.
        tokio::spawn(async {
            tokio::time::sleep(SHUTDOWN_EXIT_GRACE).await;
            std::process::exit(0);
        });
        Ok(())
    }

    async fn did_open(&self, params: DidOpenTextDocumentParams) {
        let uri = params.text_document.uri;
        let Some(path) = self.path_of(&uri).await else {
            return;
        };
        self.update_document(path, uri, params.text_document.text, Some("Added file"))
            .await;
    }

    async fn did_change(&self, params: DidChangeTextDocumentParams) {
        let uri = params.text_document.uri;
        let Some(path) = self.path_of(&uri).await else {
            return;
        };
        // Full sync: the last change carries the whole text.
        let Some(change) = params.content_changes.into_iter().last() else {
            self.client
                .log_message(
                    MessageType::LOG,
                    format!("didChange without changes: {uri}"),
                )
                .await;
            return;
        };
        self.update_document(path, uri, change.text, None).await;
    }

    async fn did_close(&self, params: DidCloseTextDocumentParams) {
        let Some(path) = self.path_of(&params.text_document.uri).await else {
            return;
        };
        // The editor discards unsaved changes on close: the note falls back to the file on
        // disk, or is dropped if there is none (main c02122d8). Queue for the vault lock first,
        // so that requests sent after didClose see the disk contents.
        let mut guard = self.lock_for_disk_events().await;
        let removed = {
            // Lock order: vault, `pending`, then `open` (as in the startup swap). A close
            // during the startup build is queued as a disk event, so the swap re-reads the
            // file (or drops it) instead of keeping the closed buffer.
            let mut pending = lock(&self.shared.pending);
            let removed = lock(&self.shared.open).shift_remove(&path);
            if let (Some(events), Some(_)) = (pending.as_mut(), removed.as_ref()) {
                events.push(DiskEvent::Upsert(path.clone()));
            }
            removed
        };
        if removed.is_none() {
            return;
        }
        let opts = self.parse_options();
        let p = path.clone();
        let res = tokio::task::spawn_blocking(move || match std::fs::read_to_string(&p) {
            Ok(text) => {
                let doc = parse_text(&p, text.into(), &opts);
                guard.insert_parsed(&p, doc, file_mtime(&p));
            }
            Err(_) => {
                guard.remove(&p);
            }
        })
        .await;
        if let Err(e) = res {
            self.client
                .log_message(MessageType::ERROR, format!("didClose update failed: {e:?}"))
                .await;
        }
        self.client
            .log_message(MessageType::LOG, format!("Remove file {:?}", path))
            .await;
        self.after_mutation();
    }

    async fn did_change_watched_files(&self, params: DidChangeWatchedFilesParams) {
        // First await of this handler: requests sent after this notification wait for it.
        let guard = self.lock_for_disk_events().await;
        let mut events = Vec::new();
        for change in params.changes {
            let Some(path) = self.path_of(&change.uri).await else {
                continue;
            };
            events.push(match change.typ {
                FileChangeType::DELETED => DiskEvent::Remove(path),
                _ => DiskEvent::Upsert(path),
            });
        }
        // main rebuilt the whole vault here and reported it as `$/progress` (token 1,
        // "Constructing Vault"). We update incrementally but keep the same notifications so
        // clients that wait for that `end` (e.g. the e2e harness) keep working.
        let timer = std::time::Instant::now();
        let progress = self
            .client
            .progress(ProgressToken::Number(1), "Constructing Vault")
            .begin()
            .await;
        self.handle_disk_events_locked(guard, events).await;
        progress
            .finish_with_message(format!("Finished in {}ms", timer.elapsed().as_millis()))
            .await;
    }

    async fn did_create_files(&self, params: CreateFilesParams) {
        let events = params
            .files
            .iter()
            .filter_map(|f| uri::str_to_path(&f.uri))
            .map(DiskEvent::Upsert)
            .collect();
        self.handle_disk_events(events).await;
    }

    async fn did_rename_files(&self, params: RenameFilesParams) {
        let events = params
            .files
            .iter()
            .filter_map(|f| {
                Some(DiskEvent::Rename(
                    uri::str_to_path(&f.old_uri)?,
                    uri::str_to_path(&f.new_uri)?,
                ))
            })
            .collect();
        self.handle_disk_events(events).await;
    }

    async fn did_delete_files(&self, params: DeleteFilesParams) {
        let events = params
            .files
            .iter()
            .filter_map(|f| uri::str_to_path(&f.uri))
            .map(DiskEvent::Remove)
            .collect();
        self.handle_disk_events(events).await;
    }

    async fn code_lens(&self, params: CodeLensParams) -> Result<Option<Vec<CodeLens>>> {
        let Some(path) = self.path_of(&params.text_document.uri).await else {
            return Ok(None);
        };
        self.query(move |ctx| features::code_lens::code_lens(&ctx, &path))
            .await
    }

    async fn goto_definition(
        &self,
        params: GotoDefinitionParams,
    ) -> Result<Option<GotoDefinitionResponse>> {
        let tdp = params.text_document_position_params;
        let Some(path) = self.path_of(&tdp.text_document.uri).await else {
            return Ok(None);
        };
        let pos = tdp.position;
        self.query(move |ctx| {
            features::definition::definition(&ctx, &path, pos).map(GotoDefinitionResponse::Array)
        })
        .await
    }

    async fn references(&self, params: ReferenceParams) -> Result<Option<Vec<Location>>> {
        let tdp = params.text_document_position;
        let Some(path) = self.path_of(&tdp.text_document.uri).await else {
            return Ok(None);
        };
        let pos = tdp.position;
        self.query(move |ctx| features::references::references(&ctx, &path, pos))
            .await
    }

    async fn completion(&self, params: CompletionParams) -> Result<Option<CompletionResponse>> {
        let tdp = params.text_document_position;
        let Some(path) = self.path_of(&tdp.text_document.uri).await else {
            return Ok(None);
        };
        self.client
            .log_message(MessageType::LOG, "Completions Started")
            .await;
        let timer = std::time::Instant::now();
        let pos = tdp.position;
        let res = self
            .query(move |ctx| features::completion::completion(&ctx, &path, pos))
            .await;
        self.client
            .log_message(
                MessageType::LOG,
                format!("Completions Done took {}ms", timer.elapsed().as_millis()),
            )
            .await;
        res
    }

    async fn execute_command(&self, params: ExecuteCommandParams) -> Result<Option<Value>> {
        let settings = self.settings()?;
        let root_dir = self.root()?;
        // Code-lens commands: the lens's locations, resolved now if the lens omitted them.
        let lens_locations = match commands::classify(&params.command) {
            commands::Command::FindReferences | commands::Command::ReferenceLocations => {
                match commands::lens_data(&params.arguments) {
                    Some(data) => self
                        .query(move |ctx| features::code_lens::lens_locations(&ctx, &data))
                        .await?
                        .or(Some(vec![])),
                    None => None,
                }
            }
            _ => None,
        };
        commands::execute(
            &self.client,
            &root_dir,
            &settings,
            &params.command,
            params.arguments,
            lens_locations,
        )
        .await
    }

    async fn hover(&self, params: HoverParams) -> Result<Option<Hover>> {
        let tdp = params.text_document_position_params;
        let Some(path) = self.path_of(&tdp.text_document.uri).await else {
            return Ok(None);
        };
        let pos = tdp.position;
        self.query(move |ctx| features::hover::hover(&ctx, &path, pos))
            .await
    }

    async fn prepare_call_hierarchy(
        &self,
        params: CallHierarchyPrepareParams,
    ) -> Result<Option<Vec<CallHierarchyItem>>> {
        let tdp = params.text_document_position_params;
        let Some(path) = self.path_of(&tdp.text_document.uri).await else {
            return Ok(None);
        };
        let pos = tdp.position;
        self.query(move |ctx| features::call_hierarchy::prepare(&ctx, &path, pos))
            .await
    }

    async fn incoming_calls(
        &self,
        params: CallHierarchyIncomingCallsParams,
    ) -> Result<Option<Vec<CallHierarchyIncomingCall>>> {
        self.query(move |ctx| features::call_hierarchy::incoming(&ctx, &params.item))
            .await
    }

    async fn outgoing_calls(
        &self,
        params: CallHierarchyOutgoingCallsParams,
    ) -> Result<Option<Vec<CallHierarchyOutgoingCall>>> {
        self.query(move |ctx| features::call_hierarchy::outgoing(&ctx, &params.item))
            .await
    }

    async fn document_symbol(
        &self,
        params: DocumentSymbolParams,
    ) -> Result<Option<DocumentSymbolResponse>> {
        let Some(path) = self.path_of(&params.text_document.uri).await else {
            return Ok(None);
        };
        self.query(move |ctx| features::symbols::document_symbol(&ctx, &path))
            .await
    }

    async fn symbol(
        &self,
        params: WorkspaceSymbolParams,
    ) -> Result<Option<Vec<SymbolInformation>>> {
        let query = params.query;
        self.query(move |ctx| features::symbols::workspace_symbol(&ctx, &query))
            .await
    }

    async fn rename(&self, params: RenameParams) -> Result<Option<WorkspaceEdit>> {
        let tdp = params.text_document_position;
        let Some(path) = self.path_of(&tdp.text_document.uri).await else {
            return Ok(None);
        };
        let pos = tdp.position;
        let new_name = params.new_name;
        self.query(move |ctx| features::rename::rename(&ctx, &path, pos, &new_name))
            .await
    }

    async fn code_action(&self, params: CodeActionParams) -> Result<Option<CodeActionResponse>> {
        let Some(path) = self.path_of(&params.text_document.uri).await else {
            return Ok(None);
        };
        let range = params.range;
        self.query(move |ctx| features::code_actions::code_actions(&ctx, &path, range))
            .await
    }

    async fn formatting(&self, params: DocumentFormattingParams) -> Result<Option<Vec<TextEdit>>> {
        let settings = self.settings()?;
        if !settings.formatting {
            return Ok(None);
        }
        let options = features::formatting::FormatOptions::from_settings(&settings);
        let Some(path) = self.path_of(&params.text_document.uri).await else {
            return Ok(None);
        };
        // Only open buffers are formatted, from the text the editor last sent (as in `main`).
        let Some(text) = self.open_text(&path) else {
            return Ok(None);
        };
        Ok(tokio::task::spawn_blocking(move || {
            features::formatting::format_document(&text, &options)
        })
        .await
        .map_err(|_| Error::internal_error())?)
    }

    async fn range_formatting(
        &self,
        params: DocumentRangeFormattingParams,
    ) -> Result<Option<Vec<TextEdit>>> {
        let settings = self.settings()?;
        if !settings.formatting {
            return Ok(None);
        }
        let options = features::formatting::FormatOptions::from_settings(&settings);
        let Some(path) = self.path_of(&params.text_document.uri).await else {
            return Ok(None);
        };
        let Some(text) = self.open_text(&path) else {
            return Ok(None);
        };
        let range = params.range;
        Ok(tokio::task::spawn_blocking(move || {
            features::formatting::format_range(&text, range, &options)
        })
        .await
        .map_err(|_| Error::internal_error())?)
    }

    async fn semantic_tokens_full(
        &self,
        params: SemanticTokensParams,
    ) -> Result<Option<SemanticTokensResult>> {
        let Some(path) = self.path_of(&params.text_document.uri).await else {
            return Ok(None);
        };
        let timer = std::time::Instant::now();
        let res = self
            .query(move |ctx| features::semantic_tokens::semantic_tokens_full(&ctx, &path))
            .await;
        self.client
            .log_message(
                MessageType::LOG,
                format!(
                    "Semantic Tokens Done took {}ms",
                    timer.elapsed().as_millis()
                ),
            )
            .await;
        res
    }

    async fn inlay_hint(&self, params: InlayHintParams) -> Result<Option<Vec<InlayHint>>> {
        let settings = self.settings()?;
        if !settings.inlay_hints {
            return Ok(None);
        }
        if !settings.block_transclusion {
            return Ok(None);
        }
        let Some(path) = self.path_of(&params.text_document.uri).await else {
            return Ok(None);
        };
        let range = params.range;
        let hints = self
            .query(move |ctx| features::inlay_hints::inlay_hints(&ctx, &path, range))
            .await;
        self.client
            .log_message(
                MessageType::LOG,
                format!("Recalculating inlayHints for {params:?} {hints:?}"),
            )
            .await;
        hints
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stdin_framing_passes_bytes_through() {
        let body = "{\"jsonrpc\":\"2.0\",\"method\":\"x\",\"params\":{\"t\":\"a\\nb\"}}";
        let inputs: Vec<String> = vec![
            format!("Content-Length: {}\r\n\r\n{body}", body.len()),
            format!(
                "Content-Length: {0}\r\nContent-Type: application/vscode-jsonrpc; charset=utf-8\r\n\r\n{body}content-length: {0}\r\n\r\n{body}",
                body.len()
            ),
            // no Content-Length, then a valid message
            format!("X-Junk: 1\r\n\r\nContent-Length: {}\r\n\r\n{body}", body.len()),
            // EOF inside a body and inside a header
            format!("Content-Length: {}\r\n\r\n{}", body.len(), &body[..10]),
            "Content-Len".to_string(),
            String::new(),
        ];
        for input in inputs {
            let mut r = std::io::BufReader::with_capacity(7, input.as_bytes());
            let mut out = Vec::new();
            let mut chunks = 0;
            while let Some(c) = read_message(&mut r) {
                if c.is_empty() {
                    break;
                }
                out.extend_from_slice(&c);
                chunks += 1;
                assert!(chunks < 100, "no progress on {input:?}");
            }
            assert_eq!(String::from_utf8(out).unwrap(), input);
        }
        // one chunk per message
        let two = format!(
            "Content-Length: {0}\r\n\r\n{body}Content-Length: {0}\r\n\r\n{body}",
            body.len()
        );
        let mut r = std::io::BufReader::new(two.as_bytes());
        let first = read_message(&mut r).unwrap();
        assert_eq!(first.len(), two.len() / 2);
    }

    fn settings() -> Settings {
        crate::api::settings_for(Path::new("/nonexistent-vault-root"))
    }

    #[test]
    fn indexable_matches_walk_filter() {
        let mut s = settings();
        s.excluded_folders = vec!["Archive".into()];
        let root = Path::new("/v");
        assert!(indexable(root, &s, Path::new("/v/a.md")));
        assert!(indexable(root, &s, Path::new("/v/sub/a.md")));
        assert!(indexable(root, &s, Path::new("/v/2024.01.02.md")));
        assert!(!indexable(root, &s, Path::new("/v/a.txt")));
        assert!(!indexable(root, &s, Path::new("/v/.obsidian/a.md")));
        assert!(!indexable(root, &s, Path::new("/v/.hidden.md")));
        assert!(!indexable(root, &s, Path::new("/v/logseq/a.md")));
        assert!(!indexable(root, &s, Path::new("/v/Archive/a.md")));
        // excluded_folders applies to directories only
        assert!(indexable(root, &s, Path::new("/v/Archive.md")));
        assert!(!indexable(root, &s, Path::new("/elsewhere/a.md")));
        // a hidden root is fine
        assert!(indexable(Path::new("/.v"), &s, Path::new("/.v/a.md")));
    }

    #[test]
    fn capabilities_match_main() {
        let caps = serde_json::to_value(server_capabilities(true)).unwrap();
        assert_eq!(
            caps["completionProvider"]["triggerCharacters"],
            serde_json::json!(["[", " ", "(", "#", ">"])
        );
        assert_eq!(caps["textDocumentSync"], serde_json::json!(1));
        // main's exact list (#618 added `moxide.openNote` after `moxide.referenceLocations`).
        assert_eq!(
            caps["executeCommandProvider"]["commands"],
            serde_json::json!([
                "apply_edits",
                "jump",
                "moxide.findReferences",
                "moxide.referenceLocations",
                "moxide.openNote",
                "tomorrow",
                "today",
                "yesterday",
                "last friday",
                "last saturday",
                "last sunday",
                "last monday",
                "last tuesday",
                "last wednesday",
                "last thursday",
                "next friday",
                "next saturday",
                "next sunday",
                "next monday",
                "next tuesday",
                "next wednesday",
                "next thursday",
                "friday",
                "saturday",
                "sunday",
                "monday",
                "tuesday",
                "wednesday",
                "thursday"
            ])
        );
        assert_eq!(
            caps["executeCommandProvider"]["commands"]
                .as_array()
                .unwrap()
                .len(),
            29
        );
        assert_eq!(
            caps["semanticTokensProvider"]["legend"],
            serde_json::json!({
                "tokenTypes": ["decorator", "comment"],
                "tokenModifiers": ["declaration", "deprecated"]
            })
        );
        assert_eq!(
            caps["workspace"]["fileOperations"]["didRename"]["filters"][0]["pattern"]["glob"],
            "**/*.md"
        );
        assert_eq!(caps["inlayHintProvider"], true);
        assert_eq!(caps["codeLensProvider"], serde_json::json!({}));
        assert_eq!(caps["callHierarchyProvider"], true);
        assert_eq!(caps["documentFormattingProvider"], true);
        assert_eq!(caps["documentRangeFormattingProvider"], true);

        // The whole value equals `main`'s `initialize` result at b979c1a7 (copied verbatim
        // from its src/main.rs), for both values of the `formatting` setting.
        for formatting in [true, false] {
            assert_eq!(
                serde_json::to_value(server_capabilities(formatting)).unwrap(),
                serde_json::to_value(main_capabilities(formatting)).unwrap(),
                "formatting = {formatting}"
            );
        }
        let off = serde_json::to_value(server_capabilities(false)).unwrap();
        assert!(off.get("documentFormattingProvider").is_none());
        assert!(off.get("documentRangeFormattingProvider").is_none());
    }

    /// `main`'s `ServerCapabilities` literal from `initialize` (src/main.rs at b979c1a7).
    fn main_capabilities(formatting: bool) -> ServerCapabilities {
        let file_op_reg = FileOperationRegistrationOptions {
            filters: std::iter::once(FileOperationFilter {
                pattern: FileOperationPattern {
                    options: None,
                    glob: "**/*.md".into(),
                    matches: None,
                },
                ..Default::default()
            })
            .collect(),
        };
        ServerCapabilities {
            text_document_sync: Some(TextDocumentSyncCapability::Kind(TextDocumentSyncKind::FULL)),
            completion_provider: Some(CompletionOptions {
                resolve_provider: Some(false),
                trigger_characters: Some(vec![
                    "[".into(),
                    " ".into(),
                    "(".into(),
                    "#".into(),
                    ">".into(),
                ]),
                work_done_progress_options: Default::default(),
                all_commit_characters: None,
                completion_item: None,
            }),
            inlay_hint_provider: Some(OneOf::Left(true)),
            definition_provider: Some(OneOf::Left(true)),
            references_provider: Some(OneOf::Left(true)),
            call_hierarchy_provider: Some(CallHierarchyServerCapability::Simple(true)),
            rename_provider: Some(OneOf::Left(true)),
            hover_provider: Some(HoverProviderCapability::Simple(true)),
            document_symbol_provider: Some(OneOf::Left(true)),
            workspace_symbol_provider: Some(OneOf::Left(true)),
            code_action_provider: Some(CodeActionProviderCapability::Simple(true)),
            document_formatting_provider: formatting.then_some(OneOf::Left(true)),
            document_range_formatting_provider: formatting.then_some(OneOf::Left(true)),
            workspace: Some(WorkspaceServerCapabilities {
                file_operations: Some(WorkspaceFileOperationsServerCapabilities {
                    did_create: Some(file_op_reg.clone()),
                    did_rename: Some(file_op_reg.clone()),
                    did_delete: Some(file_op_reg.clone()),
                    ..Default::default()
                }),
                ..Default::default()
            }),
            code_lens_provider: Some(CodeLensOptions {
                resolve_provider: None,
            }),
            execute_command_provider: Some(ExecuteCommandOptions {
                commands: vec![
                    "apply_edits".into(),
                    "jump".into(),
                    "moxide.findReferences".into(),
                    "moxide.referenceLocations".into(),
                    "moxide.openNote".into(),
                    "tomorrow".into(),
                    "today".into(),
                    "yesterday".into(),
                    "last friday".into(),
                    "last saturday".into(),
                    "last sunday".into(),
                    "last monday".into(),
                    "last tuesday".into(),
                    "last wednesday".into(),
                    "last thursday".into(),
                    "next friday".into(),
                    "next saturday".into(),
                    "next sunday".into(),
                    "next monday".into(),
                    "next tuesday".into(),
                    "next wednesday".into(),
                    "next thursday".into(),
                    "friday".into(),
                    "saturday".into(),
                    "sunday".into(),
                    "monday".into(),
                    "tuesday".into(),
                    "wednesday".into(),
                    "thursday".into(),
                ],
                ..Default::default()
            }),
            semantic_tokens_provider: Some(
                SemanticTokensServerCapabilities::SemanticTokensOptions(SemanticTokensOptions {
                    full: Some(SemanticTokensFullOptions::Bool(true)),
                    range: Some(false),
                    legend: SemanticTokensLegend {
                        token_types: vec![SemanticTokenType::DECORATOR, SemanticTokenType::COMMENT],
                        token_modifiers: vec![
                            SemanticTokenModifier::DECLARATION,
                            SemanticTokenModifier::DEPRECATED,
                        ],
                    },
                    ..Default::default()
                }),
            ),
            ..Default::default()
        }
    }
}
