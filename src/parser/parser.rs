use std::collections::{BTreeSet, HashMap, HashSet};
use crate::parser::expr::Expr;
use crate::parser::Stmt;
use crate::parser::stmt::{Except, TryChain};
use crate::token::{Span, Token, TokenKind};

pub(crate) const KEYWORDS: &[&str] = &[
    "module", "fn", "let", "if", "elif", "else", "for", "in", "return", "break", "continue",
    "infix", "and", "or", "not", "true", "false", "while", "class", "raise", "import", "instance",
    "try", "except", "finally",
];

const COMPOUND: &[&str] = &["+=", "-=", "*=", "/=", "%="];

/// Python keywords that aren't ours. Using one as a name would break the output.
const PYTHON_ONLY: &[&str] = &[
    "False", "None", "True", "as", "assert", "async", "await", "def", "del", "from",
    "global", "is", "lambda", "nonlocal", "pass", "with", "yield",
];

//None-type annotations
pub(crate) const UNIT_TYPES: &[&str] = &["None", "null", "void"];

// Binding powers: a higher number binds tighter.
// PIPE is the loosest, so `1..n |> sum` pipes the whole range.
// RANGE is next, so `1..n + 1` means `1..(n + 1)`.
// `or`, `and`, `not` and comparisons follow Python's order, so the Python we
// emit needs no extra parentheses. The gaps leave room for more levels later.
// ↑ What the boss said
const PIPE: u8 = 5;
pub(crate) const RANGE: u8 = 10;
const OR: u8 = 20;
const AND: u8 = 30;
pub(crate) const NOT: u8 = 40;
pub(crate) const COMPARE: u8 = 50;
pub(crate) const SUM: u8 = 60;
const PRODUCT: u8 = 70;
pub(crate) const UNARY: u8 = 80;
pub(crate) const POWER: u8 = 85;
pub(crate) const ATOM: u8 = 90;



//Lambda block
#[derive(Debug)]
pub struct Block {
    /// The generated Python name, such as `_block1`.
    pub name: String,
    pub params: Vec<String>,
    pub scope: Frame,
    pub body: Vec<Stmt>,
}

/// What one function or block body needs from the scopes around it.
#[derive(Debug, Default)]
pub struct Frame {
    /// Outer names the body assigns to.
    pub globals: Vec<String>,
    pub nonlocals: Vec<String>,
    /// Per-iteration names the body uses, frozen when the block is created.
    pub captures: Vec<String>,
    is_block: bool,
    /// `init` and `set` bodies can't `return`.
    no_return: bool,
}

#[derive(Debug)]
pub struct Class {
    pub name: String,
    /// Declared with `instance`: the name is bound to the one object.
    pub singleton: bool,
    pub parent: Option<String>,
    pub super_args: Option<Vec<Expr>>,
    /// Constructor arguments; `true` for the `let` ones, which become fields.
    pub params: Vec<(Param, bool)>,
    pub init: Vec<Stmt>,
    pub init_scope: Frame,
    pub frozen: Vec<String>,
    /// Fields with a `set` or `frozen`, inherited ones included. They're stored
    /// as `self._f_x`; every other field is a plain `self.x`.
    pub backed: HashSet<String>,
    pub members: Vec<Member>,
}

#[derive(Debug)]
pub enum Member {
    Method(Stmt),
    Get { name: String, scope: Frame, body: Vec<Stmt> },
    Set { name: String, param: String, scope: Frame, body: Vec<Stmt> },
}

/// What subclasses need to know about a class.
#[derive(Clone, Default)]
pub(crate) struct ClassInfo {
    /// An `instance` can't be inherited from.
    singleton: bool,
    /// Names that mean `self.name` inside the class.
    members: HashSet<String>,
    /// The members that hold a value.
    fields: HashSet<String>,
    frozen: HashSet<String>,
    /// The fields stored as `self._f_x`.
    backed: HashSet<String>,
}

/// What a file needs to know about the rest of the project.
#[derive(Clone, Default)]
pub(crate) struct Project {
    /// Module path (`geometry.shapes`) to its names, with infix binding powers.
    pub(crate) modules: HashMap<String, HashMap<String, Option<u8>>>,
    /// Folders inside `src`.
    pub(crate) packages: HashSet<String>,
    /// Module path to the extension method names it defines.
    pub(crate) extensions: HashMap<String, HashSet<String>>,
    /// Module path to its infix methods (in classes or extensions) and their levels.
    pub(crate) operators: HashMap<String, HashMap<String, u8>>,
    /// Full names of every `instance`: objects, so not usable as types.
    pub(crate) instances: HashSet<String>,
    /// The folder of the file being parsed, and its module.
    pub(crate) dir: Vec<String>,
    pub(crate) module: String,
}

/// The class being parsed.
struct ClassContext {
    info: ClassInfo,
    ctor_only: HashSet<String>,
    params: HashSet<String>,
    /// The scope level of the class's first body.
    base: usize,
    /// `frames.len()` while directly inside `init`.
    init_depth: Option<usize>,
}

#[derive(Debug)]
pub struct Param {
    pub name: String,
    /// Checked with `isinstance` when the function is called.
    pub ty: Option<TypeRef>,
    /// Used when the caller leaves the argument out.
    pub default: Option<Expr>,
}

#[derive(Debug)]
pub struct TypeRef {
    /// As written, for error messages.
    pub name: String,
    /// What `isinstance` is given.
    pub python: String,
}

/// `if` plus any number of `elif`s, as (condition, body) pairs, then an optional `else`.
#[derive(Debug)]
pub struct IfChain {
    pub branches: Vec<(Expr, Vec<Stmt>)>,
    pub otherwise: Option<Vec<Stmt>>,
}



#[derive(Debug)]
pub struct Module {
    /// From the `module` line, for combining files later.
    pub name: Option<String>,
    pub body: Vec<Stmt>,
    /// Extension names this module can use, imported from `__extensions`.
    pub extensions: BTreeSet<String>,
}

#[derive(Debug)]
pub struct ParseError {
    pub span: Span,
    pub message: String,
}

pub struct Parser<'a> {
    src: &'a str,
    tokens: Vec<Token>,
    pos: usize,

    //Loop depth, for break/continue
    loops: usize,

    //🙃
    in_fn: bool,

    //All infix funcs, u8 is binding power
    infix: HashMap<String, u8>,
    //Add pre and post

    /// Infix methods visible to this file: `a name b` is `a.name(b)`.
    method_infix: HashMap<String, u8>,

    /// Names declared by `let`, parameters and loop variables: one set for the
    /// module and one per function. Blocks inside a function share its set, so a
    /// `let` in an `if` or `for` is still there afterwards.
    scopes: Vec<HashSet<String>>,
    /// Alongside `scopes`: the names declared inside the loops we're in.
    loop_locals: Vec<HashSet<String>>,
    /// One entry per function or block we're inside.
    frames: Vec<Frame>,
    /// How many trailing blocks have been named so far.
    pub(crate) blocks: usize,
    /// Every class parsed so far, by full name such as `zoo.Animal`.
    pub(crate) classes: HashMap<String, ClassInfo>,
    class: Option<ClassContext>,
    /// `import a.b.c` names: `c` is read and written as `_a_b.c`, so it's always live.
    pub(crate) imported: HashMap<String, (String, String)>,
    /// Module path to the Python name we gave it. Shared by a module's files.
    pub(crate) modules: HashMap<String, String>,
    /// Names this file imported as whole modules, such as `math`.
    pub(crate) plain: HashSet<String>,
    /// Imported name to its full dotted path.
    pub(crate) paths: HashMap<String, String>,
    pub(crate) project: Project,
    /// Top-level names of this module (all files) that haven't been parsed yet.
    predeclared: HashSet<String>,
    /// Extension names from this module and the modules this file imports.
    pub(crate) extensions: HashSet<String>,
}

/// The binding power of an `infix (level)`. No level means `compare`.
pub(crate) fn level_power(level: &str) -> u8 {
    match level {
        "sum" => SUM,
        "product" => PRODUCT,
        _ => COMPARE,
    }
}

pub(crate) fn binding_power(op: &str) -> Option<u8> {
    match op {
        ".." | "..=" => Some(RANGE),
        "or" => Some(OR),
        "and" => Some(AND),
        "==" | "!=" | "<" | ">" | "<=" | ">=" => Some(COMPARE),
        "+" | "-" => Some(SUM),
        "*" | "/" | "%" => Some(PRODUCT),
        "^" => Some(POWER),
        _ => None,
    }
}

