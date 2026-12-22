use crate::parser::{Class, Expr, Frame, IfChain, Param};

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
    For { var: String, iter: Expr, body: Vec<Stmt> },
    While { cond: Expr, body: Vec<Stmt> },
    Return(Option<Expr>),
    Break,
    Continue,
    Expr(Expr),
    Raise(Expr),
    /// The Python lines for one `import`.
    Import(Vec<String>),
    Class(Box<Class>),
    /// `fn type.method`. `func` is a `Stmt::Fn` whose first parameter is `self`.
    Extension { target: Expr, method: String, func: Box<Stmt> },
}