use std::collections::BTreeSet;
use crate::parser::{Class, Expr, Frame, IfChain, Member, Module, Param, Stmt, TypeRef};
use crate::parser::stmt::TryChain;

/// Turn an expression into Python, adding parentheses only where needed.
/// Pass `RANGE` (the loosest level) when the expression stands on its own.
pub fn emit(expr: &Expr, min: u8) -> String {
    let (code, bp) = match expr {
        Expr::Literal(text) | Expr::Name(text) => (text.clone(), crate::parser::parser::ATOM),
        // The `def` is written separately, by `emit_blocks`.
        Expr::Block(block) => (block.name.clone(), crate::parser::parser::ATOM),
        Expr::Slot(name) => (crate::parser::parser::slot(name), crate::parser::parser::ATOM),
        Expr::Keyword { name, value } => (format!("{name}={}", emit(value, crate::parser::parser::RANGE)), crate::parser::parser::ATOM),
        Expr::Bool(value) => ((if *value { "True" } else { "False" }).to_string(), crate::parser::parser::ATOM),
        Expr::Unary { op, operand } => {
            // `not` is a word, so it needs a space before its operand; `-` doesn't.
            let (bp, sep) = if op == "not" { (crate::parser::parser::NOT, " ") } else { (crate::parser::parser::UNARY, "") };
            (format!("{op}{sep}{}", emit(operand, bp)), bp)
        }
        Expr::Binary { op, lhs, rhs } => {
            let bp = crate::parser::parser::binding_power(op).expect("parser only builds known operators");
            if bp == crate::parser::parser::POWER {
                let code = format!("{} ** {}", emit(lhs, bp + 1), emit(rhs, crate::parser::parser::UNARY));
                return if bp < min { format!("({code})") } else { code };
            }
            // Python chains `a < b < c`, so nested comparisons need parentheses.
            let left = if bp == crate::parser::parser::COMPARE { bp + 1 } else { bp };
            (format!("{} {op} {}", emit(lhs, left), emit(rhs, bp + 1)), bp)
        }
        Expr::Range { start, end, inclusive } => {
            let stop = exclusive_end(end, *inclusive);
            (format!("range({}, {stop})", emit(start, crate::parser::parser::RANGE)), crate::parser::parser::ATOM)
        }
        Expr::Member { base, name } => {
            let mut object = emit(base, crate::parser::parser::ATOM);
            // Python reads `5.name` as a broken float, so write `(5).name`.
            if matches!(&**base, Expr::Literal(t) if t.chars().all(|c| c.is_ascii_digit() || c == '_')) {
                object = format!("({object})");
            }
            (format!("{object}.{name}"), crate::parser::parser::ATOM)
        }
        Expr::Extension { base, name } => (format!("_ext_{name}({})", emit(base, crate::parser::parser::RANGE)), crate::parser::parser::ATOM),
        Expr::List(items) => {
            let items: Vec<String> = items.iter().map(|i| emit(i, crate::parser::parser::RANGE)).collect();
            (format!("[{}]", items.join(", ")), crate::parser::parser::ATOM)
        }
        Expr::Dict(pairs) => {
            let level = crate::parser::parser::RANGE;
            let pairs: Vec<String> = pairs.iter().map(|(k, v)| format!("{}: {}", emit(k, level), emit(v, level))).collect();
            (format!("{{{}}}", pairs.join(", ")), crate::parser::parser::ATOM)
        }
        Expr::Index { base, index } => {
            // A range inside brackets is a slice: `xs[1..3]` is `xs[1:3]`.
            let inside = match &**index {
                Expr::Range { start, end, inclusive } => {
                    format!("{}:{}", emit(start, crate::parser::parser::RANGE), slice_end(end, *inclusive))
                }
                other => emit(other, crate::parser::parser::RANGE),
            };
            (format!("{}[{inside}]", emit(base, crate::parser::parser::ATOM)), crate::parser::parser::ATOM)
        }
        Expr::Call { callee, args } => {
            let args: Vec<String> = args.iter().map(|a| emit(a, crate::parser::parser::RANGE)).collect();
            (format!("{}({})", emit(callee, crate::parser::parser::ATOM), args.join(", ")), crate::parser::parser::ATOM)
        }
    };
    if bp < min {
        format!("({code})")
    } else {
        code
    }
}

