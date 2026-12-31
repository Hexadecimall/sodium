use std::env;

fn main() {
    let mut args: Vec<String> = env::args().skip(1).collect();
    let mut newline = true;
    let mut interpret_escapes = false;

    while let Some(first) = args.first() {
        match first.as_str() {
            "-n" => {
                newline = false;
                args.remove(0);
            }
            "-e" => {
                interpret_escapes = true;
                args.remove(0);
            }
            "-E" => {
                interpret_escapes = false;
                args.remove(0);
            }
            _ => break,
        }
    }

    let text = args.join(" ");
    let text = if interpret_escapes { unescape(&text) } else { text };

    print!("{text}");
    if newline {
        println!();
    }
}

fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some('\\') => out.push('\\'),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}
