//! Runs a `.thx` script. It's compiled into a temporary folder, which is deleted afterwards.

use std::collections::{BTreeSet, HashSet};
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::lexer::Lexer;
use crate::parser::{emit_extensions, emit_module, Module, Parser, Project, Stmt};
use crate::project::located;

const EXTENSION: &str = "thx";
/// What the parser calls the script's one module.
const MODULE: &str = "__main__";

/// A generated file: its name and its Python source.
type Output = (&'static str, String);

/// Compile the script at `path` and run it. Returns the script's exit code.
pub fn run(path: &Path, args: &[OsString]) -> Result<i32, String> {
    if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case(EXTENSION)) {
        return Err(format!("{}: not a .{EXTENSION} script", path.display()));
    }
    let text = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    // Some Windows editors start the file with a byte order mark.
    let files = compile(path, text.trim_start_matches('\u{feff}'))?;

    let dir = temp_dir()?;
    let result = execute(&dir, &files, args);
    let _ = fs::remove_dir_all(&dir);
    result
}

fn compile(path: &Path, text: &str) -> Result<Vec<Output>, String> {
    let tokens = Lexer::new(text).tokenise();
    // `x.name` is only read as an extension call if `name` is known beforehand.
    let methods: HashSet<String> = tokens
        .windows(4)
        .filter(|w| w[0].text(text) == "fn" && w[2].text(text) == ".")
        .map(|w| w[3].text(text).to_string())
        .collect();

    let mut project = Project::default();
    project.modules.entry(MODULE.to_string()).or_default();
    project.module = MODULE.to_string();

    let mut parser = Parser::new(text, tokens);
    parser.project = project;
    parser.extensions = methods.clone();
    let body = parser.script().map_err(|e| located(path, text, e))?;

    // Two definitions for one type would silently replace each other.
    let mut extended = HashSet::new();
    for stmt in &body {
        if let Stmt::Extension { target, method, .. } = stmt {
            if !extended.insert(format!("{target:?}.{method}")) {
                let path = path.display();
                return Err(format!("{path}: `{method}` is defined twice for the same type"));
            }
        }
    }

    let extensions = parser.extensions.iter().cloned().collect();
    let code = emit_module(&Module { name: None, body, extensions });
    let mut files = vec![("__main__.py", code)];
    if !methods.is_empty() {
        let names: BTreeSet<&str> = methods.iter().map(String::as_str).collect();
        files.push(("__extensions.py", emit_extensions(&names)));
    }
    Ok(files)
}

/// A new, empty folder under the system's temporary folder.
fn temp_dir() -> Result<PathBuf, String> {
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let dir = std::env::temp_dir().join(format!("tooth-{}-{stamp}", std::process::id()));
    fs::create_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    Ok(dir)
}

/// Python runs in the current folder, so relative paths in the script work as expected.
fn execute(dir: &Path, files: &[Output], args: &[OsString]) -> Result<i32, String> {
    for (name, code) in files {
        let path = dir.join(name);
        fs::write(&path, code).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    let status = Command::new("python")
        .arg(dir)
        .args(args)
        .status()
        .map_err(|e| format!("couldn't start Python: {e}"))?;
    Ok(status.code().unwrap_or(1))
}
