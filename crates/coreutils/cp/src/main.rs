use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use clap::Parser;

/// Copy files and directories.
#[derive(Parser, Debug)]
#[command(name = "cp", version)]
struct Args {
    /// Copy directories recursively.
    #[arg(short = 'r', short_alias = 'R', long = "recursive")]
    recursive: bool,

    /// Overwrite existing destination files without prompting (removes unreadable target first).
    #[arg(short = 'f', long = "force")]
    force: bool,

    /// Source paths, then the destination as the last argument.
    #[arg(required = true, num_args = 2..)]
    paths: Vec<PathBuf>,
}

fn main() -> Result<()> {
    let args = Args::parse();
    let (dest, sources) = args.paths.split_last().expect("clap enforces >=2 paths");

    let dest_is_dir = dest.is_dir();
    if sources.len() > 1 && !dest_is_dir {
        bail!("cp: target '{}' is not a directory", dest.display());
    }

    for src in sources {
        let target = if dest_is_dir {
            dest.join(src.file_name().context("source has no file name")?)
        } else {
            dest.clone()
        };
        copy_one(src, &target, args.recursive, args.force)?;
    }
    Ok(())
}

fn copy_one(src: &Path, dest: &Path, recursive: bool, force: bool) -> Result<()> {
    let metadata = std::fs::symlink_metadata(src)
        .with_context(|| format!("cannot stat '{}'", src.display()))?;

    if metadata.is_dir() {
        if !recursive {
            bail!("cp: -r not specified; omitting directory '{}'", src.display());
        }
        std::fs::create_dir_all(dest)?;
        for entry in std::fs::read_dir(src)? {
            let entry = entry?;
            copy_one(&entry.path(), &dest.join(entry.file_name()), recursive, force)?;
        }
    } else {
        if force && dest.exists() {
            let _ = std::fs::remove_file(dest);
        }
        std::fs::copy(src, dest)
            .with_context(|| format!("cannot copy '{}' to '{}'", src.display(), dest.display()))?;
    }
    Ok(())
}
