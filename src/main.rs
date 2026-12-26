mod lexer;
mod parser;
mod project;
mod script;
mod token;
mod lsp;
mod complete;

use std::ffi::OsString;
use std::path::Path;

/// `ToothC` builds the project here. `ToothC [--pause] file.thx [args]` runs a script.
fn main() {
    let mut args: Vec<OsString> = std::env::args_os().skip(1).collect();
    // Set by the file association, so a double-clicked window stays open.
    let pause = args.first().is_some_and(|a| a == "--pause");
    if pause {
        args.remove(0);
    }

    if args.first().is_some_and(|a| a == "lsp") {
        lsp::run().expect("language server failed");
        std::process::exit(0);
    }


    let result = match args.split_first() {
        None => project::build(Path::new(".")).map(|()| 0),
        Some((cmd, [])) if cmd == "build" => project::build(Path::new(".")).map(|()| 0),
        Some((file, rest)) => script::run(Path::new(file), rest),
    };
    let code = result.unwrap_or_else(|message| {
        eprintln!("error: {message}");
        1
    });

    if pause {
        eprintln!("\nPress Enter to close...");
        let _ = std::io::stdin().read_line(&mut String::new());
    }
    std::process::exit(code);
}