/// Write a `def` for every block inside `expr`, ahead of the statement using it.
fn emit_blocks(expr: &Expr, depth: usize, out: &mut String) {
    let mut walk = |e: &Expr| emit_blocks(e, depth, out);
    match expr {
        Expr::Literal(_) | Expr::Name(_) | Expr::Bool(_) | Expr::Slot(_) => {}
        Expr::Unary { operand, .. } => walk(operand),
        Expr::Keyword { value, .. } => walk(value),
        Expr::Binary { lhs, rhs, .. } => {
            walk(lhs);
            walk(rhs);
        }
        Expr::Range { start, end, .. } => {
            walk(start);
            walk(end);
        }
        Expr::Call { callee, args } => {
            walk(callee);
            args.iter().for_each(walk);
        }
        Expr::List(items) => items.iter().for_each(walk),
        Expr::Dict(pairs) => pairs.iter().for_each(|(k, v)| {
            walk(k);
            walk(v);
        }),
        Expr::Index { base, index } => {
            walk(base);
            walk(index);
        }
        Expr::Member { base, .. } => walk(base),
        Expr::Extension { base, .. } => walk(base),
        Expr::Block(block) => {
            let mut params = block.params.clone();
            // `*, i=i` stores the current value, and callers can't override it
            // by passing extra positional arguments.
            if !block.scope.captures.is_empty() {
                params.push("*".to_string());
                params.extend(block.scope.captures.iter().map(|n| format!("{n}={n}")));
            }
            emit_def(&block.name, &params, &[], &block.scope, &block.body, Sink::Return, depth, out);
        }
    }
}

fn emit_def(
    name: &str,
    params: &[String],
    typed: &[Param],
    scope: &Frame,
    body: &[Stmt],
    sink: Sink,
    depth: usize,
    out: &mut String,
) {
    let pad = "    ".repeat(depth);
    out.push_str(&format!("{pad}def {name}({}):\n", params.join(", ")));
    if !scope.globals.is_empty() {
        out.push_str(&format!("{pad}    global {}\n", scope.globals.join(", ")));
    }
    if !scope.nonlocals.is_empty() {
        out.push_str(&format!("{pad}    nonlocal {}\n", scope.nonlocals.join(", ")));
    }
    emit_checks(typed, depth + 1, out);
    emit_block(body, depth + 1, out, sink);
}

/// Raise `TypeError` for any argument that isn't what its annotation says.
fn emit_checks(params: &[Param], depth: usize, out: &mut String) {
    let pad = "    ".repeat(depth);
    for Param { name, ty, default } in params {
        // Run on every call, so a `[]` default is a new list each time.
        if let Some(value) = default.as_ref().filter(|d| !is_fixed(d)) {
            let value = emit(value, crate::parser::parser::RANGE);
            out.push_str(&format!("{pad}if {name} is ...:\n{pad}    {name} = {value}\n"));
        }
        let Some(TypeRef { name: written, python }) = ty else { continue };
        out.push_str(&format!("{pad}if not isinstance({name}, {python}):\n"));
        // `__class__` rather than `type()`, in case a parameter is called `type`.
        out.push_str(&format!(
            "{pad}    raise TypeError(f\"`{name}` should be {written}, got {{{name}.__class__.__name__}}\")\n"
        ));
    }
}

/// A default that can't change, so Python may evaluate it once.
fn is_fixed(value: &Expr) -> bool {
    match value {
        Expr::Literal(_) | Expr::Bool(_) => true,
        Expr::Name(name) => name == "None",
        Expr::Unary { operand, .. } => matches!(**operand, Expr::Literal(_)),
        _ => false,
    }
}

