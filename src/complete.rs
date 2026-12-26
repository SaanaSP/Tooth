//! Completions. Works from indentation, so half-typed code is fine.
//! The keyword rules mirror `parser.rs`. Comments are assumed to start with `#`.

use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Keyword,
    Name,
}

/// A line that may have an indented body under it.
#[derive(Default)]
struct Block {
    indent: usize,
    opener: &'static str,
    names: Vec<String>,
    /// Constructor arguments without `let`: only `init` sees them.
    ctor: Vec<String>,
}

fn is_ident(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn words(code: &str) -> Vec<&str> {
    code.split(|c| !is_ident(c)).filter(|w| !w.is_empty()).collect()
}

/// The line without its comment, and whether its end is inside a string or comment.
fn strip(line: &str) -> (&str, bool) {
    let (mut quote, mut escaped) = (None, false);
    for (i, c) in line.char_indices() {
        match quote {
            Some(q) => {
                if !escaped && c == q {
                    quote = None;
                }
                escaped = !escaped && c == '\\';
            }
            None if c == '"' || c == '\'' => quote = Some(c),
            None if c == '#' => return (&line[..i], true),
            None => {}
        }
    }
    (line, quote.is_some())
}

/// What's inside the first pair of parentheses, split at commas.
fn params(code: &str) -> Vec<&str> {
    let Some(open) = code.find('(') else { return Vec::new() };
    let inside = &code[open + 1..];
    let mut depth = 0;
    let end = inside.find(|c| {
        match c {
            '(' => depth += 1,
            ')' if depth == 0 => return true,
            ')' => depth -= 1,
            _ => {}
        }
        false
    });
    inside[..end.unwrap_or(inside.len())].split(',').map(str::trim).filter(|p| !p.is_empty()).collect()
}

fn first_word(text: &str) -> String {
    words(text).first().map_or(String::new(), |w| w.to_string())
}

/// Parameters of a trailing block, as in `items.each a, b`.
fn block_params(code: &str) -> Vec<String> {
    let mut rest = code.trim_end_matches(':').trim_end();
    let mut found = Vec::new();
    loop {
        let before = rest.trim_end_matches(is_ident);
        if before.len() == rest.len() {
            return Vec::new();
        }
        found.push(rest[before.len()..].to_string());
        let head = before.trim_end();
        if let Some(more) = head.strip_suffix(',') {
            rest = more.trim_end();
            continue;
        }
        let spaced = head.len() < before.len();
        let after_head = head.ends_with(|c: char| is_ident(c) || c == ')' || c == ']');
        return if spaced && after_head { found } else { Vec::new() };
    }
}

/// Add a name to the nearest function or class. `if`, loops and `init` don't keep their own.
fn declare(stack: &mut [Block], name: &str) {
    let scope = stack.iter_mut().rev().find(|b| matches!(b.opener, "" | "fn" | "class" | "set" | "block"));
    if let Some(scope) = scope {
        scope.names.push(name.to_string());
    }
}

/// Close blocks that `indent` has left. Returns the opener of the sibling above.
fn close(stack: &mut Vec<Block>, indent: usize) -> &'static str {
    let mut sibling = "";
    while stack.len() > 1 && indent <= stack[stack.len() - 1].indent {
        let block = stack.pop().expect("more than one");
        if block.indent == indent {
            sibling = block.opener;
        }
    }
    sibling
}

