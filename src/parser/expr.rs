use crate::parser::Block;

#[derive(Debug)]
pub enum Expr {
    //Bare regular value, maybe replace with bespoke types later
    Literal(String),

    //It's in the name
    Bool(bool),

    //Self evident
    Name(String),

    //
    Unary { op: String, operand: Box<Expr> },
    Binary { op: String, lhs: Box<Expr>, rhs: Box<Expr> },

    //
    Range { start: Box<Expr>, end: Box<Expr>, inclusive: bool },

    //
    Call { callee: Box<Expr>, args: Vec<Expr> },

    /// `name = value` among a call's arguments.
    Keyword { name: String, value: Box<Expr> },

    //add dict/map
    List(Vec<Expr>),

    /// `[key: value]`, or `[:]` when empty.
    Dict(Vec<(Expr, Expr)>),

    //[a..b] for slice
    Index { base: Box<Expr>, index: Box<Expr> },

    //regular access
    Member { base: Box<Expr>, name: String },

    //above but with extension function defined
    Extension { base: Box<Expr>, name: String },

    //lambda block
    Block(Box<Block>),

    /// A field's storage, `vars(self)["x"]`, which skips `set` and `freeze`. Ty Claudio xx
    Slot(String),
}