/// A parameter as written in a `def`. `...` marks one to be filled in the body.
fn signature(param: &Param) -> String {
    match &param.default {
        None => param.name.clone(),
        Some(v) if is_fixed(v) => format!("{}={}", param.name, emit(v, crate::parser::parser::RANGE)),
        Some(_) => format!("{}=...", param.name),
    }
}

/// The end of a range or slice as Python wants it: Python stops *before* the
/// end, so `..=` needs a `+ 1`. Integer literals are folded (`10` becomes `11`).
fn exclusive_end(end: &Expr, inclusive: bool) -> String {
    if !inclusive {
        return emit(end, crate::parser::parser::RANGE);
    }
    if let Expr::Literal(text) = end {
        if let Some(n) = text.parse::<i64>().ok().and_then(|n| n.checked_add(1)) {
            return n.to_string();
        }
    }
    format!("{} + 1", emit(end, crate::parser::parser::SUM))
}

/// Like `exclusive_end`, for slices, where a stop of 0 means "nothing" rather
/// than "to the end": `xs[a..=-1]` must not become `xs[a:0]`.
fn slice_end(end: &Expr, inclusive: bool) -> String {
    let stop = exclusive_end(end, inclusive);
    // A plain number is never negative, so its folded stop is never 0.
    let plain = matches!(end, Expr::Literal(t) if t.parse::<i64>().is_ok());
    if inclusive && !plain { format!("({stop}) or None") } else { stop }
}

/// Where the value of a body's last expression goes.
#[derive(Clone, Copy)]
enum Sink<'a> {
    /// Nowhere: just run it.
    Discard,
    /// Out of the function: `return value`.
    Return,
    /// Into a variable: `name = value` (used by `let name = if ...`).
    Assign(&'a str),
}

/// Turn a parsed file into Python source.
pub fn emit_module(module: &Module) -> String {
    let mut out = String::new();
    if !module.extensions.is_empty() {
        let names: Vec<String> = module.extensions.iter().map(|n| format!("_ext_{n}")).collect();
        out.push_str(&format!("from __extensions import {}\n", names.join(", ")));
    }
    // PEP 8: two blank lines around top-level functions.
    let mut prev_was_fn = false;
    for stmt in &module.body {
        let is_fn = matches!(stmt, Stmt::Fn { .. } | Stmt::Class(_) | Stmt::Extension { .. });
        if is_fn || prev_was_fn {
            blank_lines(&mut out, 2);
        }
        emit_stmt(stmt, 0, &mut out, Sink::Discard);
        prev_was_fn = is_fn;
    }
    // Names starting `_force` are reserved, so only a `force` can have written this.
    if out.contains("_force(") {
        let import = if out.contains("_force_ops.") { "import operator as _force_ops\n\n\n" } else { "" };
        out = format!("{import}{FORCE_HELPER}\n\n{out}");
    }
    out
}

/// Write to `_f_name` if the object has it, and to `name` otherwise.
const FORCE_HELPER: &str = r#"def _force(obj, name, value, op=None):
    if op:
        value = op(getattr(obj, name), value)
    storage = "_f_" + name
    setattr(obj, storage if hasattr(obj, storage) else name, value)
"#;

/// The shared dispatchers. A type without the extension uses its own attribute.
pub fn emit_extensions(names: &BTreeSet<&str>) -> String {
    let mut out = "from functools import singledispatch\n".to_string();
    for name in names {
        out.push_str(&format!("\n\n@singledispatch\ndef _ext_{name}(self):\n    return self.{name}\n"));
    }
    out
}

/// Make sure `out` ends with at least `n` blank lines (unless it's empty).
fn blank_lines(out: &mut String, n: usize) {
    if out.is_empty() {
        return;
    }
    let trailing = out.chars().rev().take_while(|c| *c == '\n').count();
    for _ in trailing..=n {
        out.push('\n');
    }
}