impl<'a> Parser<'a> {
    pub(crate) fn is_python_keyword(name: &str) -> bool {
        PYTHON_ONLY.contains(&name)
    }

    /// `tokens` must end with an `Eof` token.
    pub fn new(src: &'a str, tokens: Vec<Token>) -> Self {
        Self {
            src,
            tokens,
            pos: 0,
            loops: 0,
            in_fn: false,
            infix: HashMap::new(),
            method_infix: HashMap::new(),
            scopes: vec![HashSet::new()],
            loop_locals: vec![HashSet::new()],
            frames: Vec::new(),
            blocks: 0,
            classes: HashMap::new(),
            class: None,
            imported: HashMap::new(),
            modules: HashMap::new(),
            plain: HashSet::new(),
            paths: HashMap::new(),
            project: Project::default(),
            predeclared: HashSet::new(),
            extensions: HashSet::new(),
        }
    }

    /// The current token, without consuming it.
    fn peek(&self) -> Token {
        //Clamps to last token, so keeps returning Eof rather than crashing
        self.tokens[self.pos.min(self.tokens.len() - 1)]
    }

    /// Consume and return the current token.
    fn bump(&mut self) -> Token {
        let token = self.peek();
        self.pos += 1;
        token
    }

    fn at(&self, text: &str) -> bool {
        self.peek().text(self.src) == text
    }

    /// Consume the current token only if its text matches.
    fn eat(&mut self, text: &str) -> bool {
        let found = self.at(text);
        if found {
            self.pos += 1;
        }
        found
    }

    fn expect(&mut self, text: &str) -> Result<Token, ParseError> {
        if self.at(text) {
            Ok(self.bump())
        } else {
            Err(self.error(&format!("expected `{text}`")))
        }
    }

    fn error(&self, message: &str) -> ParseError {
        ParseError {
            span: self.peek().span,
            message: message.to_string(),
        }
    }

    /// The innermost scope: the current function, or the module at top level.
    fn scope_mut(&mut self) -> &mut HashSet<String> {
        self.scopes.last_mut().expect("there is always a module scope")
    }

    /// Declare a new name. It's an error if the name is already in scope,
    /// here or in any enclosing function or the module.
    fn declare(&mut self, name: &str, span: Span) -> Result<(), ParseError> {
        if self.scopes.len() == 1 && self.predeclared.remove(name) {
            return Ok(());
        }
        if self.scopes.iter().any(|scope| scope.contains(name)) {
            return Err(ParseError {
                span,
                message: format!("`{name}` is already declared"),
            });
        }
        if self.class.as_ref().is_some_and(|c| c.info.members.contains(name)) {
            return Err(ParseError {
                span,
                message: format!("`{name}` is already a member of this class"),
            });
        }
        self.scope_mut().insert(name.to_string());
        Ok(())
    }

    /// Call once `name` has its value. Inside a loop, it's per-iteration.
    fn mark_loop_local(&mut self, name: &str) {
        if self.loops > 0 {
            let locals = self.loop_locals.last_mut().expect("there is always a module scope");
            locals.insert(name.to_string());
        }
    }

    /// The scope level that declares `name`, and whether it's per-iteration there.
    fn find(&self, name: &str) -> Option<(usize, bool)> {
        let level = self.scopes.iter().rposition(|scope| scope.contains(name))?;
        Some((level, self.loop_locals[level].contains(name)))
    }

    /// A name was used. If it's per-iteration and we're in a block inside that
    /// loop, the block has to capture it.
    fn note_use(&mut self, name: &str) {
        let Some((level, true)) = self.find(name) else { return };
        // `frames[i]` belongs to `scopes[i + 1]`, so this skips up to `level`.
        for frame in self.frames.iter_mut().skip(level) {
            if frame.is_block && !frame.captures.iter().any(|n| n == name) {
                frame.captures.push(name.to_string());
            }
        }
    }

    /// After parsing `target` and seeing `=` or a compound operator.
    fn assign(&mut self, target: Expr, span: Span, full: bool) -> Result<Stmt, ParseError> {
        // `a.name = v` is a plain field, even if an extension is called `name`.
        let target = match target {
            Expr::Extension { base, name } => Expr::Member { base, name },
            other => other,
        };
        let target = self.field_target(target, span)?;
        match &target {
            Expr::Name(name) => {
                let Some((level, per_iteration)) = self.find(name) else {
                    return Err(ParseError {
                        span,
                        message: format!("`{name}` isn't declared; use `let {name} = ...` first"),
                    });
                };
                if per_iteration && self.frames.iter().skip(level).any(|f| f.is_block) {
                    return Err(ParseError {
                        span,
                        message: format!("a block can't assign to `{name}`, which belongs to one loop iteration"),
                    });
                }
                self.note_write(name);
            }
            // `xs[i] = v` and `a.b = v` change an object in place and rebind no name.
            Expr::Index { .. } | Expr::Member { .. } | Expr::Slot(_) => {}
            _ => {
                return Err(ParseError { span, message: "can't assign to this".to_string() });
            }
        }
        let op = self.bump().text(self.src).to_string();
        let value = self.value(full)?;
        Ok(Stmt::Assign { target, op, value })
    }

    /// If `name` belongs to an enclosing scope, remember that the current
    /// function assigns to it, so the emitter can add `global` or `nonlocal`.
    fn note_write(&mut self, name: &str) {
        let Some((level, _)) = self.find(name) else { return };
        if level + 1 == self.scopes.len() {
            return; // declared in the current scope: a plain local
        }
        let frame = self.frames.last_mut().expect("inside a function");
        let list = if level == 0 { &mut frame.globals } else { &mut frame.nonlocals };
        if !list.iter().any(|n| n == name) {
            list.push(name.to_string());
        }
    }

    /// Are we directly in `init`, not in a `fn` or block inside it?
    fn in_init(&self) -> bool {
        self.class.as_ref().is_some_and(|c| c.init_depth == Some(self.frames.len()))
    }

    /// Adjust an assignment target that is a field.
    fn field_target(&self, target: Expr, span: Span) -> Result<Expr, ParseError> {
        let Some(class) = &self.class else { return Ok(target) };
        let name = match &target {
            // In `init`, `age = age` stores the argument `age` in the field `age`.
            Expr::Name(n) if self.in_init() && class.info.fields.contains(n) => n.clone(),
            Expr::Member { base, name } if matches!(&**base, Expr::Name(b) if b == "self") => {
                name.clone()
            }
            _ => return Ok(target),
        };
        if class.info.frozen.contains(&name) {
            if self.in_init() {
                return Ok(Expr::Slot(name));
            }
            return Err(ParseError { span, message: format!("`{name}` is frozen") });
        }
        Ok(self_member(name))
    }

    /// A name in an expression: a local, a member of this class, or a global.
    fn resolve(&mut self, name: &str, span: Span) -> Result<Expr, ParseError> {
        if let Some(class) = &self.class {
            if !self.scopes.iter().skip(class.base).any(|s| s.contains(name)) {
                if class.info.members.contains(name) {
                    return Ok(self_member(name.to_string()));
                }
                if class.ctor_only.contains(name) {
                    return Err(ParseError {
                        span,
                        message: format!("`{name}` is only a constructor argument; use `let {name}`"),
                    });
                }
            }
        }
        if let Some((module, attr)) = self.imported.get(name) {
            // Level 0 means no parameter is shadowing the import.
            if self.find(name).is_some_and(|(level, _)| level == 0) {
                let base = Box::new(Expr::Name(module.clone()));
                return Ok(Expr::Member { base, name: attr.clone() });
            }
        }
        self.note_use(name);
        Ok(Expr::Name(name.to_string()))
    }

