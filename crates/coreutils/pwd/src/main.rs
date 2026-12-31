use anyhow::Result;

fn main() -> Result<()> {
    let cwd = std::env::current_dir()?;
    println!("{}", cwd.display());
    Ok(())
}
