use crate::token::{Span, Token, TokenKind};

pub struct Lexer<'src> {
    src: &'src str,
    pos: usize,
    at_line_start: bool,
    indents: Vec<usize>,
    pending_dedents: usize,
}

impl<'a> Lexer<'a> {
    pub fn new(src: &'a str) -> Self {
        Self {
            src,
            pos: 0,
            at_line_start: true,
            indents: vec![0],
            pending_dedents: 0,
        }
    }

    ///Very self explanatory.
    ///Otherwise keeps returning Eof
    pub fn next_token(&mut self) -> Token {
        if self.pending_dedents > 0 {
            self.pending_dedents -= 1;
            return self.token(TokenKind::Dedent, self.pos);
        }
        if self.at_line_start {
            if let Some(tok) = self.indentation() {
                return tok;
            }
        }

        self.eat_while(|b| b.is_ascii_whitespace() && b != b'\n');
        // A comment after code. Its newline still ends the line as usual.
        if self.at_comment() {
            self.skip_comment();
        }
        let start = self.pos;

        let Some(b) = self.bump() else {
            return self.end_of_input();
        };

        let kind = match b {
            b'\n' => {
                self.at_line_start = true;
                TokenKind::Newline
            }
            b'a'..=b'z' | b'A'..=b'Z' | b'_' => self.ident(),
            b'0'..=b'9' => self.number(),
            b'"' => self.string(),
            b if is_op_char(b) => self.operator(),
            _ => self.unknown(b),
        };
        self.token(kind, start)
    }

    // --- layout ---

    /// Skips blank lines, then compares the next line's indentation with the
    /// current level. Returns a token only if something needs reporting.
    fn indentation(&mut self) -> Option<Token> {
        loop {
            let start = self.pos;
            self.eat_while(|b| b == b' ' || b == b'\t');
            let width = self.pos - start;
            self.eat_while(|b| b == b'\r');
            // A line with only a comment counts as blank, whatever its indentation.
            if self.at_comment() {
                self.skip_comment();
            }

            match self.peek() {
                Some(b'\n') => self.pos += 1, // blank line: no tokens
                None => return None,          // `end_of_input` closes the blocks
                Some(_) => {
                    self.at_line_start = false;
                    return self.change_indent(start, width);
                }
            }
        }
    }

    fn change_indent(&mut self, start: usize, width: usize) -> Option<Token> {
        if width > self.current_indent() {
            self.indents.push(width);
            return Some(self.token(TokenKind::Indent, start));
        }

        while width < self.current_indent() {
            self.indents.pop();
            self.pending_dedents += 1;
        }

        // The line dedented to a width that never opened a block.
        if width != self.current_indent() {
            return Some(self.token(TokenKind::Unknown, start));
        }

        if self.pending_dedents == 0 {
            return None;
        }
        self.pending_dedents -= 1;
        Some(self.token(TokenKind::Dedent, self.pos))
    }

    fn current_indent(&self) -> usize {
        self.indents.last().copied().unwrap_or(0)
    }

    /// Ends the last line, closes any open blocks, then returns `Eof`.
    fn end_of_input(&mut self) -> Token {
        let kind = if !self.at_line_start {
            self.at_line_start = true;
            TokenKind::Newline
        } else if self.indents.len() > 1 {
            self.indents.pop();
            TokenKind::Dedent
        } else {
            TokenKind::Eof
        };
        self.token(kind, self.pos)
    }

    // --- token scanners (the first byte is already consumed) ---

    fn ident(&mut self) -> TokenKind {
        self.eat_while(|b| b.is_ascii_alphanumeric() || b == b'_');
        TokenKind::Name
    }

    fn number(&mut self) -> TokenKind {
        self.eat_while(|b| b.is_ascii_digit());

        // Only a float if the dot is followed by a digit, so `1.foo` stays Int, Ident.
        if self.peek() == Some(b'.') && self.peek_next().is_some_and(|b| b.is_ascii_digit()) {
            self.pos += 1;
            self.eat_while(|b| b.is_ascii_digit());
            TokenKind::Float
        } else {
            TokenKind::Int
        }
    }

    fn string(&mut self) -> TokenKind {
        loop {
            match self.bump() {
                Some(b'"') => return TokenKind::Str,
                Some(b'\\') => {
                    self.bump(); // skip the escaped byte; escapes aren't interpreted here
                }
                Some(_) => {}
                None => return TokenKind::Unknown, // unterminated
            }
        }
    }

    fn unknown(&mut self, first: u8) -> TokenKind {
        // Consume the rest of a multi-byte UTF-8 char so spans never split one.
        if first >= 0x80 {
            self.eat_while(|b| b & 0xC0 == 0x80);
        }
        TokenKind::Unknown
    }

    // --- comments ---

    /// `//` starts a comment that runs to the end of the line.
    fn at_comment(&self) -> bool {
        self.src.as_bytes()[self.pos..].starts_with(b"//")
    }

    /// Stops before the newline.
    fn skip_comment(&mut self) {
        self.eat_while(|b| b != b'\n');
    }

    // --- helpers ---

    fn peek(&self) -> Option<u8> {
        self.src.as_bytes().get(self.pos).copied()
    }

    fn peek_next(&self) -> Option<u8> {
        self.src.as_bytes().get(self.pos + 1).copied()
    }

    fn bump(&mut self) -> Option<u8> {
        let b = self.peek()?;
        self.pos += 1;
        Some(b)
    }

    fn eat_while(&mut self, f: impl Fn(u8) -> bool) {
        while let Some(b) = self.peek() {
            if !f(b) {
                break;
            }
            self.pos += 1;
        }
    }

    fn operator(&mut self) -> TokenKind {
        // Stop before `//`, so in `x =// note` the operator is just `=`.
        while !self.at_comment() && self.peek().is_some_and(is_op_char) {
            self.pos += 1;
        }
        TokenKind::Operator
    }

    fn token(&self, kind: TokenKind, start: usize) -> Token {
        Token::new(kind, Span::new(start as u32, self.pos as u32))
    }

    pub fn tokenise(&mut self) -> Vec<Token> {
        let mut tokens = Vec::new();
        loop {
            let tok = self.next_token();
            tokens.push(tok);
            if matches!(tok.kind, TokenKind::Eof) {
                break;
            }
        }
        tokens
    }
}

fn is_op_char(b: u8) -> bool {
    b"!$%&*+-./:<=>?@^|~".contains(&b)
}