    /// After `class` or `instance`: the header, then `init`, `fn`, `get`, `set` and `freeze`.
    fn class_decl(&mut self, singleton: bool) -> Result<Stmt, ParseError> {
        if self.in_fn {
            return Err(self.error("classes and instances go at the top level"));
        }
        let span = self.peek().span;
        let fail = |message: String| ParseError { span, message };
        let name = self.name()?;
        self.declare(&name, span)?;
        let mut params: Vec<(Param, bool)> = Vec::new();
        if singleton && self.at("(") {
            return Err(self.error("an `instance` takes no constructor arguments"));
        }
        if self.eat("(") {
            let mut defaults = Vec::new();
            while !self.eat(")") {
                let is_let = self.eat("let");
                let param = self.name()?;
                if param == "self" {
                    return Err(fail("`self` is added for you".to_string()));
                }
                if params.iter().any(|(p, _)| p.name == param) {
                    return Err(fail(format!("`{param}` is declared twice")));
                }
                let ty = if self.eat(":") { Some(self.type_ref()?) } else { None };
                let earlier = params.iter().map(|(p, _)| p.name.clone()).collect();
                let default = self.default_value(earlier, &mut defaults)?;
                params.push((Param { name: param, ty, default }, is_let));
                if !self.eat(",") {
                    self.expect(")")?;
                    break;
                }
            }
            self.check_defaults(params.iter().map(|(p, _)| p), &defaults, span)?;
        }
        self.check_shadowing(params.iter().map(|(p, _)| p), span)?;
        let all: HashSet<String> = params.iter().map(|(p, _)| p.name.clone()).collect();
        let mut parent = None;
        let mut super_args = None;
        if self.eat("from") {
            parent = Some(self.name()?);
            if self.eat("(") {
                self.scopes.push(all.clone());
                self.loop_locals.push(HashSet::new());
                let args = self.args();
                self.scopes.pop();
                self.loop_locals.pop();
                super_args = Some(args?);
            }
        }
        self.eat(":");
        self.end_of_line()?;
        self.skip_newlines();

        // Look ahead for member names, so their order in the class doesn't matter.
        let (mut defined, mut getters, mut setters, mut frozen) =
            (HashSet::new(), HashSet::new(), HashSet::new(), Vec::new());
        let mut init_at = None;
        let has_body = self.peek().kind == TokenKind::Indent;
        if has_body {
            let mut depth = 0;
            for i in self.pos..self.tokens.len() {
                match self.tokens[i].kind {
                    TokenKind::Indent => depth += 1,
                    TokenKind::Dedent => depth -= 1,
                    _ => {}
                }
                if depth == 0 {
                    break;
                }
                let line_start = i > 0
                    && matches!(
                        self.tokens[i - 1].kind,
                        TokenKind::Newline | TokenKind::Indent | TokenKind::Dedent
                    );
                if depth != 1 || !line_start {
                    continue;
                }
                let word = |j: usize| self.tokens.get(j).map_or("", |t| t.text(self.src));
                // `infix (sum) fn name` declares the method `name`, like `fn name`.
                let (mut i, mut level) = (i, None);
                if word(i) == "infix" {
                    let bracketed = word(i + 1) == "(";
                    level = Some(level_power(if bracketed { word(i + 2) } else { "compare" }));
                    i += if bracketed { 4 } else { 1 };
                }
                if let Some(bp) = level {
                    self.method_infix.insert(word(i + 1).to_string(), bp);
                }
                match word(i) {
                    "init" => {
                        if init_at.replace(i).is_some() {
                            return Err(fail("a class has only one `init`".to_string()));
                        }
                    }
                    kind @ ("fn" | "get" | "set") => {
                        let member = word(i + 1).to_string();
                        if !defined.insert(member.clone()) {
                            return Err(fail(format!("`{member}` is defined twice")));
                        }
                        if kind == "get" {
                            getters.insert(member);
                        } else if kind == "set" {
                            setters.insert(member);
                        }
                    }
                    "frozen" => {
                        let mut j = i + 1;
                        loop {
                            frozen.push(word(j).to_string());
                            if word(j + 1) != "," {
                                break;
                            }
                            j += 2;
                        }
                    }
                    _ => {}
                }
            }
        }

        // A parent from outside this file is allowed; its members are unknown.
        let parent_key = parent.as_ref().map(|p| self.full_name(p));
        let known_parent = parent_key.as_ref().map_or(true, |k| self.classes.contains_key(k));
        let mut info = parent_key
            .as_ref()
            .and_then(|k| self.classes.get(k))
            .cloned()
            .unwrap_or_default();
        if info.singleton {
            return Err(fail("you can't inherit from an `instance`".to_string()));
        }
        info.singleton = singleton;
        // A parent stores a plain field as `self.x`, so a child property would
        // catch the parent's own writes.
        if known_parent {
            let mut added = setters.iter().chain(&frozen);
            if let Some(n) = added.find(|n| info.fields.contains(*n) && !info.backed.contains(*n)) {
                return Err(fail(format!(
                    "`{n}` is a plain field in the parent class; declare its `set` or `frozen` there"
                )));
            }
        }
        // The parent's methods and getters.
        let inherited: HashSet<String> = info
            .members
            .iter()
            .filter(|m| !info.fields.contains(*m) && !info.frozen.contains(*m))
            .cloned()
            .collect();
        let mut stored = info.fields.clone();
        stored.extend(params.iter().filter(|(_, l)| *l).map(|(p, _)| p.name.clone()));
        info.fields = stored.iter().chain(&setters).cloned().collect();
        info.members.extend(info.fields.clone());
        info.members.extend(defined.iter().cloned());
        info.members.extend(frozen.iter().cloned());
        info.frozen.extend(frozen.iter().cloned());
        info.backed.extend(setters.iter().chain(&frozen).cloned());
        let ctor_only: HashSet<String> =
            params.iter().filter(|(_, l)| !*l).map(|(p, _)| p.name.clone()).collect();
        self.class = Some(ClassContext {
            info,
            ctor_only: ctor_only.clone(),
            params: all,
            base: self.scopes.len(),
            init_depth: None,
        });

        // `init` is parsed first, because its `let`s declare more fields.
        let body_start = self.pos;
        let mut init = Vec::new();
        let mut init_scope = Frame::default();
        let mut init_end = 0;
        if let Some(at) = init_at {
            self.pos = at + 1;
            self.class.as_mut().expect("set above").init_depth = Some(self.frames.len() + 1);
            let frame = Frame { no_return: true, ..Frame::default() };
            (init, init_scope) = self.body_scope(ctor_only, frame)?;
            self.class.as_mut().expect("set above").init_depth = None;
            init_end = self.pos;
            self.pos = body_start;
        }

        let info = self.class.as_ref().expect("set above").info.clone();
        stored.extend(info.fields.iter().filter(|f| !setters.contains(*f)).cloned());
        if let Some(g) = getters.iter().find(|g| stored.contains(*g)) {
            return Err(fail(format!("`{g}` is a stored field; `get` is for computed values")));
        }
        let mut methods = defined.iter().filter(|d| !getters.contains(*d) && !setters.contains(*d));
        if let Some(m) = methods.find(|m| stored.contains(*m)) {
            return Err(fail(format!("`{m}` is both a method and a field")));
        }
        if let Some(f) = stored.iter().find(|f| inherited.contains(*f)) {
            return Err(fail(format!("`{f}` is already a method or `get` in the parent class")));
        }
        if known_parent {
            if let Some(n) = setters.iter().chain(&frozen).find(|n| !stored.contains(*n)) {
                return Err(fail(format!("there's no field `{n}` to set or freeze")));
            }
        }
        if let Some(n) = setters.iter().find(|n| info.frozen.contains(*n)) {
            return Err(fail(format!("`{n}` is frozen, so it can't have a `set`")));
        }

        let mut members = Vec::new();
        if has_body {
            self.pos += 1;
            loop {
                self.skip_newlines();
                if init_at == Some(self.pos) {
                    self.pos = init_end;
                } else if self.peek().kind == TokenKind::Dedent {
                    self.pos += 1;
                    break;
                } else if self.peek().kind == TokenKind::Eof {
                    break;
                } else if self.eat("fn") {
                    members.push(Member::Method(self.function(None)?));
                } else if self.eat("infix") {
                    members.push(Member::Method(self.infix_decl()?));
                } else if self.eat("get") {
                    let name = self.name()?;
                    let (body, scope) = self.body_scope(HashSet::new(), Frame::default())?;
                    members.push(Member::Get { name, scope, body });
                } else if self.eat("set") {
                    let name = self.name()?;
                    self.expect("(")?;
                    let param = self.name()?;
                    if param == "self" {
                        return Err(self.error("`self` is added for you"));
                    }
                    self.expect(")")?;
                    let frame = Frame { no_return: true, ..Frame::default() };
                    let (body, scope) = self.body_scope(HashSet::from([param.clone()]), frame)?;
                    let ends_in_value = matches!(
                        body.last(),
                        Some(Stmt::Expr(_) | Stmt::Try(_) | Stmt::If(IfChain { otherwise: Some(_), .. }))
                    );
                    if !ends_in_value {
                        return Err(self.error("a `set` block must end with the value to store"));
                    }
                    members.push(Member::Set { name, param, scope, body });
                } else if self.eat("frozen") {
                    self.name()?;
                    while self.eat(",") {
                        self.name()?;
                    }
                    self.end_of_line()?;
                } else {
                    return Err(self.error("expected `init`, `fn`, `get`, `set` or `frozen`"));
                }
            }
        }
        let mut info = self.class.take().expect("set above").info;
        info.fields = stored;
        let backed = info.backed.clone();
        self.classes.insert(format!("{}.{name}", self.project.module), info);
        let parent = parent.map(|p| match self.imported.get(&p) {
            Some((module, attr)) => format!("{module}.{attr}"),
            None => p,
        });
        Ok(Stmt::Class(Box::new(Class {
            name,
            singleton,
            parent,
            super_args,
            params,
            init,
            init_scope,
            frozen,
            backed,
            members,
        })))
    }