fn open(stack: &mut Vec<Block>, indent: usize, code: &str) {
    let w = words(code);
    let second = w.get(1).copied().unwrap_or("");
    let starts_with_word = code.starts_with(|c: char| c.is_alphabetic() || c == '_');
    let first = if starts_with_word { w[0] } else { "" };
    let mut block = Block { indent, opener: "block", ..Block::default() };
    match first {
        "fn" | "infix" => {
            block.opener = "fn";
            let decl = &code[code.find("fn ").map_or(0, |i| i + 3)..];
            if decl.split('(').next().unwrap_or("").contains('.') {
                block.names.push("self".to_string());
            } else {
                declare(stack, &first_word(decl));
            }
            block.names.extend(params(decl).into_iter().map(first_word));
        }
        "class" | "instance" => {
            block.opener = "class";
            declare(stack, second);
            for p in params(code.split(" from ").next().unwrap_or(code)) {
                match p.strip_prefix("let ") {
                    Some(field) => block.names.push(first_word(field)),
                    None => block.ctor.push(first_word(p)),
                }
            }
        }
        "init" => {
            block.opener = "init";
            block.names = stack.last().map_or(Vec::new(), |b| b.ctor.clone());
        }
        "get" => {
            block.opener = "fn";
            declare(stack, second);
        }
        "set" => {
            block.opener = "set";
            declare(stack, second);
            block.names = params(code).into_iter().map(first_word).collect();
        }
        "let" => {
            declare(stack, second);
            if code.contains("= if ") {
                block.opener = "if";
            } else if code.trim_end_matches(':').ends_with("= try") {
                block.opener = "try";
            } else {
                block.names = block_params(code);
            }
        }
        "for" => {
            block.opener = "loop";
            block.names.push(second.to_string());
        }
        "while" => block.opener = "loop",
        "if" => block.opener = "if",
        "elif" => block.opener = "elif",
        "else" => block.opener = "else",
        "try" => block.opener = "try",
        "finally" => block.opener = "finally",
        "except" => {
            block.opener = "except";
            if let Some(i) = w.iter().position(|w| *w == "as") {
                block.names.extend(w.get(i + 1).map(|n| n.to_string()));
            }
        }
        "import" => declare(stack, w[w.len() - 1]),
        "frozen" => {}
        _ => block.names = block_params(code),
    }
    stack.push(block);
}