/// An indented body. Only its last statement can produce a value, and that
/// value goes to `sink`. Python rejects an empty body, so fall back to `pass`
/// (or to `name = None` when a value was expected).
fn emit_block(body: &[Stmt], depth: usize, out: &mut String, sink: Sink) {
    if body.is_empty() {
        let pad = "    ".repeat(depth);
        match sink {
            Sink::Assign(name) => out.push_str(&format!("{pad}{name} = None\n")),
            _ => out.push_str(&format!("{pad}pass\n")),
        }
        return;
    }
    let mut prev_was_fn = false;
    for (i, stmt) in body.iter().enumerate() {
        let is_fn = matches!(stmt, Stmt::Fn { .. });
        // A blank line around a nested function, but never right after its `def`.
        if i > 0 && (is_fn || prev_was_fn) {
            blank_lines(out, 1);
        }
        let stmt_sink = if i + 1 == body.len() { sink } else { Sink::Discard };
        emit_stmt(stmt, depth, out, stmt_sink);
        prev_was_fn = is_fn;
    }
}

/// An `if` chain whose branches all send their value to `sink`.
fn emit_chain(chain: &IfChain, depth: usize, out: &mut String, sink: Sink) {
    let pad = "    ".repeat(depth);
    for (i, (cond, body)) in chain.branches.iter().enumerate() {
        let keyword = if i == 0 { "if" } else { "elif" };
        out.push_str(&format!("{pad}{keyword} {}:\n", emit(cond, crate::parser::parser::RANGE)));
        emit_block(body, depth + 1, out, sink);
    }
    match (&chain.otherwise, sink) {
        (Some(body), _) => {
            out.push_str(&format!("{pad}else:\n"));
            emit_block(body, depth + 1, out, sink);
        }
        // No `else` but a value was expected: without this, the variable
        // would be undefined (a NameError) when no branch ran.
        (None, Sink::Assign(name)) => {
            out.push_str(&format!("{pad}else:\n{pad}    {name} = None\n"));
        }
        (None, _) => {}
    }
}

/// A `try` whose body and `except`s send their value to `sink`.
fn emit_try(chain: &TryChain, depth: usize, out: &mut String, sink: Sink) {
    let pad = "    ".repeat(depth);
    out.push_str(&format!("{pad}try:\n"));
    emit_block(&chain.body, depth + 1, out, sink);
    for handler in &chain.handlers {
        let kinds: Vec<String> = handler.kinds.iter().map(|k| emit(k, crate::parser::parser::RANGE)).collect();
        let mut head = match kinds.as_slice() {
            [] => "except".to_string(),
            [one] => format!("except {one}"),
            many => format!("except ({})", many.join(", ")),
        };
        if let Some(name) = &handler.name {
            head.push_str(&format!(" as {name}"));
        }
        out.push_str(&format!("{pad}{head}:\n"));
        emit_block(&handler.body, depth + 1, out, sink);
    }
    if let Some(body) = &chain.finally {
        out.push_str(&format!("{pad}finally:\n"));
        emit_block(body, depth + 1, out, Sink::Discard);
    }
}