    /// The full dotted name of something this file refers to by `name`.
    pub(crate) fn full_name(&self, name: &str) -> String {
        match self.paths.get(name) {
            Some(path) => path.clone(),
            None => format!("{}.{name}", self.project.module),
        }
    }

    /// Make every top-level name of this module visible, from all its files.
    pub(crate) fn predeclare(&mut self) {
        let names = self.project.modules[&self.project.module].clone();
        if let Some(methods) = self.project.extensions.get(&self.project.module) {
            self.extensions.extend(methods.iter().cloned());
        }
        if let Some(operators) = self.project.operators.get(&self.project.module) {
            self.method_infix.extend(operators.clone());
        }
        for (name, infix) in names {
            if let Some(bp) = infix {
                self.infix.insert(name.clone(), bp);
            }
            self.scopes[0].insert(name.clone());
            self.predeclared.insert(name);
        }
    }

    /// Parse the top-level item starting at token `start`, which must end at `end`.
    pub(crate) fn item(&mut self, start: usize, end: usize) -> Result<Stmt, ParseError> {
        self.pos = start;
        let stmt = self.statement()?;
        self.skip_newlines();
        if self.pos < end && self.peek().kind != TokenKind::Eof {
            return Err(self.error("unexpected code at the top level"));
        }
        Ok(stmt)
    }

    /// Parse a whole script, where any statement can be at the top level.
    pub(crate) fn script(&mut self) -> Result<Vec<Stmt>, ParseError> {
        let mut body = Vec::new();
        loop {
            self.skip_newlines();
            if self.peek().kind == TokenKind::Eof {
                return Ok(body);
            }
            if self.at("module") {
                return Err(self.error("scripts don't have a `module` line"));
            }
            body.push(self.statement()?);
        }
    }

    /// A full statement, including its line ending.
    fn statement(&mut self) -> Result<Stmt, ParseError> {
        if self.eat("fn") {
            if self.dot_at(1) {
                return self.extension(None);
            }
            return self.function(None);
        }
        if self.eat("infix") {
            return self.infix_decl();
        }
        if self.eat("if") {
            return Ok(Stmt::If(self.if_chain()?));
        }
        if self.eat("try") {
            return Ok(Stmt::Try(self.try_chain()?));
        }
        if self.eat("for") {
            return self.for_loop();
        }
        if self.eat("while") {
            return self.while_loop();
        }
        if self.eat("let") {
            return self.let_stmt();
        }
        if self.eat("class") {
            return self.class_decl(false);
        }
        if self.eat("instance") {
            return self.class_decl(true);
        }
        if self.eat("import") {
            return self.import();
        }
        self.simple_statement(true)
    }

    /// Is the token `offset` places ahead a `.`?
    fn dot_at(&self, offset: usize) -> bool {
        self.tokens.get(self.pos + offset).is_some_and(|t| t.text(self.src) == ".")
    }

    /// After `fn`: `type.method(params) -> ret`, then the body.
    /// `infix` is the binding power when this was declared with `infix fn`.
    fn extension(&mut self, infix: Option<u8>) -> Result<Stmt, ParseError> {
        let span = self.peek().span;
        let ty = self.type_name()?;
        self.expect(".")?;
        let method = self.name()?;
        let target = self.resolve(&ty, span)?;
        let mut params = if self.eat("(") { self.params()? } else { Vec::new() };
        if params.iter().any(|p| p.name == "self") {
            return Err(ParseError { span, message: "`self` is added for you".to_string() });
        }
        if infix.is_some() && params.len() != 1 {
            let message = "an infix extension takes exactly one parameter".to_string();
            return Err(ParseError { span, message });
        }
        // No check on `self`: the dispatcher already picked this by its type.
        params.insert(0, Param { name: "self".to_string(), ty: None, default: None });
        let ret = if self.eat("->") { Some(self.type_name()?) } else { None };
        let names = params.iter().map(|p| p.name.clone()).collect();
        let (body, scope) = self.body_scope(names, Frame::default())?;
        let name = format!("_on_{ty}_{method}");
        let func = Box::new(Stmt::Fn { name, params, ret, scope, body });
        Ok(Stmt::Extension { target, method, func })
    }

    /// After `import`: `a`, `a.b.c` or `..a.b`, then an optional `as name`.
    /// Dots start from this file's folder; the output always uses full paths.
    fn import(&mut self) -> Result<Stmt, ParseError> {
        if self.in_fn {
            return Err(self.error("imports go at the top level"));
        }
        let span = self.peek().span;
        let fail = |message: String| ParseError { span, message };
        // The lexer may read leading dots as `.`, `..` or both.
        let mut dots = 0;
        while self.at(".") || self.at("..") {
            dots += self.bump().text(self.src).len();
        }
        let mut parts = Vec::new();
        if dots > 0 {
            let up = self.project.dir.len().checked_sub(dots - 1);
            let up = up.ok_or_else(|| fail("that path leaves `src`".to_string()))?;
            parts.extend_from_slice(&self.project.dir[..up]);
        }
        parts.push(self.name()?);
        while self.eat(".") {
            parts.push(self.name()?);
        }
        let alias = if self.eat("as") { Some(self.name()?) } else { None };
        self.end_of_line()?;

        let full = parts.join(".");
        let last = parts.pop().expect("at least one part");
        let head = parts.join(".");
        let name = alias.unwrap_or_else(|| last.clone());
        if self.project.modules[&self.project.module].contains_key(&name) {
            return Err(fail(format!("`{name}` is declared in this module; use `as`")));
        }
        self.declare(&name, span).map_err(|mut e| {
            e.message.push_str("; use `as` to import it under another name");
            e
        })?;

        let root = parts.first().unwrap_or(&last);
        let internal = dots > 0
            || self.project.modules.contains_key(root)
            || self.project.packages.contains(root);
        let is_module = if internal {
            self.project.modules.contains_key(&full)
        } else {
            parts.is_empty()
        };
        if internal {
            let target = if is_module { &full } else { &head };
            if *target == self.project.module {
                return Err(fail("files in the same module don't import each other".to_string()));
            }
            let Some(names) = self.project.modules.get(target) else {
                return Err(fail(if self.project.packages.contains(&full) {
                    format!("`{full}` is a folder; import a module inside it")
                } else {
                    format!("there's no module `{}`", if head.is_empty() { &full } else { target })
                }));
            };
            if let Some(methods) = self.project.extensions.get(target) {
                self.extensions.extend(methods.iter().cloned());
            }
            if let Some(operators) = self.project.operators.get(target) {
                for (op, &bp) in operators {
                    if self.infix.contains_key(op) {
                        return Err(fail(format!("`{op}` is both an infix function and an infix method here")));
                    }
                    if self.method_infix.insert(op.clone(), bp).is_some_and(|old| old != bp) {
                        return Err(fail(format!("infix method `{op}` has two different levels here")));
                    }
                }
            }
            if !is_module {
                let Some(infix) = names.get(&last) else {
                    return Err(fail(format!("`{head}` has no `{last}`")));
                };
                if let Some(bp) = *infix {
                    if self.method_infix.contains_key(&name) {
                        return Err(fail(format!("`{name}` is already an infix method; use `as`")));
                    }
                    self.infix.insert(name.clone(), bp);
                }
            }
        }
        self.paths.insert(name.clone(), full);

        // A whole module keeps its own name (or the `as` one).
        if is_module {
            let from = if head.is_empty() { String::new() } else { format!("from {head} ") };
            let rename = if name == last { String::new() } else { format!(" as {name}") };
            self.plain.insert(name);
            return Ok(Stmt::Import(vec![format!("{from}import {last}{rename}")]));
        }
        // Something inside a module: keep hold of the module, so it stays live.
        let mut lines = Vec::new();
        if !internal {
            // It may be a submodule, and a typo fails here.
            lines.push(format!("from {head} import {last} as _loaded"));
        }
        let stem = format!("_{}", parts.join("_"));
        let module = match self.modules.get(&head) {
            Some(module) => module.clone(),
            None => {
                let mut module = stem.clone();
                let mut n = 1;
                while self.modules.values().any(|m| *m == module) {
                    n += 1;
                    module = format!("{stem}{n}");
                }
                self.modules.insert(head.clone(), module.clone());
                module
            }
        };
        let (tail, before) = parts.split_last().expect("there is a module part");
        lines.push(if before.is_empty() {
            format!("import {tail} as {module}")
        } else {
            format!("from {} import {tail} as {module}", before.join("."))
        });
        self.imported.insert(name, (module, last));
        Ok(Stmt::Import(lines))
    }

