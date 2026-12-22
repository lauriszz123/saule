//! tower-lsp `LanguageServer` implementation: document cache + diagnostic
//! publishing on open / change, plus full-document and range formatting.
//!
//! Pipeline per document: lex → parse → semantic::analyze_with_seed
//! (seeded from `import` statements so imported class/method signatures
//! resolve) → typeck::check. All diagnostics from a single pass are
//! batched into one `publishDiagnostics` notification per file.
//!
//! ## Thread safety
//!
//! `saule-semantic` and `saule-typeck` share a thread-local registry,
//! installed by `analyze` and consulted by `check`. To keep that
//! invariant intact under concurrent LSP requests we serialize the whole
//! `analyze → check` window behind an async mutex.
//!
//! The handler implementations live in submodules: [`diagnostics`] for
//! the analyse → publish pipeline, [`format`] for formatting,
//! [`hover`] for hover, and [`nav`] for goto-definition / references.

//!
//! Without the `server` feature only the editor-independent engines are
//! compiled — completion and signature help — which is what the web
//! playground links. Everything that needs a `Backend` is gated.

pub(crate) mod completion;
#[cfg(feature = "server")]
mod diagnostics;
#[cfg(feature = "server")]
mod format;
#[cfg(feature = "server")]
mod highlight;
#[cfg(feature = "server")]
mod hover;
#[cfg(feature = "server")]
mod inlay;
mod native_names;
#[cfg(feature = "server")]
mod nav;
mod sighelp;
#[cfg(feature = "server")]
mod lens;
#[cfg(feature = "server")]
mod symbols;

#[cfg(feature = "server")]
use std::collections::HashSet;
#[cfg(feature = "server")]
use std::path::{Path, PathBuf};

#[cfg(feature = "server")]
use dashmap::DashMap;
#[cfg(feature = "server")]
use tokio::sync::Mutex;
#[cfg(feature = "server")]
use tower_lsp_server::jsonrpc::Result;
#[cfg(feature = "server")]
use tower_lsp_server::ls_types::{
    DidChangeTextDocumentParams, DidChangeWatchedFilesParams,
    DidChangeWatchedFilesRegistrationOptions, DidCloseTextDocumentParams,
    DidOpenTextDocumentParams, DidSaveTextDocumentParams, DocumentFormattingParams,
    DocumentHighlight, DocumentHighlightParams, DocumentRangeFormattingParams,
    DocumentSymbolParams, DocumentSymbolResponse, FileChangeType, FileSystemWatcher, GlobPattern,
    GotoDefinitionParams, GotoDefinitionResponse, Hover, HoverParams, HoverProviderCapability,
    InitializeParams, InitializeResult, InitializedParams, InlayHint, InlayHintParams, Location,
    MessageType, OneOf, ReferenceParams, Registration, SaveOptions, ServerCapabilities, ServerInfo,
    SignatureHelp, SignatureHelpOptions, SignatureHelpParams, TextDocumentSyncCapability,
    TextDocumentSyncKind, TextDocumentSyncOptions, TextDocumentSyncSaveOptions, TextEdit, Uri,
};
#[cfg(feature = "server")]
use tower_lsp_server::{Client, LanguageServer};

pub use completion::complete;

/// Per-document state: the latest source we've been told about plus the
/// client's version counter. Stored verbatim so any part of the pipeline
/// (diagnostics today, formatting / hover later) can re-run against the
/// authoritative text without re-reading from disk or trusting whatever
/// snapshot the request happens to carry.
#[cfg(feature = "server")]
pub(crate) struct Document {
    pub(crate) source: String,
    pub(crate) version: i32,
    /// The checker's types from the last time this document was checked,
    /// for whichever text that was (see [`crate::checked`]).
    pub(crate) checked: Option<std::sync::Arc<crate::checked::CheckedTypes>>,
}

