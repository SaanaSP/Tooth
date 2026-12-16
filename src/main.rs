
mod lexer;
mod parser;
mod project;
mod token;

fn main() {
    let root = std::env::args().nth(1).unwrap_or_else(|| ".".to_string());
    if let Err(message) = project::build(std::path::Path::new(&root)) {
        eprintln!("error: {message}");
        std::process::exit(1);
    }
}
 