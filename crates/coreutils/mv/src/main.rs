use std::path::PathBuf;

use anyhow::{bail, Context, Result};
use clap::Parser;

/// Move (rename) files and directories.
#[derive(Parser, Debug)]
#[command(name = "mv", version)]
struct Args {
    /// Source paths, then the destination as the last argument.
    #[arg(required = true, num_args = 2..)]
    paths: Vec<PathBuf>,
}

fn main() -> Result<()> {
    let args = Args::parse();
    let (dest, sources) = args.paths.split_last().expect("clap enforces >=2 paths");

    let dest_is_dir = dest.is_dir();
    if sources.len() > 1 && !dest_is_dir {
        bail!("mv: target '{}' is not a directory", dest.display());
    }

    for src in sources {
        let target = if dest_is_dir {
            dest.join(src.file_name().context("source has no file name")?)
        } else {
            dest.clone()
        };
        std::fs::rename(src, &target).with_context(|| {
            format!("cannot move '{}' to '{}'", src.display(), target.display())
        })?;
    }
    Ok(())
}