#[cfg(feature = "server")]
pub struct Backend {
    pub(crate) client: Client,
    /// Open documents, keyed by URI string. `DashMap` lets independent
    /// per-file operations interleave without a global lock.
    pub(crate) docs: DashMap<String, Document>,
    /// The URI each open file was opened under, by canonical path.
    ///
    /// A URI rebuilt from a path is not always the one the client sent: VS Code
    /// on Windows writes `file:///c%3A/...` where [`path_to_uri`] gives
    /// `file:///C:/...`. Anything reaching an open file by way of its path, as
    /// refreshing an importer does, has to come back through here to find its
    /// buffer and to answer under the name the editor knows it by.
    pub(crate) open_uris: DashMap<PathBuf, Uri>,
    /// Every `.sau` file discovered under any workspace root, whether
    /// or not it's currently open. Keyed by absolute canonical path —
    /// the same key shape we use for the import graph.
    pub(crate) workspace_files: DashMap<PathBuf, ()>,
    /// Reverse import graph: `target → set of importers`. When `target`
    /// changes we re-analyse every importer so cross-file type errors
    /// stay in sync without making the editor open every dependent.
    pub(crate) rev_imports: DashMap<PathBuf, HashSet<PathBuf>>,
    /// Workspace root directories supplied at `initialize` time. Used
    /// to locate `saule.config` and bound the recursive file scan.
    pub(crate) workspace_roots: Mutex<Vec<PathBuf>>,
    /// Cached project info (from `saule.config`) so we can re-install
    /// it on whatever tokio worker happens to be running each analysis
    /// — `saule_project` keeps the current project in thread-local state.
    pub(crate) project_info: Mutex<Option<saule_project::ProjectInfo>>,
    /// Project info per `saule.config` root, for the projects a document
    /// belongs to rather than the one the workspace root names. A
    /// repository commonly holds several — every folder under `examples/`
    /// here is its own — and `saule_project::load` re-reads the config and
    /// re-resolves every dependency, which is far too much to redo on each
    /// keystroke. Emptied whenever a `saule.config` changes.
    pub(crate) projects: DashMap<PathBuf, Option<saule_project::ProjectInfo>>,
    /// The revision each path's diagnostics were last computed at, from
    /// [`saule_db::Db::analysis_revision`].
    ///
    /// Editing a widely-imported file re-publishes every importer, because
    /// a change there really can change what they say. Usually it does not:
    /// the edit was inside a function body, and the importers' inputs come
    /// out identical. This is what lets those be skipped — the database
    /// already knows whether anything they read changed *value*, and
    /// re-running semantic analysis and typechecking on 20 files per
    /// keystroke to find out is the thing worth avoiding.
    pub(crate) analysed_at: DashMap<PathBuf, u64>,
    /// Serialises the analyze→typeck phase across all documents — the
    /// thread-local registries those passes use are global per thread,
    /// so concurrent runs would race even on different files.
    pub(crate) analysis_lock: Mutex<()>,
    /// Parse trees, import lists and import seeds, memoised against the
    /// files they were derived from.
    ///
    /// Rebuilding a seed costs ~27ms against the `UI Project` sample and
    /// every request begins with one, so without this the editor lags a
    /// keystroke behind. A `std::sync::Mutex` rather than a tokio one
    /// because no query awaits: the lock is taken and dropped inside a
    /// single synchronous call. See [`saule_db`].
    pub(crate) db: std::sync::Mutex<saule_db::Db>,
    /// Whether the client accepts a runtime `workspace/didChangeWatchedFiles`
    /// registration, captured from its `initialize` capabilities. There is
    /// no static server capability for file watching — the only way to ask
    /// for it is `client/registerCapability`, and sending that to a client
    /// that didn't advertise support is a protocol error.
    pub(crate) watched_files_dynamic: Mutex<bool>,
}

#[cfg(feature = "server")]
impl Backend {
    /// The recovered tree for `source`, using what a previous clean parse of
    /// the same document knew about it — and refreshing that knowledge when
    /// this parse is itself clean.
    ///
    /// This is what closes the gap indentation can't. A file with no
    /// indentation offers no evidence of where a forgotten `end` belonged, so
    /// every declaration below it is parsed one scope too deep and drops out
    /// of the outline. Editing history says what whitespace can't: `after`
    /// was a top-level function a keystroke ago, so the edit that buried it
    /// was a deleted `end`, not a restructuring.
    ///
    /// Only a clean parse updates the shape. Learning from a recovered tree
    /// would feed the repair's own guesses back into it, and a wrong guess
    /// would then reinforce itself for the rest of the session.
    pub(crate) fn syntax(&self, uri: &Uri, source: &str) -> saule_ast::Module {
        self.parsed(uri, source).module.clone()
    }

