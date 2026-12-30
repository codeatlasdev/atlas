//! The questions `atlas crew` asks a person.

use std::io::{BufRead, Write};

use anyhow::Result;

pub(super) fn read_line() -> Result<String> {
    let mut line = String::new();
    std::io::stdin().lock().read_line(&mut line)?;
    Ok(line)
}

/// A yes/no question on stderr; an empty answer is `default`. `y`/`yes`, and `s`/`sim` for the pt-BR `[S/n]`.
pub(super) fn ask_yes_no(question: &str, default: bool) -> Result<bool> {
    eprint!("{question}");
    std::io::stderr().flush().ok();
    Ok(match read_line()?.trim().to_lowercase().as_str() {
        "" => default,
        a => matches!(a, "y" | "yes" | "s" | "sim"),
    })
}