    /// The statements that can also sit on one line after a `:`, including the
    /// line ending. Only `full` statements may take blocks and `.` lines.
    fn simple_statement(&mut self, full: bool) -> Result<Stmt, ParseError> {
        if self.at("force") && self.force_follows() {
            self.pos += 1;
            return self.force(full);
        }
        if self.eat("raise") {
            return Ok(Stmt::Raise(self.value(full)?));
        }
        if self.at("return") {
            if self.frames.last().is_some_and(|f| f.no_return) {
                return Err(self.error("`init` and `set` can't `return`"));
            }
            if !self.in_fn {
                return Err(self.error("`return` outside a function"));
            }
            self.pos += 1;
            // A bare `return` has nothing after it on its line.
            let bare = matches!(
                self.peek().kind,
                TokenKind::Newline | TokenKind::Dedent | TokenKind::Eof
            );
            if bare {
                self.end_of_line()?;
                return Ok(Stmt::Return(None));
            }
            return Ok(Stmt::Return(Some(self.value(full)?)));
        }
        if self.at("break") || self.at("continue") {
            let word = self.peek().text(self.src);
            if self.loops == 0 {
                return Err(self.error(&format!("`{word}` outside a loop")));
            }
            self.pos += 1;
            self.end_of_line()?;
            return Ok(if word == "break" { Stmt::Break } else { Stmt::Continue });
        }
        // Parse an expression, then see whether an `=` or `+=` follows it.
        let span = self.peek().span;
        let expr = self.expr()?;
        let op = self.peek().text(self.src);
        if op == "=" || COMPOUND.contains(&op) {
            return self.assign(expr, span, full);
        }
        Ok(Stmt::Expr(self.finish_line(expr, full)?))
    }

    /// Is `word` a user-declared infix function or method?
    fn is_infix(&self, word: &str) -> bool {
        self.infix.contains_key(word) || self.method_infix.contains_key(word)
    }

    /// `force` is a soft keyword: a name must come next, and then an `=` on the
    /// same line, before any `:`. So `force = 1`, `force(x)` and the trailing
    /// block `force x: ...` stay ordinary code.
    fn force_follows(&self) -> bool {
        let Some(next) = self.tokens.get(self.pos + 1) else { return false };
        let word = next.text(self.src);
        if next.kind != TokenKind::Name || KEYWORDS.contains(&word) || self.is_infix(word) {
            return false;
        }
        let mut depth = 0i32;
        for token in &self.tokens[self.pos + 1..] {
            match token.text(self.src) {
                "(" | "[" | "{" => depth += 1,
                ")" | "]" | "}" => depth -= 1,
                ":" if depth == 0 => return false,
                op if depth == 0 && (op == "=" || COMPOUND.contains(&op)) => return true,
                _ if depth == 0 && matches!(token.kind, TokenKind::Newline | TokenKind::Eof) => break,
                _ => {}
            }
        }
        false
    }

    /// After `force`: an assignment straight to a field's storage, which skips
    /// `frozen` and `set`.
    fn force(&mut self, full: bool) -> Result<Stmt, ParseError> {
        let span = self.peek().span;
        let target = match self.expr()? {
            Expr::Extension { base, name } => Expr::Member { base, name },
            Expr::Name(n) if self.in_init() && self.class.as_ref().is_some_and(|c| c.info.fields.contains(&n)) => {
                self_member(n)
            }
            other => other,
        };
        let Expr::Member { base, name } = target else {
            let message = "`force` only writes to a field, like `force user.name = ...`".to_string();
            return Err(ParseError { span, message });
        };
        let op = self.bump().text(self.src).to_string();
        if op != "=" && !COMPOUND.contains(&op.as_str()) {
            return Err(ParseError { span, message: "expected `=` after the field".to_string() });
        }
        let value = self.value(full)?;

        // On `self`, the class says where the field lives.
        if let (Expr::Name(b), Some(class)) = (&*base, &self.class) {
            if b == "self" {
                let info = &class.info;
                let target = if info.backed.contains(&name) {
                    Expr::Slot(name)
                } else if info.members.contains(&name) && !info.fields.contains(&name) {
                    let message = format!("`{name}` isn't a stored field, so there's nothing to force");
                    return Err(ParseError { span, message });
                } else {
                    self_member(name)
                };
                return Ok(Stmt::Assign { target, op, value });
            }
        }

        // Any other object could be anything, so decide when the code runs.
        let mut args = vec![*base, Expr::Literal(format!("\"{name}\"")), value];
        let in_place = match op.as_str() {
            "+=" => Some("iadd"),
            "-=" => Some("isub"),
            "*=" => Some("imul"),
            "/=" => Some("itruediv"),
            "%=" => Some("imod"),
            _ => None,
        };
        if let Some(function) = in_place {
            args.push(Expr::Literal(format!("_force_ops.{function}")));
        }
        let callee = Box::new(Expr::Name("_force".to_string()));
        Ok(Stmt::Force(Expr::Call { callee, args }))
    }

    /// The expression that ends a statement, plus its line ending.
    fn value(&mut self, full: bool) -> Result<Expr, ParseError> {
        let expr = self.expr()?;
        self.finish_line(expr, full)
    }

    /// Attach any trailing block, then follow lines that start with `.` or `|>`.
    fn finish_line(&mut self, mut expr: Expr, full: bool) -> Result<Expr, ParseError> {
        if !full {
            self.end_of_line()?;
            return Ok(expr);
        }
        loop {
            if self.block_follows(&expr) {
                expr = self.trailing_block(expr)?;
            } else {
                self.end_of_line()?;
            }
            self.skip_newlines();
            if !self.at(".") && !self.at("|>") {
                return Ok(expr);
            }
            expr = self.continue_expr(expr, PIPE)?;
        }
    }

    /// Is `head` followed by parameters, a `:`, or an indented block?
    fn block_follows(&self, head: &Expr) -> bool {
        if !matches!(head, Expr::Name(_) | Expr::Member { .. } | Expr::Call { .. } | Expr::Extension { .. }) {
            return false;
        }
        match self.peek().kind {
            TokenKind::Name => !KEYWORDS.contains(&self.peek().text(self.src)),
            TokenKind::Newline => self.tokens[self.pos..]
                .iter()
                .find(|t| t.kind != TokenKind::Newline)
                .is_some_and(|t| t.kind == TokenKind::Indent),
            _ => self.at(":"),
        }
    }