    /// [`Self::syntax`], keeping the diagnostics as well as the tree.
    ///
    /// Both the tree and the shape memory live in [`saule_db::Db`], so a
    /// handler that asks twice on one keystroke — Neovim fires `didChange`,
    /// completion, signature help and inlay hints together — parses once.
    pub(crate) fn parsed(&self, uri: &Uri, source: &str) -> std::sync::Arc<saule_db::Parsed> {
        match uri_to_path(uri).and_then(|p| canonical(&p)) {
            Some(abs) => {
                let open = self.docs.contains_key(uri.as_str());
                self.with_db(|db| {
                    // Text read off the disk is not a buffer. Installing it as
                    // one would pin the file at that text: the overlay outranks
                    // the disk, so a later checkout would go unseen by every
                    // file importing this one.
                    if !open {
                        db.clear_overlay(&abs);
                        if db.text(&abs).as_deref() != Some(source) {
                            db.file_changed(&abs);
                        }
                        if db.text(&abs).as_deref() == Some(source) {
                            return db.parsed(&abs);
                        }
                    }
                    // The buffer the request carries is the authority; teach
                    // it to the database before asking, so every other query
                    // in this request sees the same text.
                    db.set_overlay(&abs, source.to_string());
                    db.parsed(&abs)
                })
            }
            // An `untitled:` buffer has no path to key on. Parsed every
            // time, which is the right trade for a file with no identity.
            None => std::sync::Arc::new(self.with_db(|db| db.parse_anonymous(source))),
        }
    }

    /// Run `f` against the analysis database.
    ///
    /// The lock is held for the duration of one query and never across an
    /// `await`. Serialising here costs nothing that was not already
    /// serialised: `saule-semantic` and `saule-typeck` keep their registries
    /// in thread-local storage, so the analysis these queries feed has
    /// always run one at a time.
    pub(crate) fn with_db<R>(&self, f: impl FnOnce(&mut saule_db::Db) -> R) -> R {
        let mut db = self.db.lock().unwrap_or_else(|e| e.into_inner());
        f(&mut db)
    }
}

#[cfg(feature = "server")]
impl Backend {
    /// The import seed for `module`: what its imports bring into scope.
    ///
    /// Every feature handler needs this before it can answer anything, and
    /// it is the single most expensive step in a request by two orders of
    /// magnitude. [`saule_db::Db::seed`] is what makes paying for it once
    /// per *import graph change* rather than once per keystroke correct
    /// rather than hopeful.
    ///
    /// `uri` identifies the importing document; `dir` is the directory
    /// import paths resolve against.
    pub(crate) fn import_seed(
        &self,
        uri: &Uri,
        module: &saule_ast::Module,
        dir: &Path,
    ) -> saule_semantic::ModuleSeed {
        let doc_path = uri_to_path(uri);
        self.import_seed_at(doc_path.as_deref(), module, dir)
    }

    /// [`Backend::import_seed`] for callers that already hold the
    /// document's path rather than its URI.
    ///
    /// The path is canonicalised here so every entry point agrees on the
    /// key — otherwise the same file gets two entries and neither sees the
    /// other's invalidation.
    pub(crate) fn import_seed_at(
        &self,
        doc_path: Option<&Path>,
        module: &saule_ast::Module,
        dir: &Path,
    ) -> saule_semantic::ModuleSeed {
        match doc_path.map(|p| canonical(p).unwrap_or_else(|| p.to_path_buf())) {
            Some(abs) => (*self.with_db(|db| db.seed(&abs))).clone(),
            // No path to key on (an unsaved buffer with no file URI), so
            // there is nothing to cache under. Walked fresh, which is rare
            // enough to be free.
            None => self.with_db(|db| db.seed_of(module, dir)),
        }
    }