fn emit_stmt(stmt: &Stmt, depth: usize, out: &mut String, sink: Sink) {
    let pad = "    ".repeat(depth);
    match stmt {
        Stmt::Expr(expr)
        | Stmt::Let { value: expr, .. }
        | Stmt::Return(Some(expr))
        | Stmt::Raise(expr)
        | Stmt::Force(expr) => {
            emit_blocks(expr, depth, out)
        }
        Stmt::Assign { target, value, .. } => {
            emit_blocks(target, depth, out);
            emit_blocks(value, depth, out);
        }
        _ => {}
    }
    match stmt {
        Stmt::Expr(expr) => {
            let code = emit(expr, crate::parser::parser::RANGE);
            match sink {
                Sink::Discard => out.push_str(&format!("{pad}{code}\n")),
                Sink::Return => out.push_str(&format!("{pad}return {code}\n")),
                Sink::Assign(name) => out.push_str(&format!("{pad}{name} = {code}\n")),
            }
        }
        // Never a value, so a `set` block or `if` branch can't pick it up by accident.
        Stmt::Force(call) => {
            out.push_str(&format!("{pad}{}\n", emit(call, crate::parser::parser::RANGE)));
        }
        // An `if` in last position passes the sink down into its branches.
        Stmt::If(chain) => emit_chain(chain, depth, out, sink),
        Stmt::Try(chain) => emit_try(chain, depth, out, sink),
        Stmt::LetTry { name, chain } => emit_try(chain, depth, out, Sink::Assign(name)),
        Stmt::Fn { name, params, ret, scope, body } => {
            let names: Vec<String> = params.iter().map(signature).collect();
            let body_sink = match ret {
                Some(ty) if crate::parser::parser::UNIT_TYPES.contains(&ty.as_str()) => Sink::Discard,
                _ => Sink::Return,
            };
            emit_def(name, &names, params, scope, body, body_sink, depth, out);
        }
        Stmt::Let { name, value } => {
            out.push_str(&format!("{pad}{name} = {}\n", emit(value, crate::parser::parser::RANGE)));
        }
        Stmt::Assign { target, op, value } => {
            let (target, value) = (emit(target, crate::parser::parser::RANGE), emit(value, crate::parser::parser::RANGE));
            out.push_str(&format!("{pad}{target} {op} {value}\n"));
        }
        Stmt::While { cond, body } => {
            out.push_str(&format!("{pad}while {}:\n", emit(cond, crate::parser::parser::RANGE)));
            emit_block(body, depth + 1, out, Sink::Discard);
        }
        Stmt::LetIf { name, chain } => emit_chain(chain, depth, out, Sink::Assign(name)),
        Stmt::For { var, iter, body } => {
            out.push_str(&format!("{pad}for {var} in {}:\n", emit(iter, crate::parser::parser::RANGE)));
            emit_block(body, depth + 1, out, Sink::Discard);
        }
        Stmt::Return(None) => out.push_str(&format!("{pad}return\n")),
        Stmt::Return(Some(expr)) => {
            out.push_str(&format!("{pad}return {}\n", emit(expr, crate::parser::parser::RANGE)));
        }
        Stmt::Break => out.push_str(&format!("{pad}break\n")),
        Stmt::Continue => out.push_str(&format!("{pad}continue\n")),
        Stmt::Raise(expr) => out.push_str(&format!("{pad}raise {}\n", emit(expr, crate::parser::parser::RANGE))),
        Stmt::Import(lines) => {
            for line in lines {
                out.push_str(&format!("{pad}{line}\n"));
            }
        }
        Stmt::Class(class) => emit_class(class, depth, out),
        Stmt::Extension { target, method, func } => {
            emit_stmt(func, depth, out, Sink::Discard);
            if let Stmt::Fn { name, .. } = &**func {
                let target = emit(target, crate::parser::parser::RANGE);
                out.push_str(&format!(
                    "{pad}_ext_{method}.register({target}, lambda self: {name}.__get__(self))\n"
                ));
                // Ints are floats too, unless `int` has its own version.
                if target == "float" {
                    out.push_str(&format!(
                        "{pad}if int not in _ext_{method}.registry:\n{pad}    _ext_{method}.register(int, lambda self: {name}.__get__(self))\n"
                    ));
                }
            }
        }
    }
    // A statement with no value in last position (a `for`, a `let`, ...) means
    // the value is None. Return handles that on its own; assignment doesn't.
    if let Sink::Assign(name) = sink {
        let has_value = matches!(
            stmt,
            Stmt::Expr(_) | Stmt::If(_) | Stmt::Try(_) | Stmt::Return(_) | Stmt::Break | Stmt::Continue | Stmt::Raise(_)
        );
        if !has_value {
            out.push_str(&format!("{pad}{name} = None\n"));
        }
    }
}