    /// Parse `params` and a body, and pass the block as `head`'s last argument.
    fn trailing_block(&mut self, head: Expr) -> Result<Expr, ParseError> {
        let mut params: Vec<String> = Vec::new();
        if self.peek().kind == TokenKind::Name {
            loop {
                let span = self.peek().span;
                let name = self.name()?;
                if params.contains(&name) {
                    return Err(ParseError { span, message: format!("`{name}` is declared twice") });
                }
                params.push(name);
                if !self.eat(",") {
                    break;
                }
            }
        }
        self.blocks += 1;
        let name = format!("_block{}", self.blocks);
        let (body, scope) = self.body_scope(params.iter().cloned().collect(), Frame { is_block: true, ..Frame::default() })?;
        let block = Expr::Block(Box::new(Block { name, params, scope, body }));
        Ok(match head {
            Expr::Call { callee, mut args } => {
                // Python wants positional arguments before named ones.
                let at = args.iter().position(|a| matches!(a, Expr::Keyword { .. }));
                args.insert(at.unwrap_or(args.len()), block);
                Expr::Call { callee, args }
            }
            other => Expr::Call { callee: Box::new(other), args: vec![block] },
        })
    }

    /// The body of a function or block, in its own scope. It can `return`, but
    /// it can't `break` out of a loop that it sits inside.
    fn body_scope(
        &mut self,
        params: HashSet<String>,
        frame: Frame,
    ) -> Result<(Vec<Stmt>, Frame), ParseError> {
        let saved_loops = self.loops;
        let saved_in_fn = self.in_fn;
        self.loops = 0;
        self.in_fn = true;
        self.scopes.push(params);
        self.loop_locals.push(HashSet::new());
        self.frames.push(frame);
        let body = self.branch_body();
        self.scopes.pop();
        self.loop_locals.pop();
        let frame = self.frames.pop().expect("pushed above");
        self.loops = saved_loops;
        self.in_fn = saved_in_fn;
        Ok((body?, frame))
    }

    /// After `infix`: an optional level like `(sum)`, then `fn ...`.
    /// The default level is `compare`; the others are `sum` and `product`.
    fn infix_decl(&mut self) -> Result<Stmt, ParseError> {
        let mut bp = COMPARE;
        if self.eat("(") {
            bp = match self.peek().text(self.src) {
                "compare" => COMPARE,
                "sum" => SUM,
                "product" => PRODUCT,
                _ => return Err(self.error("expected `compare`, `sum` or `product`")),
            };
            self.pos += 1;
            self.expect(")")?;
        }
        self.expect("fn")?;
        if self.dot_at(1) {
            if self.in_fn {
                return Err(self.error("extension functions go at the top level"));
            }
            return self.extension(Some(bp));
        }
        self.function(Some(bp))
    }

    /// After `fn`: `name`, optional `(params)`, optional `-> type`, then the body.
    /// `infix` is the binding power when this was declared with `infix fn`.
    fn function(&mut self, infix: Option<u8>) -> Result<Stmt, ParseError> {
        let span = self.peek().span;
        let name = self.name()?;
        // A nested `fn` is a local name. Top-level ones are predeclared, and
        // methods are members; neither is parsed with `in_fn` set.
        let nested = self.in_fn;
        if nested {
            self.declare(&name, span)?;
        }
        let params = if self.eat("(") { self.params()? } else { Vec::new() };
        let ret = if self.eat("->") { Some(self.type_name()?) } else { None };
        if let Some(bp) = infix {
            if self.class.is_some() && !self.in_fn {
                // The class lookahead already registered it.
                if params.len() != 1 {
                    return Err(self.error("an infix method takes exactly one parameter"));
                }
            } else {
                if params.len() != 2 {
                    return Err(self.error("an infix function takes exactly two parameters"));
                }
                if self.method_infix.contains_key(&name) {
                    let message = format!("`{name}` is already an infix method");
                    return Err(ParseError { span, message });
                }
                // Register before parsing the body, so the function can use itself infix.
                self.infix.insert(name.clone(), bp);
            }
        }
        // The function's own scope starts with its parameters.
        let names = params.iter().map(|p| p.name.clone()).collect();
        let (body, scope) = self.body_scope(names, Frame::default())?;
        if nested {
            self.mark_loop_local(&name);
        }
        Ok(Stmt::Fn { name, params, ret, scope, body })
    }

    /// Parameters after the `(`, up to and including the `)`.
    fn params(&mut self) -> Result<Vec<Param>, ParseError> {
        let start = self.peek().span;
        let mut params = Vec::new();
        let mut defaults = Vec::new();
        while !self.eat(")") {
            let span = self.peek().span;
            let name = self.name()?;
            // In a class but not in a body yet: this is a method's parameter list.
            if name == "self" && self.class.is_some() && !self.in_fn {
                return Err(ParseError { span, message: "`self` is added for you".to_string() });
            }
            if params.iter().any(|p: &Param| p.name == name) {
                return Err(ParseError { span, message: format!("`{name}` is declared twice") });
            }
            let ty = if self.eat(":") { Some(self.type_ref()?) } else { None };
            let earlier = params.iter().map(|p: &Param| p.name.clone()).collect();
            let default = self.default_value(earlier, &mut defaults)?;
            params.push(Param { name, ty, default });
            if !self.eat(",") {
                self.expect(")")?;
                break;
            }
        }
        self.check_defaults(params.iter(), &defaults, start)?;
        self.check_shadowing(params.iter(), start)?;
        Ok(params)
    }

    /// An optional `= expr` after a parameter. It runs inside the function, so it
    /// can see the parameters before it. `ranges` records which tokens it used.
    fn default_value(
        &mut self,
        earlier: HashSet<String>,
        ranges: &mut Vec<(usize, usize)>,
    ) -> Result<Option<Expr>, ParseError> {
        if !self.eat("=") {
            return Ok(None);
        }
        let start = self.pos;
        self.scopes.push(earlier);
        self.loop_locals.push(HashSet::new());
        let value = self.expr();
        self.scopes.pop();
        self.loop_locals.pop();
        ranges.push((start, self.pos));
        value.map(Some)
    }