    /// Ask the client to watch every `.sau` file and `saule.config` in
    /// the workspace and report changes made outside the editor.
    ///
    /// Best-effort by design: a client that never advertised dynamic
    /// registration is skipped, and a client that rejects the request is
    /// logged rather than treated as fatal. Everything degrades to the
    /// pre-watcher behaviour — stale until the file is opened — which is
    /// where the server was before this existed.
    async fn register_file_watchers(&self) {
        if !*self.watched_files_dynamic.lock().await {
            self.client
                .log_message(
                    MessageType::INFO,
                    "client does not support file watching; \
                     changes made outside the editor need a reopen to be seen",
                )
                .await;
            return;
        }

        let watchers = ["**/*.sau", "**/saule.config"]
            .into_iter()
            .map(|glob| FileSystemWatcher {
                glob_pattern: GlobPattern::String(glob.to_string()),
                // `None` means create + change + delete; all three matter
                // here, and for different reasons. See
                // `did_change_watched_files`.
                kind: None,
            })
            .collect();

        let options = DidChangeWatchedFilesRegistrationOptions { watchers };
        let Ok(register_options) = serde_json::to_value(options) else {
            return;
        };

        if let Err(e) = self
            .client
            .register_capability(vec![Registration {
                id: "saule-watched-files".to_string(),
                method: "workspace/didChangeWatchedFiles".to_string(),
                register_options: Some(register_options),
            }])
            .await
        {
            self.client
                .log_message(
                    MessageType::WARNING,
                    format!("file watch registration: {e}"),
                )
                .await;
        }
    }

    /// Install the project that *`dir` itself* belongs to, on whatever tokio
    /// worker this request landed on — `saule_project` keeps the current
    /// project in thread-local state, so every entry point has to do this.
    ///
    /// The config is found by walking up from the file, not from the
    /// workspace root. A repository is very often not a single Saule
    /// project: open this one at its root and `examples/UI Project` has no
    /// config above it, so `from "uikit" import *` resolves to nothing and
    /// every name that package brings in — `App`, `Theme`, `Scene` — is
    /// missing from completion, hover and go-to-definition alike.
    ///
    /// The workspace project remains the fallback, for a file that sits
    /// outside any project of its own.
    pub(crate) async fn install_project_for(&self, dir: Option<&Path>) {
        if let Some(root) = dir.and_then(saule_project::find_root) {
            let info = match self.projects.get(&root) {
                Some(cached) => cached.clone(),
                None => {
                    let loaded = saule_project::load(&root);
                    self.projects.insert(root.clone(), loaded.clone());
                    loaded
                }
            };
            if let Some(mut info) = info {
                // A test, and a helper beside the tests, imports from
                // `tests/` as `saule test` lets it (`tests/support/...`).
                // Only there: the program itself cannot reach the tests.
                let tests = root.join("tests");
                let tests = std::fs::canonicalize(&tests).unwrap_or(tests);
                let within = dir
                    .map(|d| std::fs::canonicalize(d).unwrap_or_else(|_| d.to_path_buf()))
                    .is_some_and(|d| d.starts_with(&tests));
                if within && tests.is_dir() && !info.src_dirs.contains(&tests) {
                    info.src_dirs.push(tests);
                }
                saule_project::set(info);
                return;
            }
        }
        match self.project_info.lock().await.clone() {
            Some(info) => saule_project::set(info),
            // Whatever this worker was left holding belongs to another
            // file's project; resolving against it would be worse than
            // resolving against nothing.
            None => saule_project::clear(),
        }
    }

    /// Re-read `saule.config` from the workspace roots.
    ///
    /// The config names the source directories imports resolve against,
    /// so a stale copy silently misroutes every cross-file lookup.
    async fn reload_project_info(&self) {
        // Every per-document project was resolved against a config that has
        // just changed — including which dependencies exist at all.
        self.projects.clear();
        let roots: Vec<PathBuf> = self.workspace_roots.lock().await.clone();
        for root in &roots {
            if let Some(project_root) = saule_project::find_root(root)
                && let Some(info) = saule_project::load(&project_root)
            {
                *self.project_info.lock().await = Some(info);
                return;
            }
        }
        // Config removed — drop what we had rather than keep resolving
        // against directories that are no longer declared.
        *self.project_info.lock().await = None;
    }

