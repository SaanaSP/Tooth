//! Language server: run with `Tooth lsp`.

use std::collections::HashMap;
use std::error::Error;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::time::Duration;

use lsp_server::{Connection, ErrorCode, Message, Notification, Response};
use lsp_types::{
    CompletionItem, CompletionItemKind, CompletionOptions, CompletionParams,
    Diagnostic, DidChangeTextDocumentParams, DidCloseTextDocumentParams,
    DidOpenTextDocumentParams, Position, PublishDiagnosticsParams, Range, ServerCapabilities,
    TextDocumentSyncCapability, TextDocumentSyncKind, Url,
};

use crate::complete::{self, Kind};
use crate::project;

/// How long you have to stop typing before errors show up.
const DELAY: Duration = Duration::from_millis(800);

type Result<T = ()> = std::result::Result<T, Box<dyn Error + Send + Sync>>;

#[derive(Default)]
struct State {
    /// Text of open editor buffers.
    unsaved: HashMap<PathBuf, String>,
    uris: HashMap<PathBuf, Url>,
    /// Files currently showing errors.
    shown: Vec<Url>,
    /// An edited file waiting to be checked.
    pending: Option<PathBuf>,
}

pub fn run() -> Result {
    let (connection, io_threads) = Connection::stdio();
    let capabilities = ServerCapabilities {
        text_document_sync: Some(TextDocumentSyncCapability::Kind(TextDocumentSyncKind::FULL)),
        completion_provider: Some(CompletionOptions::default()),
        ..Default::default()
    };
    connection.initialize(serde_json::to_value(capabilities)?)?;

    let mut state = State::default();
    loop {
        let message = if state.pending.is_some() {
            match connection.receiver.recv_timeout(DELAY) {
                Ok(message) => message,
                Err(e) if e.is_timeout() => {
                    if let Some(path) = state.pending.take() {
                        check(&connection, &mut state, &path)?;
                    }
                    continue;
                }
                Err(_) => break,
            }
        } else {
            let Ok(message) = connection.receiver.recv() else { break };
            message
        };
        match message {
            Message::Request(request) => {
                if connection.handle_shutdown(&request)? {
                    break;
                }
                let response = if request.method == "textDocument/completion" {
                    let params: CompletionParams = serde_json::from_value(request.params)?;
                    Response::new_ok(request.id, completions(&state, params))
                } else {
                    let code = ErrorCode::MethodNotFound as i32;
                    Response::new_err(request.id, code, "not supported yet".into())
                };
                connection.sender.send(response.into())?;
            }
            Message::Notification(note) => handle(&mut state, note)?,
            Message::Response(_) => {}
        }
    }
    drop(connection);
    io_threads.join()?;
    Ok(())
}

fn completions(state: &State, params: CompletionParams) -> Vec<CompletionItem> {
    let place = params.text_document_position;
    let path = place.text_document.uri.to_file_path().ok();
    let Some(text) = path.and_then(|p| state.unsaved.get(&p)) else { return Vec::new() };
    let (line, column) = (place.position.line as usize, place.position.character as usize);
    complete::complete(text, line, column)
        .into_iter()
        .map(|(label, kind)| {
            let kind = match kind {
                Kind::Keyword => CompletionItemKind::KEYWORD,
                Kind::Name => CompletionItemKind::VARIABLE,
            };
            CompletionItem { label, kind: Some(kind), ..Default::default() }
        })
        .collect()
}

fn handle(state: &mut State, note: Notification) -> Result {
    let (uri, text) = match note.method.as_str() {
        "textDocument/didOpen" => {
            let p: DidOpenTextDocumentParams = serde_json::from_value(note.params)?;
            (p.text_document.uri, Some(p.text_document.text))
        }
        "textDocument/didChange" => {
            let mut p: DidChangeTextDocumentParams = serde_json::from_value(note.params)?;
            // FULL sync: the last change holds the whole file.
            (p.text_document.uri, p.content_changes.pop().map(|c| c.text))
        }
        "textDocument/didClose" => {
            let p: DidCloseTextDocumentParams = serde_json::from_value(note.params)?;
            (p.text_document.uri, None)
        }
        _ => return Ok(()),
    };
    let Ok(path) = uri.to_file_path() else { return Ok(()) };
    match text {
        Some(text) => {
            state.unsaved.insert(path.clone(), text);
            state.uris.insert(path.clone(), uri);
        }
        None => {
            state.unsaved.remove(&path);
            state.uris.remove(&path);
        }
    }
    state.pending = Some(path);
    Ok(())
}

fn check(connection: &Connection, state: &mut State, edited: &Path) -> Result {
    // The project root is the folder that holds `src`.
    let src = edited.ancestors().find(|p| p.file_name().is_some_and(|n| n == "src"));
    let Some(root) = src.and_then(Path::parent) else { return Ok(()) };

    // A compiler panic on half-typed code shouldn't kill the server.
    let result = catch_unwind(AssertUnwindSafe(|| project::compile(root, &state.unsaved)));

    for old in state.shown.drain(..) {
        publish(connection, old, Vec::new())?;
    }
    let Ok(Err(error)) = result else { return Ok(()) };

    let path = error.path.unwrap_or_else(|| edited.to_path_buf());
    let mut places = vec![(path, error.span)];
    places.extend(error.other.map(|(path, span)| (path, Some(span))));

    // Publishing replaces a file's whole list, so group by file first.
    let mut by_file: HashMap<Url, Vec<Diagnostic>> = HashMap::new();
    for (path, span) in places {
        let text = match state.unsaved.get(&path) {
            Some(text) => text.clone(),
            None => std::fs::read_to_string(&path).unwrap_or_default(),
        };
        let range = match span {
            Some(span) => Range::new(position(&text, span.start), position(&text, span.end)),
            None => Range::new(Position::new(0, 0), Position::new(0, 1)),
        };
        let uri = state.uris.get(&path).cloned().or_else(|| Url::from_file_path(&path).ok());
        if let Some(uri) = uri {
            let diagnostic = Diagnostic::new_simple(range, error.message.clone());
            by_file.entry(uri).or_default().push(diagnostic);
        }
    }
    for (uri, diagnostics) in by_file {
        publish(connection, uri.clone(), diagnostics)?;
        state.shown.push(uri);
    }
    Ok(())
}

fn publish(connection: &Connection, uri: Url, diagnostics: Vec<Diagnostic>) -> Result {
    let params = PublishDiagnosticsParams::new(uri, diagnostics, None);
    let note = Notification::new("textDocument/publishDiagnostics".into(), params);
    connection.sender.send(note.into())?;
    Ok(())
}

/// Byte offset to zero-based line and UTF-16 column.
fn position(src: &str, offset: u32) -> Position {
    let before = src.get(..offset as usize).unwrap_or(src);
    let line = before.matches('\n').count() as u32;
    let line_start = before.rfind('\n').map_or(0, |i| i + 1);
    let column = before[line_start..].encode_utf16().count() as u32;
    Position::new(line, column)
}