fn emit_class(class: &Class, depth: usize, out: &mut String) {
    let pad = "    ".repeat(depth);
    let inner = "    ".repeat(depth + 1);
    let base = class.parent.as_ref().map_or(String::new(), |p| format!("({p})"));
    out.push_str(&format!("{pad}class {}{base}:\n", class.name));
    let start = out.len();
    // Blank lines go between members, not after the `class` line.
    let gap = |out: &mut String| {
        if out.len() > start {
            blank_lines(out, 1);
        }
    };
    if !class.params.is_empty() || !class.init.is_empty() || class.super_args.is_some() {
        let mut params = vec!["self".to_string()];
        params.extend(class.params.iter().map(|(p, _)| signature(p)));
        let mut code = String::new();
        for (param, _) in &class.params {
            emit_checks(std::slice::from_ref(param), depth + 2, &mut code);
        }
        if class.parent.is_some() {
            let args: Vec<String> =
                class.super_args.iter().flatten().map(|a| emit(a, crate::parser::parser::RANGE)).collect();
            code.push_str(&format!("{inner}    super().__init__({})\n", args.join(", ")));
        }
        for (Param { name, .. }, is_let) in &class.params {
            if *is_let {
                let target = if class.backed.contains(name) {
                    crate::parser::parser::slot(name)
                } else {
                    format!("self.{name}")
                };
                code.push_str(&format!("{inner}    {target} = {name}\n"));
            }
        }
        out.push_str(&format!("{inner}def __init__({}):\n", params.join(", ")));
        if !class.init_scope.globals.is_empty() {
            let names = class.init_scope.globals.join(", ");
            out.push_str(&format!("{inner}    global {names}\n"));
        }
        out.push_str(&code);
        if !class.init.is_empty() {
            emit_block(&class.init, depth + 2, out, Sink::Discard);
        } else if code.is_empty() {
            out.push_str(&format!("{inner}    pass\n"));
        }
    }
    let getter = |name: &str, out: &mut String| {
        out.push_str(&format!(
            "{inner}@property\n{inner}def {name}(self):\n{inner}    return {}\n",
            crate::parser::parser::slot(name)
        ));
    };
    for name in &class.frozen {
        gap(out);
        getter(name, out);
    }
    let this = ["self".to_string()];
    for member in &class.members {
        gap(out);
        match member {
            Member::Method(Stmt::Fn { name, params, ret, scope, body }) => {
                let mut all = this.to_vec();
                all.extend(params.iter().map(signature));
                let sink = match ret {
                    Some(ty) if crate::parser::parser::UNIT_TYPES.contains(&ty.as_str()) => Sink::Discard,
                    _ => Sink::Return,
                };
                emit_def(name, &all, params, scope, body, sink, depth + 1, out);
            }
            Member::Method(_) => unreachable!("a method is always a `fn`"),
            Member::Get { name, scope, body } => {
                out.push_str(&format!("{inner}@property\n"));
                emit_def(name, &this, &[], scope, body, Sink::Return, depth + 1, out);
            }
            Member::Set { name, param, scope, body } => {
                getter(name, out);
                blank_lines(out, 1);
                out.push_str(&format!("{inner}@{name}.setter\n"));
                let all = ["self".to_string(), param.clone()];
                let target = crate::parser::parser::slot(name);
                emit_def(name, &all, &[], scope, body, Sink::Assign(&target), depth + 1, out);
            }
        }
    }
    if out.len() == start {
        out.push_str(&format!("{inner}pass\n"));
    }
    // Eager: create the object right away, replacing the class under its name.
    if class.singleton {
        blank_lines(out, 2);
        out.push_str(&format!("{pad}{0} = {0}()\n", class.name));
    }
}