    pub fn new(client: Client) -> Self {
        Self {
            client,
            docs: DashMap::new(),
            open_uris: DashMap::new(),
            workspace_files: DashMap::new(),
            rev_imports: DashMap::new(),
            workspace_roots: Mutex::new(Vec::new()),
            project_info: Mutex::new(None),
            projects: DashMap::new(),
            analysed_at: DashMap::new(),
            analysis_lock: Mutex::new(()),
            db: std::sync::Mutex::new(saule_db::Db::new()),
            watched_files_dynamic: Mutex::new(false),
        }
    }
}

#[cfg(feature = "server")]
impl LanguageServer for Backend {
    async fn initialize(&self, params: InitializeParams) -> Result<InitializeResult> {
        // Capture every workspace root the client advertised so the
        // initial scan knows what to walk. Fall back to the deprecated
        // `root_uri` when no folders are provided (older clients).
        let mut roots: Vec<PathBuf> = Vec::new();
        if let Some(folders) = params.workspace_folders {
            for folder in folders {
                if let Some(p) = uri_to_path(&folder.uri) {
                    roots.push(p);
                }
            }
        }
        #[allow(deprecated)]
        if roots.is_empty()
            && let Some(root_uri) = params.root_uri
            && let Some(p) = uri_to_path(&root_uri)
        {
            roots.push(p);
        }
        *self.workspace_roots.lock().await = roots;

        // File watching has no static capability — it is requested at
        // runtime from `initialized`, and only from clients that said
        // they'd accept the registration.
        *self.watched_files_dynamic.lock().await = params
            .capabilities
            .workspace
            .as_ref()
            .and_then(|w| w.did_change_watched_files.as_ref())
            .and_then(|f| f.dynamic_registration)
            .unwrap_or(false);

        Ok(InitializeResult {
            capabilities: ServerCapabilities {
                // Full sync + explicit save notifications so editors that
                // batch / debounce `didChange` still trigger a refresh on
                // `:w`. We don't need the document text on save (we
                // already have the latest from `didChange`).
                text_document_sync: Some(TextDocumentSyncCapability::Options(
                    TextDocumentSyncOptions {
                        open_close: Some(true),
                        change: Some(TextDocumentSyncKind::FULL),
                        save: Some(TextDocumentSyncSaveOptions::SaveOptions(SaveOptions {
                            include_text: Some(false),
                        })),
                        ..Default::default()
                    },
                )),
                document_formatting_provider: Some(OneOf::Left(true)),
                document_range_formatting_provider: Some(OneOf::Left(true)),
                hover_provider: Some(HoverProviderCapability::Simple(true)),
                definition_provider: Some(OneOf::Left(true)),
                references_provider: Some(OneOf::Left(true)),
                document_highlight_provider: Some(OneOf::Left(true)),
                document_symbol_provider: Some(OneOf::Left(true)),
                // "Run" over each test (`lens.rs`).
                code_lens_provider: Some(tower_lsp_server::ls_types::CodeLensOptions {
                    resolve_provider: Some(false),
                }),
                inlay_hint_provider: Some(tower_lsp_server::ls_types::OneOf::Left(true)),
                completion_provider: Some(tower_lsp_server::ls_types::CompletionOptions {
                    // `.` opens member completion; the rest re-trigger after
                    // a type annotation or a new argument.
                    trigger_characters: Some(vec![
                        ".".to_string(),
                        ":".to_string(),
                        ">".to_string(),
                    ]),
                    resolve_provider: Some(false),
                    ..Default::default()
                }),
                signature_help_provider: Some(SignatureHelpOptions {
                    // `(` opens the popup, `,` and `:` (named-arg key
                    // separator) move between slots.
                    trigger_characters: Some(vec![
                        "(".to_string(),
                        ",".to_string(),
                        ":".to_string(),
                    ]),
                    // Trigger characters only fire while the popup is
                    // *closed*; once it's open the client re-queries only
                    // on a retrigger character. So every trigger has to
                    // appear here too, or a nested call never updates the
                    // popup — typing `f(g(` left it stuck on `f`, since
                    // the second `(` arrived with the popup already open.
                    // `)` is here for the way back out: closing `g(...)`
                    // puts the caret in `f`'s argument list again.
                    retrigger_characters: Some(vec![
                        "(".to_string(),
                        ")".to_string(),
                        ",".to_string(),
                        ":".to_string(),
                    ]),
                    work_done_progress_options: Default::default(),
                }),
                ..Default::default()
            },
            server_info: Some(ServerInfo {
                name: "saule-lsp".to_string(),
                version: Some(saule_version::FULL.to_string()),
            }),
            // clangd's extension; positions are UTF-16, the protocol's default.
            offset_encoding: None,
        })
    }

