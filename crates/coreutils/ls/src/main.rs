use std::fs::{self, DirEntry, Metadata};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use clap::Parser;
use sodium_core::{color, term, Kind};

/// List directory contents.
#[derive(Parser, Debug)]
#[command(name = "ls", version)]
struct Args {
    /// Show hidden entries (dotfiles).
    #[arg(short = 'a', long = "all")]
    all: bool,

    /// Long listing format.
    #[arg(short = 'l')]
    long: bool,

    /// Human-readable sizes (with -l).
    #[arg(short = 'H', long = "human-readable")]
    human: bool,

    /// One entry per line.
    #[arg(short = '1')]
    one_per_line: bool,

    /// Reverse sort order.
    #[arg(short = 'r', long = "reverse")]
    reverse: bool,

    /// Directories to list. Defaults to the current directory.
    paths: Vec<PathBuf>,
}

struct Entry {
    name: String,
    kind: Kind,
    metadata: Metadata,
}

fn main() -> Result<()> {
    let mut args = Args::parse();
    if args.paths.is_empty() {
        args.paths.push(PathBuf::from("."));
    }

    let multiple = args.paths.len() > 1;
    for (i, path) in args.paths.iter().enumerate() {
        if multiple {
            if i > 0 {
                println!();
            }
            println!("{}:", path.display());
        }
        if let Err(err) = list(path, &args) {
            eprintln!("ls: cannot access '{}': {}", path.display(), err);
        }
    }
    Ok(())
}

fn list(path: &Path, args: &Args) -> Result<()> {
    let mut entries = read_entries(path, args.all)
        .with_context(|| format!("reading directory {}", path.display()))?;

    entries.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    if args.reverse {
        entries.reverse();
    }

    if args.long {
        print_long(&entries, args.human);
    } else if args.one_per_line || !term::is_tty_stdout() {
        for e in &entries {
            println!("{}", color::paint(e.kind, &e.name));
        }
    } else {
        print_grid(&entries);
    }
    Ok(())
}

fn read_entries(path: &Path, show_hidden: bool) -> Result<Vec<Entry>> {
    let mut entries = Vec::new();
    for dir_entry in fs::read_dir(path)? {
        let dir_entry: DirEntry = dir_entry?;
        let name = dir_entry.file_name().to_string_lossy().into_owned();
        if !show_hidden && name.starts_with('.') {
            continue;
        }
        let metadata = dir_entry.metadata()?;
        let kind = Kind::classify(&dir_entry.path(), &metadata);
        entries.push(Entry {
            name,
            kind,
            metadata,
        });
    }
    Ok(entries)
}

fn print_grid(entries: &[Entry]) {
    if entries.is_empty() {
        return;
    }
    let term_width = term::width();
    let widest = entries.iter().map(|e| e.name.chars().count()).max().unwrap_or(0);
    let col_width = widest + 2;
    let cols = (term_width / col_width).max(1);
    let rows = entries.len().div_ceil(cols);

    for row in 0..rows {
        for col in 0..cols {
            let idx = col * rows + row;
            let Some(e) = entries.get(idx) else { continue };
            let pad = col_width - e.name.chars().count();
            print!("{}{}", color::paint(e.kind, &e.name), " ".repeat(pad));
        }
        println!();
    }
}

fn print_long(entries: &[Entry], human: bool) {
    let total: u64 = entries.iter().map(|e| e.metadata.len()).sum();
    println!("total {}", if human { human_size(total) } else { total.to_string() });

    let width = entries
        .iter()
        .map(|e| format_size(&e.metadata, human).len())
        .max()
        .unwrap_or(0);

    for e in entries {
        let type_flag = match e.kind {
            Kind::Dir => 'd',
            Kind::Symlink => 'l',
            _ => '-',
        };
        let size = format_size(&e.metadata, human);
        println!(
            "{type_flag}{perm}  {size:>width$}  {name}",
            perm = perm_string(&e.metadata),
            size = size,
            width = width,
            name = color::paint(e.kind, &e.name),
        );
    }
}

fn format_size(metadata: &Metadata, human: bool) -> String {
    if human {
        human_size(metadata.len())
    } else {
        metadata.len().to_string()
    }
}

fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "K", "M", "G", "T"];
    let mut size = bytes as f64;
    let mut unit = 0;
    while size >= 1024.0 && unit < UNITS.len() - 1 {
        size /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes}{}", UNITS[0])
    } else {
        format!("{size:.1}{}", UNITS[unit])
    }
}

fn perm_string(metadata: &Metadata) -> &'static str {
    if metadata.permissions().readonly() {
        "r-xr-xr-x"
    } else {
        "rwxrwxrwx"
    }
}
