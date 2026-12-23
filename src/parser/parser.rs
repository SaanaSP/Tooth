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

//None-type annotations
const UNIT_TYPES: &[&str] = &["None", "null", "void"];

// Binding powers: a higher number binds tighter.
// RANGE is the loosest, so `1..n + 1` means `1..(n + 1)`.
// `or`, `and`, `not` and comparisons follow Python's order, so the Python we
// emit needs no extra parentheses. The gaps leave room for more levels later.
// ↑ What the boss said
const RANGE: u8 = 10;
const OR: u8 = 20;
const AND: u8 = 30;
const NOT: u8 = 40;
const COMPARE: u8 = 50;
const SUM: u8 = 60;
const PRODUCT: u8 = 70;
const UNARY: u8 = 80;
const POWER: u8 = 85;
const ATOM: u8 = 90;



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
    pub params: Vec<(String, bool)>,
    pub init: Vec<Stmt>,
    pub init_scope: Frame,
    pub frozen: Vec<String>,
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
    /// Kept in the tree for later (type checking, annotations); not emitted yet.
    pub ty: Option<String>,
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

fn binding_power(op: &str) -> Option<u8> {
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
    /// `tokens` must end with an `Eof` token.
    pub fn new(src: &'a str, tokens: Vec<Token>) -> Self {
        Self {
            src,
            tokens,
            pos: 0,
            loops: 0,
            in_fn: false,
            infix: HashMap::new(),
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
        let mut params: Vec<(String, bool)> = Vec::new();
        if singleton && self.at("(") {
            return Err(self.error("an `instance` takes no constructor arguments"));
        }
        if self.eat("(") {
            while !self.eat(")") {
                let is_let = self.eat("let");
                let param = self.name()?;
                if params.iter().any(|(p, _)| *p == param) {
                    return Err(fail(format!("`{param}` is declared twice")));
                }
                if self.eat(":") {
                    self.type_name()?;
                }
                params.push((param, is_let));
                if !self.eat(",") {
                    self.expect(")")?;
                    break;
                }
            }
        }
        let all: HashSet<String> = params.iter().map(|(p, _)| p.clone()).collect();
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
        let mut stored = info.fields.clone();
        stored.extend(params.iter().filter(|(_, l)| *l).map(|(p, _)| p.clone()));
        info.fields = stored.iter().chain(&setters).cloned().collect();
        info.members.extend(info.fields.clone());
        info.members.extend(defined.iter().cloned());
        info.members.extend(frozen.iter().cloned());
        info.frozen.extend(frozen.iter().cloned());
        let ctor_only: HashSet<String> =
            params.iter().filter(|(_, l)| !*l).map(|(p, _)| p.clone()).collect();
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
                } else if self.eat("get") {
                    let name = self.name()?;
                    let (body, scope) = self.body_scope(HashSet::new(), Frame::default())?;
                    members.push(Member::Get { name, scope, body });
                } else if self.eat("set") {
                    let name = self.name()?;
                    self.expect("(")?;
                    let param = self.name()?;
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

    /// A full statement, including its line ending.
    fn statement(&mut self) -> Result<Stmt, ParseError> {
        if self.eat("fn") {
            if self.dot_at(1) {
                return self.extension();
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
    fn extension(&mut self) -> Result<Stmt, ParseError> {
        let span = self.peek().span;
        let ty = self.type_name()?;
        self.expect(".")?;
        let method = self.name()?;
        let target = self.resolve(&ty, span)?;
        let mut params = if self.eat("(") { self.params()? } else { Vec::new() };
        if params.iter().any(|p| p.name == "self") {
            return Err(ParseError { span, message: "`self` is added for you".to_string() });
        }
        params.insert(0, Param { name: "self".to_string(), ty: Some(ty.clone()) });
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
                return Err(fail(format!("there's no module `{target}`")));
            };
            if let Some(methods) = self.project.extensions.get(target) {
                self.extensions.extend(methods.iter().cloned());
            }
            if !is_module {
                let Some(infix) = names.get(&last) else {
                    return Err(fail(format!("`{head}` has no `{last}`")));
                };
                if let Some(bp) = *infix {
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

    /// The expression that ends a statement, plus its line ending.
    fn value(&mut self, full: bool) -> Result<Expr, ParseError> {
        let expr = self.expr()?;
        self.finish_line(expr, full)
    }

    /// Attach any trailing block, then follow lines that start with `.`.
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
            if !self.at(".") {
                return Ok(expr);
            }
            expr = self.continue_expr(expr, RANGE)?;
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
                args.push(block);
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
        self.function(Some(bp))
    }

    /// After `fn`: `name`, optional `(params)`, optional `-> type`, then the body.
    /// `infix` is the binding power when this was declared with `infix fn`.
    fn function(&mut self, infix: Option<u8>) -> Result<Stmt, ParseError> {
        let name = self.name()?;
        let params = if self.eat("(") { self.params()? } else { Vec::new() };
        let ret = if self.eat("->") { Some(self.type_name()?) } else { None };
        if let Some(bp) = infix {
            if params.len() != 2 {
                return Err(self.error("an infix function takes exactly two parameters"));
            }
            // Register before parsing the body, so the function can use itself infix.
            self.infix.insert(name.clone(), bp);
        }
        // The function's own scope starts with its parameters.
        let names = params.iter().map(|p| p.name.clone()).collect();
        let (body, scope) = self.body_scope(names, Frame::default())?;
        Ok(Stmt::Fn { name, params, ret, scope, body })
    }

    /// Parameters after the `(`, up to and including the `)`.
    fn params(&mut self) -> Result<Vec<Param>, ParseError> {
        let mut params = Vec::new();
        while !self.eat(")") {
            let span = self.peek().span;
            let name = self.name()?;
            if params.iter().any(|p: &Param| p.name == name) {
                return Err(ParseError { span, message: format!("`{name}` is declared twice") });
            }
            let ty = if self.eat(":") { Some(self.type_name()?) } else { None };
            params.push(Param { name, ty });
            if !self.eat(",") {
                self.expect(")")?;
                break;
            }
        }
        Ok(params)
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
        slot(&name)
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
                self.args()?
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
            return Err(self.error("expected an indented block"));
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
        self.expr_bp(RANGE)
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
            let op = self.peek().text(self.src);
            // Built-in operators first, then user-declared infix functions.
            let Some(bp) = binding_power(op).or_else(|| self.infix.get(op).copied()) else {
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
            let mut items = Vec::new();
            while !self.eat("]") {
                items.push(self.expr()?);
                if !self.eat(",") {
                    self.expect("]")?;
                    break;
                }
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
        while !self.eat(")") {
            args.push(self.expr()?);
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

fn slot(name: &str) -> String {
    format!("vars(self)[\"{name}\"]")
}

/// Turn an expression into Python, adding parentheses only where needed.
/// Pass `RANGE` (the loosest level) when the expression stands on its own.
pub fn emit(expr: &Expr, min: u8) -> String {
    let (code, bp) = match expr {
        Expr::Literal(text) | Expr::Name(text) => (text.clone(), ATOM),
        // The `def` is written separately, by `emit_blocks`.
        Expr::Block(block) => (block.name.clone(), ATOM),
        Expr::Slot(name) => (slot(name), ATOM),
        Expr::Bool(value) => ((if *value { "True" } else { "False" }).to_string(), ATOM),
        Expr::Unary { op, operand } => {
            // `not` is a word, so it needs a space before its operand; `-` doesn't.
            let (bp, sep) = if op == "not" { (NOT, " ") } else { (UNARY, "") };
            (format!("{op}{sep}{}", emit(operand, bp)), bp)
        }
        Expr::Binary { op, lhs, rhs } => {
            let bp = binding_power(op).expect("parser only builds known operators");
            if bp == POWER {
                let code = format!("{} ** {}", emit(lhs, bp + 1), emit(rhs, UNARY));
                return if bp < min { format!("({code})") } else { code };
            }
            // Python chains `a < b < c`, so nested comparisons need parentheses.
            let left = if bp == COMPARE { bp + 1 } else { bp };
            (format!("{} {op} {}", emit(lhs, left), emit(rhs, bp + 1)), bp)
        }
        Expr::Range { start, end, inclusive } => {
            let stop = exclusive_end(end, *inclusive);
            (format!("range({}, {stop})", emit(start, RANGE)), ATOM)
        }
        Expr::Member { base, name } => (format!("{}.{name}", emit(base, ATOM)), ATOM),
        Expr::Extension { base, name } => (format!("_ext_{name}({})", emit(base, RANGE)), ATOM),
        Expr::List(items) => {
            let items: Vec<String> = items.iter().map(|i| emit(i, RANGE)).collect();
            (format!("[{}]", items.join(", ")), ATOM)
        }
        Expr::Index { base, index } => {
            // A range inside brackets is a slice: `xs[1..3]` is `xs[1:3]`.
            let inside = match &**index {
                Expr::Range { start, end, inclusive } => {
                    format!("{}:{}", emit(start, RANGE), exclusive_end(end, *inclusive))
                }
                other => emit(other, RANGE),
            };
            (format!("{}[{inside}]", emit(base, ATOM)), ATOM)
        }
        Expr::Call { callee, args } => {
            let args: Vec<String> = args.iter().map(|a| emit(a, RANGE)).collect();
            (format!("{}({})", emit(callee, ATOM), args.join(", ")), ATOM)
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
            emit_def(&block.name, &params, &block.scope, &block.body, Sink::Return, depth, out);
        }
    }
}

fn emit_def(
    name: &str,
    params: &[String],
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
    emit_block(body, depth + 1, out, sink);
}

/// The end of a range or slice as Python wants it: Python stops *before* the
/// end, so `..=` needs a `+ 1`. Integer literals are folded (`10` becomes `11`).
fn exclusive_end(end: &Expr, inclusive: bool) -> String {
    if !inclusive {
        return emit(end, RANGE);
    }
    if let Expr::Literal(text) = end {
        if let Some(n) = text.parse::<i64>().ok().and_then(|n| n.checked_add(1)) {
            return n.to_string();
        }
    }
    format!("{} + 1", emit(end, SUM))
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
    out
}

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
        out.push_str(&format!("{pad}{keyword} {}:\n", emit(cond, RANGE)));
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
        let kinds: Vec<String> = handler.kinds.iter().map(|k| emit(k, RANGE)).collect();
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
        | Stmt::Raise(expr) => {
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
            let code = emit(expr, RANGE);
            match sink {
                Sink::Discard => out.push_str(&format!("{pad}{code}\n")),
                Sink::Return => out.push_str(&format!("{pad}return {code}\n")),
                Sink::Assign(name) => out.push_str(&format!("{pad}{name} = {code}\n")),
            }
        }
        // An `if` in last position passes the sink down into its branches.
        Stmt::If(chain) => emit_chain(chain, depth, out, sink),
        Stmt::Try(chain) => emit_try(chain, depth, out, sink),
        Stmt::LetTry { name, chain } => emit_try(chain, depth, out, Sink::Assign(name)),
        Stmt::Fn { name, params, ret, scope, body } => {
            let params: Vec<String> = params.iter().map(|p| p.name.clone()).collect();
            let body_sink = match ret {
                Some(ty) if UNIT_TYPES.contains(&ty.as_str()) => Sink::Discard,
                _ => Sink::Return,
            };
            emit_def(name, &params, scope, body, body_sink, depth, out);
        }
        Stmt::Let { name, value } => {
            out.push_str(&format!("{pad}{name} = {}\n", emit(value, RANGE)));
        }
        Stmt::Assign { target, op, value } => {
            let (target, value) = (emit(target, RANGE), emit(value, RANGE));
            out.push_str(&format!("{pad}{target} {op} {value}\n"));
        }
        Stmt::While { cond, body } => {
            out.push_str(&format!("{pad}while {}:\n", emit(cond, RANGE)));
            emit_block(body, depth + 1, out, Sink::Discard);
        }
        Stmt::LetIf { name, chain } => emit_chain(chain, depth, out, Sink::Assign(name)),
        Stmt::For { var, iter, body } => {
            out.push_str(&format!("{pad}for {var} in {}:\n", emit(iter, RANGE)));
            emit_block(body, depth + 1, out, Sink::Discard);
        }
        Stmt::Return(None) => out.push_str(&format!("{pad}return\n")),
        Stmt::Return(Some(expr)) => {
            out.push_str(&format!("{pad}return {}\n", emit(expr, RANGE)));
        }
        Stmt::Break => out.push_str(&format!("{pad}break\n")),
        Stmt::Continue => out.push_str(&format!("{pad}continue\n")),
        Stmt::Raise(expr) => out.push_str(&format!("{pad}raise {}\n", emit(expr, RANGE))),
        Stmt::Import(lines) => {
            for line in lines {
                out.push_str(&format!("{pad}{line}\n"));
            }
        }
        Stmt::Class(class) => emit_class(class, depth, out),
        Stmt::Extension { target, method, func } => {
            emit_stmt(func, depth, out, Sink::Discard);
            if let Stmt::Fn { name, .. } = &**func {
                let target = emit(target, RANGE);
                out.push_str(&format!(
                    "{pad}_ext_{method}.register({target}, lambda self: {name}.__get__(self))\n"
                ));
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
        params.extend(class.params.iter().map(|(p, _)| p.clone()));
        let mut code = String::new();
        if class.parent.is_some() {
            let args: Vec<String> =
                class.super_args.iter().flatten().map(|a| emit(a, RANGE)).collect();
            code.push_str(&format!("{inner}    super().__init__({})\n", args.join(", ")));
        }
        for (name, is_let) in &class.params {
            if *is_let {
                code.push_str(&format!("{inner}    {} = {name}\n", slot(name)));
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
            slot(name)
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
                all.extend(params.iter().map(|p| p.name.clone()));
                let sink = match ret {
                    Some(ty) if UNIT_TYPES.contains(&ty.as_str()) => Sink::Discard,
                    _ => Sink::Return,
                };
                emit_def(name, &all, scope, body, sink, depth + 1, out);
            }
            Member::Method(_) => unreachable!("a method is always a `fn`"),
            Member::Get { name, scope, body } => {
                out.push_str(&format!("{inner}@property\n"));
                emit_def(name, &this, scope, body, Sink::Return, depth + 1, out);
            }
            Member::Set { name, param, scope, body } => {
                getter(name, out);
                blank_lines(out, 1);
                out.push_str(&format!("{inner}@{name}.setter\n"));
                let all = ["self".to_string(), param.clone()];
                let target = slot(name);
                emit_def(name, &all, scope, body, Sink::Assign(&target), depth + 1, out);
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