    async fn initialized(&self, _: InitializedParams) {
        self.client
            .log_message(MessageType::INFO, "saule-lsp ready")
            .await;
        self.register_file_watchers().await;
        self.initial_workspace_scan().await;
    }

    /// Files changed on disk by something other than the editor — a
    /// `git checkout`, a generator, a rename in a file tree.
    ///
    /// Two things go stale that no document notification would catch.
    /// The import seed cache keys off the files a module's import walk
    /// read, so a *newly created* file is invisible to it: the walk
    /// never read the missing file, no read set mentions it, and a
    /// previously-unresolvable `import` would keep resolving to nothing.
    /// And `workspace_files` — which decides whether a closed file still
    /// gets diagnostics — was only ever filled by the one scan at
    /// startup.
    async fn did_change_watched_files(&self, params: DidChangeWatchedFilesParams) {
        let mut structural = false;
        let mut touched: Vec<(PathBuf, Uri)> = Vec::new();

        for event in &params.changes {
            // `saule.config` decides how imports resolve at all, so a
            // change to it invalidates every cached seed and the project
            // info the resolver reads.
            if event.uri.path().as_str().ends_with("saule.config") {
                self.reload_project_info().await;
                structural = true;
                continue;
            }
            let Some(abs) = uri_to_path(&event.uri).and_then(|p| canonical(&p)) else {
                // A deleted path can't be canonicalised — it's gone. Fall
                // back to the raw path so removal still finds its entry.
                if let Some(raw) = uri_to_path(&event.uri) {
                    self.workspace_files.remove(&raw);
                    self.rev_imports.remove(&raw);
                    self.with_db(|db| db.file_changed(&raw));
                    structural = true;
                    // Its diagnostics would otherwise stay in the editor,
                    // pointing at a file that is not there.
                    self.client
                        .publish_diagnostics(event.uri.clone(), Vec::new(), None)
                        .await;
                }
                continue;
            };

            match event.typ {
                FileChangeType::CREATED => {
                    self.workspace_files.insert(abs.clone(), ());
                    structural = true;
                }
                FileChangeType::DELETED => {
                    self.workspace_files.remove(&abs);
                    self.rev_imports.remove(&abs);
                    // The file's own diagnostics would otherwise linger
                    // in the editor forever, pointing at nothing.
                    self.client
                        .publish_diagnostics(event.uri.clone(), Vec::new(), None)
                        .await;
                    structural = true;
                }
                // Content changed underneath us. Anything derived from this
                // file is stale; the file itself is re-analysed below. An
                // *open* buffer is unaffected either way — the overlay
                // serves the editor's text, not the disk's.
                _ => self.with_db(|db| db.file_changed(&abs)),
            }
            if event.typ != FileChangeType::DELETED {
                touched.push((abs, event.uri.clone()));
            }
        }

        // A file appearing or vanishing changes which imports *resolve*,
        // and resolution probes the filesystem without going through the
        // database — so no dependency edge records it. Drop the lot rather
        // than guess.
        if structural {
            self.with_db(|db| db.invalidate_all());
            self.refresh_everything().await;
            return;
        }

        for (abs, uri) in touched {
            self.refresh_path(&abs, uri).await;
            self.refresh_importers(&abs).await;
        }
    }

