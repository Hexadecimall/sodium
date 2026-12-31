use std::fs::File;
use std::io::{self, Read, Write, stdin, stdout};
use std::path::PathBuf;

use anyhow::Result;
use clap::Parser;

/// Concatenate files and print on the standard output.
#[derive(Parser, Debug)]
#[command(name = "cat", version)]
struct Args {
    /// Number all output lines.
    #[arg(short = 'n', long = "number")]
    number: bool,

    /// Files to print. Reads stdin if none given, or `-` is given.
    files: Vec<PathBuf>,
}

fn main() -> Result<()> {
    let args = Args::parse();
    let stdout = stdout();
    let mut out = stdout.lock();
    let mut line_no = 1usize;

    if args.files.is_empty() {
        cat_stream(&mut stdin().lock(), &mut out, args.number, &mut line_no)?;
        return Ok(());
    }

    for path in &args.files {
        if path.as_os_str() == "-" {
            cat_stream(&mut stdin().lock(), &mut out, args.number, &mut line_no)?;
            continue;
        }
        match File::open(path) {
            Ok(mut f) => cat_stream(&mut f, &mut out, args.number, &mut line_no)?,
            Err(e) => eprintln!("cat: {}: {}", path.display(), e),
        }
    }
    Ok(())
}

fn cat_stream(
    input: &mut impl Read,
    out: &mut impl Write,
    number: bool,
    line_no: &mut usize,
) -> io::Result<()> {
    if !number {
        io::copy(input, out)?;
        return Ok(());
    }

    let mut buf = String::new();
    input.read_to_string(&mut buf)?;
    for line in buf.split_inclusive('\n') {
        write!(out, "{:>6}\t{line}", line_no)?;
        *line_no += 1;
    }
    Ok(())
}