    /// Defaults come last, and can't use their own or a later parameter.
    /// `ranges` has one entry for each parameter with a default, in order.
    fn check_defaults<'p>(
        &self,
        params: impl Iterator<Item = &'p Param>,
        ranges: &[(usize, usize)],
        span: Span,
    ) -> Result<(), ParseError> {
        let params: Vec<&Param> = params.collect();
        let fail = |message: String| Err(ParseError { span, message });
        let Some(first) = params.iter().position(|p| p.default.is_some()) else { return Ok(()) };
        if let Some(p) = params[first..].iter().find(|p| p.default.is_none()) {
            return fail(format!("`{}` needs a default, because it follows one that has one", p.name));
        }
        let text = |i: usize| self.tokens[i].text(self.src);
        for (n, &(start, end)) in ranges.iter().enumerate() {
            for i in start..end {
                // Skip `x.name` and `f(name = ...)`, which aren't the parameter.
                if text(i - 1) == "." || text(i + 1) == "=" {
                    continue;
                }
                if let Some(p) = params[first + n..].iter().find(|p| p.name == text(i)) {
                    return fail(format!("a default can't use `{}`, which isn't set yet", p.name));
                }
            }
        }
        Ok(())
    }

    /// A parameter's type, turned into what `isinstance` needs.
    fn type_ref(&mut self) -> Result<TypeRef, ParseError> {
        let span = self.peek().span;
        let name = self.type_name()?;
        if self.project.instances.contains(&self.full_name(&name)) {
            let message = format!("`{name}` is an `instance`, not a type");
            return Err(ParseError { span, message });
        }
        let python = match self.imported.get(&name) {
            Some((module, attr)) => format!("{module}.{attr}"),
            None if UNIT_TYPES.contains(&name.as_str()) => "type(None)".to_string(),
            // An int is fine where a float is wanted.
            None if name == "float" => "(float, int)".to_string(),
            None => name.clone(),
        };
        Ok(TypeRef { name, python })
    }

    /// A parameter called `str` would hide the type `str` from its own check.
    fn check_shadowing<'p>(
        &self,
        params: impl Iterator<Item = &'p Param> + Clone,
        span: Span,
    ) -> Result<(), ParseError> {
        for ty in params.clone().filter_map(|p| p.ty.as_ref()) {
            let mut used = ty.python.split(['(', ')', ',', ' ']).filter_map(|s| s.split('.').next());
            let clash = used.find(|word| params.clone().any(|p| p.name == *word));
            if let Some(word) = clash {
                let message = format!("a parameter called `{word}` hides the type `{}`", ty.name);
                return Err(ParseError { span, message });
            }
        }
        Ok(())
    }

    fn type_name(&mut self) -> Result<String, ParseError> {
        let token = self.peek();
        let text = token.text(self.src);
        if token.kind != TokenKind::Name || KEYWORDS.contains(&text) {
            return Err(self.error("expected a type"));
        }
        self.pos += 1;
        Ok(text.to_string())
    }

    /// After `let`: `name = expr`, or `name = if ...`.
    fn let_stmt(&mut self) -> Result<Stmt, ParseError> {
        let span = self.peek().span;
        let name = self.name()?;
        let field = self.in_init() && self.loops == 0;
        if !field {
            self.declare(&name, span)?;
        } else if self.class.as_ref().is_some_and(|c| c.params.contains(&name)) {
            return Err(ParseError { span, message: format!("`{name}` is already declared") });
        }
        self.expect("=")?;
        if self.eat("if") {
            let chain = self.if_chain()?;
            let name = self.finish_let(name, field);
            return Ok(Stmt::LetIf { name, chain });
        }
        if self.eat("try") {
            let chain = self.try_chain()?;
            let name = self.finish_let(name, field);
            return Ok(Stmt::LetTry { name, chain });
        }
        let value = self.value(true)?;
        let name = self.finish_let(name, field);
        Ok(Stmt::Let { name, value })
    }

    /// Record a `let` once it has its value, and give the Python target for it.
    fn finish_let(&mut self, name: String, field: bool) -> String {
        if !field {
            self.mark_loop_local(&name);
            return name;
        }
        let info = &mut self.class.as_mut().expect("a field is in a class").info;
        info.members.insert(name.clone());
        info.fields.insert(name.clone());
        // Storing directly means a `let` never runs the field's `set`.
        if info.backed.contains(&name) {
            slot(&name)
        } else {
            format!("self.{name}")
        }
    }

    /// After `if`: the condition and body, then any `elif`s, then an optional `else`.
    fn if_chain(&mut self) -> Result<IfChain, ParseError> {
        // Branches are alternatives, so each one starts from the names that were
        // in scope before the chain. Afterwards, every name any branch declared
        // stays in scope, like Python.
        let before = self.scope_mut().clone();
        let mut after = before.clone();
        let mut branches = Vec::new();
        let cond = self.expr()?;
        branches.push((cond, self.scoped_branch(&before, &mut after)?));
        let mut otherwise = None;
        loop {
            // An inline branch has already eaten its newline, and a block its
            // dedent, so skip any blank lines before looking for the next branch.
            self.skip_newlines();
            if self.eat("elif") {
                let cond = self.expr()?;
                branches.push((cond, self.scoped_branch(&before, &mut after)?));
            } else if self.eat("else") {
                otherwise = Some(self.scoped_branch(&before, &mut after)?);
                break;
            } else {
                break;
            }
        }
        *self.scope_mut() = after;
        Ok(IfChain { branches, otherwise })
    }

    /// One branch of an `if` chain. Names it declares are added to `after`.
    fn scoped_branch(
        &mut self,
        before: &HashSet<String>,
        after: &mut HashSet<String>,
    ) -> Result<Vec<Stmt>, ParseError> {
        *self.scope_mut() = before.clone();
        let body = self.branch_body()?;
        after.extend(self.scope_mut().iter().cloned());
        Ok(body)
    }

    /// After `try`: the body, any `except`s, then an optional `finally`.
    fn try_chain(&mut self) -> Result<TryChain, ParseError> {
        // Scoped like `if`: the body and each `except` are alternatives.
        let before = self.scope_mut().clone();
        let mut after = before.clone();
        let body = self.scoped_branch(&before, &mut after)?;
        let mut handlers: Vec<Except> = Vec::new();
        loop {
            self.skip_newlines();
            if !self.at("except") {
                break;
            }
            if handlers.last().is_some_and(|h| h.kinds.is_empty()) {
                return Err(self.error("a bare `except` must be the last one"));
            }
            self.pos += 1;
            *self.scope_mut() = before.clone();
            let bare = self.at(":") || self.peek().kind == TokenKind::Newline;
            let kinds = if bare {
                Vec::new()
            } else if self.eat("(") {
                let kinds = self.args()?;
                if kinds.iter().any(|k| matches!(k, Expr::Keyword { .. })) {
                    return Err(self.error("`except` takes types, not named arguments"));
                }
                kinds
            } else {
                vec![self.expr()?]
            };
            let mut name = None;
            if !kinds.is_empty() && self.eat("as") {
                let span = self.peek().span;
                let new = self.name()?;
                // Python deletes this name after the block, so it can't reuse one.
                if self.find(&new).is_some() {
                    return Err(ParseError { span, message: format!("`{new}` is already declared") });
                }
                self.declare(&new, span)?;
                // Treated like a loop variable, so trailing blocks capture it.
                self.loop_locals.last_mut().expect("there is always a module scope").insert(new.clone());
                name = Some(new);
            }
            let body = self.branch_body()?;
            if let Some(name) = &name {
                self.scope_mut().remove(name);
                self.loop_locals.last_mut().expect("there is always a module scope").remove(name);
            }
            after.extend(self.scope_mut().iter().cloned());
            handlers.push(Except { kinds, name, body });
        }
        *self.scope_mut() = after;
        let finally = if self.eat("finally") { Some(self.branch_body()?) } else { None };
        if handlers.is_empty() && finally.is_none() {
            return Err(self.error("`try` needs an `except` or a `finally`"));
        }
        Ok(TryChain { body, handlers, finally })
    }

    /// A loop body. Leaving the outermost loop ends all per-iteration names.
    fn loop_body(&mut self) -> Result<Vec<Stmt>, ParseError> {
        self.loops += 1;
        let body = self.branch_body();
        self.loops -= 1;
        if self.loops == 0 {
            self.loop_locals.last_mut().expect("there is always a module scope").clear();
        }
        body
    }

    /// After `while`: the condition, then the body.
    fn while_loop(&mut self) -> Result<Stmt, ParseError> {
        let cond = self.expr()?;
        let body = self.loop_body()?;
        Ok(Stmt::While { cond, body })
    }

    /// After `for`: `name in expr`, then the body.
    fn for_loop(&mut self) -> Result<Stmt, ParseError> {
        let span = self.peek().span;
        let var = self.name()?;
        self.declare(&var, span)?;
        self.expect("in")?;
        let iter = self.expr()?;
        self.loop_locals.last_mut().expect("there is always a module scope").insert(var.clone());
        let body = self.loop_body()?;
        // The loop variable only lives for the loop, so a later `for i` is fine.
        self.scope_mut().remove(&var);
        self.loop_locals.last_mut().expect("there is always a module scope").remove(&var);
        Ok(Stmt::For { var, iter, body })
    }

    /// Either `: statement` on the same line, or a newline and an indented block.
    fn branch_body(&mut self) -> Result<Vec<Stmt>, ParseError> {
        // A `:` at the end of a line is fine too: it just opens a block, same as
        // having no colon at all.
        if self.eat(":") && !matches!(self.peek().kind, TokenKind::Newline | TokenKind::Eof) {
            return Ok(vec![self.simple_statement(false)?]);
        }
        self.end_of_line()?;
        self.block()
    }

    /// `Indent`, one or more statements, `Dedent`.
    fn block(&mut self) -> Result<Vec<Stmt>, ParseError> {
        self.skip_newlines();
        if self.peek().kind != TokenKind::Indent {
            // Point at the line that needs the block, not at whatever comes next.
            let header = self.tokens[..self.pos.min(self.tokens.len())]
                .iter()
                .rev()
                .find(|t| !matches!(t.kind, TokenKind::Newline | TokenKind::Indent | TokenKind::Dedent));
            let span = header.map_or(self.peek().span, |t| t.span);
            return Err(ParseError { span, message: "expected an indented block".to_string() });
        }
        self.pos += 1;
        let mut body = Vec::new();
        loop {
            self.skip_newlines();
            match self.peek().kind {
                TokenKind::Dedent => {
                    self.pos += 1;
                    return Ok(body);
                }
                TokenKind::Eof => return Ok(body),
                _ => {
                    if self.at("fn") && self.dot_at(2) {
                        return Err(self.error("extension functions go at the top level"));
                    }
                    body.push(self.statement()?);
                }
            }
        }
    }

    fn name(&mut self) -> Result<String, ParseError> {
        let token = self.peek();
        let text = token.text(self.src);
        if token.kind != TokenKind::Name || KEYWORDS.contains(&text) {
            return Err(self.error("expected a name"));
        }
        if PYTHON_ONLY.contains(&text) {
            return Err(self.error(&format!("`{text}` is reserved by Python")));
        }
        if text.starts_with("_f_") || text.starts_with("_force") {
            return Err(self.error("names starting with `_f_` or `_force` are reserved"));
        }
        self.pos += 1;
        Ok(text.to_string())
    }

    fn end_of_line(&mut self) -> Result<(), ParseError> {
        match self.peek().kind {
            TokenKind::Newline => {
                self.pos += 1;
                Ok(())
            }
            TokenKind::Eof => Ok(()),
            _ => Err(self.error("expected end of line")),
        }
    }

    fn skip_newlines(&mut self) {
        while self.peek().kind == TokenKind::Newline {
            self.pos += 1;
        }
    }

    pub fn expr(&mut self) -> Result<Expr, ParseError> {
        self.expr_bp(PIPE)
    }

    /// Parse an expression whose operators bind at least as tightly as `min`.
    fn expr_bp(&mut self, min: u8) -> Result<Expr, ParseError> {
        let lhs = self.prefix()?;
        self.continue_expr(lhs, min)
    }

    /// Everything that can follow an already parsed `lhs`.
    fn continue_expr(&mut self, mut lhs: Expr, min: u8) -> Result<Expr, ParseError> {
        loop {
            if self.eat("(") {
                let args = self.args()?;
                lhs = Expr::Call { callee: Box::new(lhs), args };
                continue;
            }
            if self.eat("[") {
                let index = self.expr()?;
                self.expect("]")?;
                lhs = Expr::Index { base: Box::new(lhs), index: Box::new(index) };
                continue;
            }
            if self.eat(".") {
                let name = self.name()?;
                let base = Box::new(lhs);
                lhs = if self.extensions.contains(&name) {
                    Expr::Extension { base, name }
                } else {
                    Expr::Member { base, name }
                };
                continue;
            }
            if min <= PIPE && self.eat("|>") {
                lhs = self.pipe_into(lhs)?;
                continue;
            }
            let op = self.peek().text(self.src);
            // Built-in operators first, then user-declared infix functions.
            let user = || self.infix.get(op).or_else(|| self.method_infix.get(op)).copied();
            let Some(bp) = binding_power(op).or_else(user) else {
                break;
            };
            if bp < min {
                break;
            }
            if bp == RANGE && matches!(lhs, Expr::Range { .. }) {
                return Err(self.error("ranges can't be chained"));
            }
            let op_span = self.peek().span;
            self.pos += 1;
            // `bp + 1` makes operators left-associative; `^` groups to the right.
            let rhs = self.expr_bp(if bp == POWER { bp } else { bp + 1 })?;
            lhs = if bp == RANGE {
                Expr::Range {
                    start: Box::new(lhs),
                    end: Box::new(rhs),
                    inclusive: op == "..=",
                }
            } else if binding_power(op).is_some() {
                Expr::Binary {
                    op: op.to_string(),
                    lhs: Box::new(lhs),
                    rhs: Box::new(rhs),
                }
            } else if self.method_infix.contains_key(op) {
                // `a dot b` is `a.dot(b)`, going through the dispatcher for extensions.
                let (base, name) = (Box::new(lhs), op.to_string());
                let callee = if self.extensions.contains(&name) {
                    Expr::Extension { base, name }
                } else {
                    Expr::Member { base, name }
                };
                Expr::Call { callee: Box::new(callee), args: vec![rhs] }
            } else {
                // `a divides b` is just `divides(a, b)`; nothing later needs to know.
                Expr::Call {
                    callee: Box::new(self.resolve(op, op_span)?),
                    args: vec![lhs, rhs],
                }
            };
        }
        Ok(lhs)
    }

    /// After `|>`: `x |> f` is `f(x)`, and `x |> f(a)` is `f(x, a)`.
    fn pipe_into(&mut self, value: Expr) -> Result<Expr, ParseError> {
        let span = self.peek().span;
        // `ATOM` allows calls, `.name` and `[i]`, but no operators.
        let call = match self.expr_bp(ATOM)? {
            Expr::Call { callee, mut args } => {
                args.insert(0, value);
                Expr::Call { callee, args }
            }
            callee @ (Expr::Name(_) | Expr::Member { .. } | Expr::Extension { .. } | Expr::Index { .. }) => {
                Expr::Call { callee: Box::new(callee), args: vec![value] }
            }
            _ => return Err(ParseError { span, message: "expected a function after `|>`".to_string() }),
        };
        // `x |> f + 1` could be read two ways, so ask for parentheses.
        let next = self.peek().text(self.src);
        if binding_power(next).is_some() || self.is_infix(next) {
            return Err(self.error(&format!("put the pipeline in parentheses to use `{next}` on its result")));
        }
        Ok(call)
    }

    /// Whatever can start an expression.
    fn prefix(&mut self) -> Result<Expr, ParseError> {
        if self.eat("-") {
            let operand = Box::new(self.expr_bp(UNARY)?);
            return Ok(Expr::Unary { op: "-".to_string(), operand });
        }
        if self.eat("not") {
            let operand = Box::new(self.expr_bp(NOT)?);
            return Ok(Expr::Unary { op: "not".to_string(), operand });
        }
        if self.eat("[") {
            // `[:]` is the empty dict.
            if self.eat(":") {
                self.expect("]")?;
                return Ok(Expr::Dict(Vec::new()));
            }
            if self.eat("]") {
                return Ok(Expr::List(Vec::new()));
            }
            let first = self.expr()?;
            if self.eat(":") {
                let mut pairs = vec![(first, self.expr()?)];
                while !self.eat("]") {
                    self.expect(",")?;
                    if self.eat("]") {
                        break;
                    }
                    let key = self.expr()?;
                    self.expect(":")?;
                    pairs.push((key, self.expr()?));
                }
                return Ok(Expr::Dict(pairs));
            }
            let mut items = vec![first];
            while !self.eat("]") {
                self.expect(",")?;
                if self.eat("]") {
                    break;
                }
                items.push(self.expr()?);
            }
            return Ok(Expr::List(items));
        }
        if self.eat("true") {
            return Ok(Expr::Bool(true));
        }
        if self.eat("false") {
            return Ok(Expr::Bool(false));
        }
        if self.eat("(") {
            let inner = self.expr()?;
            self.expect(")")?;
            return Ok(inner);
        }
        let token = self.peek();
        let text = token.text(self.src);
        let expr = match token.kind {
            TokenKind::Int | TokenKind::Float | TokenKind::Str => Expr::Literal(text.to_string()),
            TokenKind::Name if !KEYWORDS.contains(&text) => {
                self.pos += 1;
                return self.resolve(text, token.span);
            }
            _ => return Err(self.error("expected an expression")),
        };
        self.pos += 1;
        Ok(expr)
    }

    /// Arguments after the `(`, up to and including the `)`.
    fn args(&mut self) -> Result<Vec<Expr>, ParseError> {
        let mut args = Vec::new();
        let mut keywords = HashSet::new();
        while !self.eat(")") {
            let named = self.peek().kind == TokenKind::Name
                && self.tokens.get(self.pos + 1).is_some_and(|t| t.text(self.src) == "=");
            if named {
                let name = self.name()?;
                if !keywords.insert(name.clone()) {
                    return Err(self.error(&format!("`{name}` is given twice")));
                }
                self.pos += 1;
                let value = Box::new(self.expr()?);
                args.push(Expr::Keyword { name, value });
            } else if !keywords.is_empty() {
                return Err(self.error("positional arguments go before named ones"));
            } else {
                args.push(self.expr()?);
            }
            if !self.eat(",") {
                self.expect(")")?;
                break;
            }
        }
        Ok(args)
    }
}

fn self_member(name: String) -> Expr {
    Expr::Member { base: Box::new(Expr::Name("self".to_string())), name }
}

pub(crate) fn slot(name: &str) -> String {
    format!("self._f_{name}")
}