    async fn did_open(&self, params: DidOpenTextDocumentParams) {
        let uri = params.text_document.uri;
        // A file appearing can make a previously-unresolvable `import`
        // resolve, and resolution leaves no dependency edge behind, so
        // targeted invalidation can't see the change — drop everything.
        // Opening a file is rare enough that paying one rebuild for it is
        // free.
        self.with_db(|db| db.invalidate_all());
        self.update(uri, params.text_document.text, params.text_document.version)
            .await;
    }

    async fn did_change(&self, mut params: DidChangeTextDocumentParams) {
        let uri = params.text_document.uri;
        let version = params.text_document.version;
        // With `TextDocumentSyncKind::FULL` the client sends the entire
        // document on every change as a single content change event.
        let Some(change) = params.content_changes.pop() else {
            return;
        };
        self.update(uri, change.text, version).await;
    }

    async fn did_save(&self, params: DidSaveTextDocumentParams) {
        // We advertised `include_text = false`, so `params.text` is
        // `None` — just re-run analysis against whatever we cached from
        // the last `did_change`. This catches setups where the client
        // debounces / suppresses `did_change` between saves.
        //
        // It is also the only signal a client without file watching ever
        // sends that the disk may have moved, so what was read from there is
        // dropped too. A save is rare enough for that to be free.
        self.with_db(|db| db.invalidate_all());
        self.refresh(params.text_document.uri).await;
    }

    async fn did_close(&self, params: DidCloseTextDocumentParams) {
        let uri = params.text_document.uri;
        self.docs.remove(uri.as_str());
        if let Some(abs) = uri_to_path(&uri).and_then(|p| canonical(&p)) {
            self.open_uris.remove(&abs);
        }
        // The overlay stops answering for this path, so importers now
        // see the on-disk text instead of the buffer — a different seed.
        if let Some(abs) = uri_to_path(&uri).and_then(|p| canonical(&p)) {
            self.with_db(|db| db.clear_overlay(&abs));
        }
        // Don't clear diagnostics — the file is still part of the
        // workspace. Re-analyse from disk so the Problems pane keeps
        // showing any errors that were live when the user closed it.
        let abs = uri_to_path(&uri).and_then(|p| canonical(&p));
        if let Some(abs) = &abs
            && self.workspace_files.contains_key(abs)
        {
            self.refresh_path(abs, uri).await;
        } else {
            // File isn't tracked (untitled buffer, outside workspace) —
            // safe to clear stale diagnostics.
            self.client.publish_diagnostics(uri, Vec::new(), None).await;
        }
        // Closing without saving puts the disk's text back in front of every
        // file that imports this one.
        if let Some(abs) = &abs {
            self.refresh_importers(abs).await;
        }
    }

    async fn formatting(&self, params: DocumentFormattingParams) -> Result<Option<Vec<TextEdit>>> {
        Ok(self
            .format_document(&params.text_document.uri, &params.options)
            .await)
    }

    /// Range formatting is implemented as full-document formatting — the
    /// Saule formatter is whole-module by design, so any partial-range
    /// request just re-emits the entire file. The client merges the
    /// returned edit normally.
    async fn range_formatting(
        &self,
        params: DocumentRangeFormattingParams,
    ) -> Result<Option<Vec<TextEdit>>> {
        Ok(self
            .format_document(&params.text_document.uri, &params.options)
            .await)
    }

    async fn hover(&self, params: HoverParams) -> Result<Option<Hover>> {
        let p = params.text_document_position_params;
        Ok(self.hover_at(&p.text_document.uri, p.position).await)
    }

    async fn goto_definition(
        &self,
        params: GotoDefinitionParams,
    ) -> Result<Option<GotoDefinitionResponse>> {
        let p = params.text_document_position_params;
        let locs = self.definitions_at(&p.text_document.uri, p.position).await;
        if locs.is_empty() {
            return Ok(None);
        }
        Ok(Some(GotoDefinitionResponse::Array(locs)))
    }

    async fn references(&self, params: ReferenceParams) -> Result<Option<Vec<Location>>> {
        let p = params.text_document_position;
        let include_def = params.context.include_declaration;
        let locs = self
            .references_at(&p.text_document.uri, p.position, include_def)
            .await;
        if locs.is_empty() {
            return Ok(None);
        }
        Ok(Some(locs))
    }