/// `line` is zero-based and `column` counts UTF-16 units, as LSP sends them.
pub fn complete(src: &str, line: usize, column: usize) -> Vec<(String, Kind)> {
    let lines: Vec<&str> = src.lines().collect();
    let current = lines.get(line).copied().unwrap_or("");
    let mut units = 0;
    let at = current.char_indices().find(|(_, c)| {
        units += c.len_utf16();
        units > column
    });
    let before = &current[..at.map_or(current.len(), |(i, _)| i)];
    if strip(before).1 {
        return Vec::new();
    }

    let mut stack = vec![Block::default()];
    // Top-level names are visible everywhere, even above their declaration.
    for text in &lines {
        let w = words(strip(text).0);
        if let [kind @ ("fn" | "class" | "instance" | "let"), name, ..] = w[..] {
            let extension = kind == "fn" && text.contains(&format!("{name}."));
            if !text.starts_with(char::is_whitespace) && !extension {
                stack[0].names.push(name.to_string());
            }
        }
    }
    for text in lines.iter().take(line) {
        let code = strip(text).0.trim();
        if !words(code).is_empty() {
            let indent = text.len() - text.trim_start().len();
            close(&mut stack, indent);
            open(&mut stack, indent, code);
        }
    }

    let sibling = close(&mut stack, before.len() - before.trim_start().len());
    // Ignore the word being typed: the editor filters by it.
    let rest = before.trim_end_matches(is_ident).trim();
    if rest.ends_with('.') && !rest.ends_with("..") {
        return Vec::new(); // members: not supported yet
    }

    let mut keywords: Vec<&str> = Vec::new();
    let mut names = false;
    if rest.is_empty() {
        match sibling {
            "if" | "elif" => keywords.extend(["elif", "else"]),
            "try" | "except" => keywords.extend(["except", "finally"]),
            _ => {}
        }
        if stack[stack.len() - 1].opener == "class" {
            keywords.extend(["init", "fn", "get", "set", "frozen"]);
        } else if stack.len() == 1 {
            keywords.extend(["import", "let", "fn", "class", "instance", "infix"]);
            if lines.iter().take(line).all(|l| strip(l).0.trim().is_empty()) {
                keywords.push("module");
            }
        } else {
            names = true;
            keywords.extend(["let", "if", "for", "while", "try", "raise"]);
            let body = stack.iter().rev().map(|b| b.opener);
            if matches!(body.clone().find(|o| matches!(*o, "fn" | "block" | "init" | "set")), Some("fn" | "block")) {
                keywords.push("return");
            }
            if body.clone().find(|o| matches!(*o, "loop" | "fn" | "block" | "init" | "set")) == Some("loop") {
                keywords.extend(["break", "continue"]);
            }
        }
    } else {
        let w = words(rest);
        let first = w.first().copied().unwrap_or("");
        let last = w.last().copied().unwrap_or("");
        let after_word = rest.ends_with(is_ident);
        let naming = ["let", "fn", "class", "instance", "for", "get", "set", "module", "import", "as"];
        let operator = ["and", "or", "not", "in", "if", "elif", "while", "return", "raise"];
        if (after_word && naming.contains(&last)) || matches!(first, "fn" | "infix" | "import") {
            // A new name is being typed.
        } else if first == "for" && w.len() == 2 {
            keywords.push("in");
        } else if matches!(first, "class" | "instance") && (rest.ends_with(')') || w.len() == 2 && after_word) {
            keywords.push("from");
        } else if (after_word && !operator.contains(&last)) || rest.ends_with([')', ']', '"']) {
            keywords.extend(["and", "or"]);
        } else {
            names = true;
            keywords.extend(["true", "false", "not"]);
            if first == "let" && rest.ends_with('=') {
                keywords.extend(["if", "try"]);
            }
        }
    }

    let mut found: Vec<(String, Kind)> = keywords.iter().map(|k| (k.to_string(), Kind::Keyword)).collect();
    if names {
        let visible: BTreeSet<&String> = stack.iter().flat_map(|b| &b.names).filter(|n| !n.is_empty()).collect();
        found.extend(visible.into_iter().map(|n| (n.clone(), Kind::Name)));
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Completions at the `|`.
    fn at(marked: &str) -> Vec<String> {
        let cursor = marked.find('|').expect("a cursor");
        let line = marked[..cursor].matches('\n').count();
        let column = cursor - marked[..cursor].rfind('\n').map_or(0, |i| i + 1);
        let src = marked.replacen('|', "", 1);
        complete(&src, line, column).into_iter().map(|(name, _)| name).collect()
    }

    fn has(list: &[String], word: &str) -> bool {
        list.iter().any(|w| w == word)
    }

    #[test]
    fn keywords_follow_the_block() {
        let top = at("fn a\n  b\n|");
        assert!(has(&top, "fn") && has(&top, "class") && !has(&top, "if"));
        let class = at("class A(x)\n  |");
        assert_eq!(class, ["init", "fn", "get", "set", "frozen"]);
        let looped = at("fn a\n  for i in xs\n    |");
        assert!(has(&looped, "break") && has(&looped, "return") && has(&looped, "i"));
        let lambda = at("fn a\n  for i in xs\n    xs.each x\n      |");
        assert!(!has(&lambda, "break") && has(&lambda, "x"));
        assert!(has(&at("fn a\n  if b\n    c\n  |"), "else"));
        assert!(!has(&at("class A\n  init\n    |"), "return"));
    }

    #[test]
    fn names_follow_the_scope() {
        let inside = at("fn a(left)\n  let mid = 1\n  let z = |\n\nfn later(hidden)\n  hidden");
        assert!(has(&inside, "left") && has(&inside, "mid") && has(&inside, "later"));
        assert!(!has(&inside, "hidden"));
        assert!(at("let |").is_empty());
        assert!(at("fn a\n  b.|").is_empty());
        assert!(at("fn a\n  # |").is_empty());
    }
}
