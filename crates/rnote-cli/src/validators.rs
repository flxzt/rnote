use std::path::Path;

pub(crate) fn path_is_dir(path: &Path) -> anyhow::Result<()> {
    if !path.is_dir() {
        return Err(anyhow::anyhow!(
            "Expected directory, found file \"{}\"",
            path.display()
        ));
    }
    Ok(())
}

pub(crate) fn path_is_file(path: &Path) -> anyhow::Result<()> {
    if path.is_dir() {
        return Err(anyhow::anyhow!(
            "Expected file, found directory \"{}\"",
            path.display()
        ));
    }
    if !path.is_file() {
        return Err(anyhow::anyhow!("File \"{}\" does not exist", path.display()));
    }
    Ok(())
}

pub(crate) fn path_has_ext(path: &Path, expected_ext: &str) -> anyhow::Result<()> {
    match path.extension() {
        Some(ext) if ext == expected_ext => Ok(()),
        Some(ext) => Err(anyhow::anyhow!(
            "Expected file with extension \"{expected_ext}\", found extension \"{ext:?}\", file \"{}\".",
            path.display()
        )),
        None => Err(anyhow::anyhow!(
            "Expected file with extension \"{expected_ext}\", no extension found for file \"{}\".",
            path.display()
        )),
    }
}

pub(crate) fn file_has_ext(path: &Path, expected_ext: &str) -> anyhow::Result<()> {
    path_is_file(path)?;
    path_has_ext(path, expected_ext)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_has_ext_accepts_nonexistent_output_while_file_has_ext_rejects() {
        let non_existent = Path::new("/tmp/hyprnote_definitely_missing_output_991234.rnote");
        assert!(path_has_ext(non_existent, "rnote").is_ok());
        assert!(file_has_ext(non_existent, "rnote").is_err());

        let wrong_ext = Path::new("/tmp/hyprnote_definitely_missing_output_991234.xopp");
        assert!(path_has_ext(wrong_ext, "rnote").is_err());
    }
}