    async fn document_highlight(
        &self,
        params: DocumentHighlightParams,
    ) -> Result<Option<Vec<DocumentHighlight>>> {
        let p = params.text_document_position_params;
        let hls = self.highlights_at(&p.text_document.uri, p.position).await;
        if hls.is_empty() {
            return Ok(None);
        }
        Ok(Some(hls))
    }

    async fn document_symbol(
        &self,
        params: DocumentSymbolParams,
    ) -> Result<Option<DocumentSymbolResponse>> {
        Ok(self
            .document_symbols(&params.text_document.uri)
            .await
            .map(DocumentSymbolResponse::Nested))
    }

    async fn code_lens(
        &self,
        params: tower_lsp_server::ls_types::CodeLensParams,
    ) -> Result<Option<Vec<tower_lsp_server::ls_types::CodeLens>>> {
        Ok(self.code_lenses(&params.text_document.uri).await)
    }

    async fn inlay_hint(&self, params: InlayHintParams) -> Result<Option<Vec<InlayHint>>> {
        Ok(Some(self.inlay_hints(&params.text_document.uri).await))
    }

    async fn completion(
        &self,
        params: tower_lsp_server::ls_types::CompletionParams,
    ) -> Result<Option<tower_lsp_server::ls_types::CompletionResponse>> {
        let p = params.text_document_position;
        Ok(self.completion_at(&p.text_document.uri, p.position).await)
    }

    async fn signature_help(&self, params: SignatureHelpParams) -> Result<Option<SignatureHelp>> {
        let p = params.text_document_position_params;
        let help = self
            .signature_help_at(&p.text_document.uri, p.position)
            .await;
        // Never hand back a longer signature list than the popup was
        // opened with — IntelliJ indexes its existing rows by it.
        let prev = params
            .context
            .as_ref()
            .and_then(|c| c.active_signature_help.as_ref());
        let help = match (help, prev) {
            (Some(fresh), Some(prev)) => Some(sighelp::reconcile_with_client(fresh, prev)),
            (help, _) => help,
        };
        self.trace_signature_help(&p.text_document.uri, p.position, &help)
            .await;
        Ok(help)
    }

    async fn shutdown(&self) -> Result<()> {
        Ok(())
    }
}

/// Canonicalise a path, falling back to the input on failure. Used as
/// the stable key shape for `workspace_files` and `rev_imports` so the
/// same file referenced via different relative spellings hashes equally.
#[cfg(feature = "server")]
pub(crate) fn canonical(p: &Path) -> Option<PathBuf> {
    std::fs::canonicalize(p).ok()
}

/// Convert an absolute file path to a `file://` URI suitable for
/// `publishDiagnostics`. Returns `None` if the path isn't absolute or
/// contains invalid UTF-8 the URI crate rejects.
#[cfg(feature = "server")]
pub(crate) fn path_to_uri(p: &Path) -> Option<Uri> {
    Uri::from_file_path(p)
}

/// The file a `file://` URI names. `None` for any other scheme, such as an
/// unsaved buffer's `untitled:`: `Uri::to_file_path` does not look at the
/// scheme.
#[cfg(feature = "server")]
pub(crate) fn uri_to_path(uri: &Uri) -> Option<PathBuf> {
    if !uri.scheme().as_str().eq_ignore_ascii_case("file") {
        return None;
    }
    uri.to_file_path().map(std::borrow::Cow::into_owned)
}

#[cfg(all(test, feature = "server"))]
mod uri_tests {
    use super::*;

    #[test]
    fn a_file_uri_is_its_path_and_back() {
        let dir = std::env::temp_dir();
        let uri = path_to_uri(&dir).expect("an absolute path has a URI");
        assert_eq!(uri_to_path(&uri), Some(dir));
    }

    #[test]
    fn an_unsaved_buffer_has_no_path() {
        let uri: Uri = "untitled:Untitled-1".parse().unwrap();
        assert_eq!(uri_to_path(&uri), None);
    }
}
