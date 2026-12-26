use crate::parser::{Class, Expr, Frame, IfChain, Param};

/// `except`, `except Kind`, `except (A, B)`, each with an optional `as name`.
#[derive(Debug)]
pub struct Except {
    /// Empty for a bare `except`.
    pub kinds: Vec<Expr>,
    pub name: Option<String>,
    pub body: Vec<Stmt>,
}

#[derive(Debug)]
pub struct TryChain {
    pub body: Vec<Stmt>,
    pub handlers: Vec<Except>,
    pub finally: Option<Vec<Stmt>>,
}

#[derive(Debug)]
pub enum Stmt {
    /// `globals` and `nonlocals` are outer names the body assigns to; Python
    /// needs them declared, or the assignment would make a new local instead.
    Fn {
        name: String,
        params: Vec<Param>,
        ret: Option<String>,
        scope: Frame,
        body: Vec<Stmt>,
    },
    Let { name: String, value: Expr },
    /// `target = expr`, or `target += expr` and friends; `op` is the operator
    /// text. The target is a name that's already declared, or an index like `xs[0]`.
    Assign { target: Expr, op: String, value: Expr },
    /// `let name = if ...`: each branch's last expression is the value.
    LetIf { name: String, chain: IfChain },
    If(IfChain),
    Try(TryChain),
    /// `let name = try ...`: the body or the `except` that ran gives the value.
    LetTry { name: String, chain: TryChain },
    For { var: String, iter: Expr, body: Vec<Stmt> },
    While { cond: Expr, body: Vec<Stmt> },
    Return(Option<Expr>),
    Break,
    Continue,
    Expr(Expr),
    /// `force obj.x = value` on something other than `self`: a call to `_force`.
    Force(Expr),
    Raise(Expr),
    /// The Python lines for one `import`.
    Import(Vec<String>),
    Class(Box<Class>),
    /// `fn type.method`. `func` is a `Stmt::Fn` whose first parameter is `self`.
    Extension { target: Expr, method: String, func: Box<Stmt> },
}