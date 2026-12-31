use std::path::PathBuf;

use anyhow::{bail, Context, Result};
use clap::Parser;

/// Remove files and directories.
#[derive(Parser, Debug)]
#[command(name = "rm", version)]
struct Args {
    /// Remove directories recursively.
    #[arg(short = 'r', long = "recursive")]
    recursive: bool,

    /// Ignore nonexistent files/directories, never prompt.
    #[arg(short = 'f', long = "force")]
    force: bool,

    paths: Vec<PathBuf>,
}

fn main() -> Result<()> {
    let args = Args::parse();
    for path in &args.paths {
        if let Err(err) = remove_one(path, args.recursive) {
            if args.force {
                continue;
            }
            eprintln!("rm: {err}");
        }
    }
    Ok(())
}

fn remove_one(path: &PathBuf, recursive: bool) -> Result<()> {
    let metadata = match std::fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e).with_context(|| format!("cannot stat '{}'", path.display())),
    };

    if metadata.is_dir() {
        if !recursive {
            bail!("cannot remove '{}': Is a directory (use -r)", path.display());
        }
        std::fs::remove_dir_all(path)
            .with_context(|| format!("cannot remove directory '{}'", path.display()))?;
    } else {
        std::fs::remove_file(path)
            .with_context(|| format!("cannot remove '{}'", path.display()))?;
    }
    Ok(())
}
