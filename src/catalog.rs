use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::{Context, Result, bail, ensure};

use crate::po::PoFile;

pub struct Catalog {
    pub path: PathBuf,
    pub po: PoFile,
    original: String,
}

impl Catalog {
    pub fn open(path: &Path) -> Result<Self> {
        let path = fs::canonicalize(path).context("could not resolve path")?;
        ensure!(fs::metadata(&path)?.is_file(), "expected a regular PO file");
        let original = fs::read_to_string(&path).context("could not read this PO file as UTF-8")?;
        let po = PoFile::parse(&original)?;
        Ok(Self { path, po, original })
    }

    pub fn save(&mut self) -> Result<()> {
        let replacement = self.po.to_text();
        if self.original == replacement {
            return Ok(());
        }

        self.replace(&replacement)
            .with_context(|| format!("failed to save {}", self.path.display()))?;
        self.original = replacement;
        Ok(())
    }

    fn replace(&self, replacement: &str) -> Result<()> {
        let metadata = fs::symlink_metadata(&self.path)?;
        ensure!(
            metadata.is_file(),
            "destination is no longer a regular file"
        );
        let (mut file, mut temporary) = create_temporary(&self.path)?;
        file.write_all(replacement.as_bytes())?;
        file.set_permissions(metadata.permissions())?;
        file.sync_all()?;
        drop(file);

        ensure!(
            fs::symlink_metadata(&self.path)?.is_file()
                && fs::read(&self.path)? == self.original.as_bytes(),
            "the PO file changed since it was read; refusing to overwrite it"
        );
        fs::rename(&temporary.0, &self.path)?;
        temporary.0.clear();
        Ok(())
    }
}

struct Temporary(PathBuf);

impl Drop for Temporary {
    fn drop(&mut self) {
        if !self.0.as_os_str().is_empty() {
            let _ = fs::remove_file(&self.0);
        }
    }
}

fn create_temporary(destination: &Path) -> Result<(File, Temporary)> {
    static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);
    for _ in 0..64 {
        let number = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
        let path =
            destination.with_file_name(format!(".plamo-tr-po-{}-{number}.tmp", std::process::id()));
        match OpenOptions::new()
            .mode(0o600)
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(file) => return Ok((file, Temporary(path))),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error.into()),
        }
    }
    bail!("could not create a unique temporary file beside the PO file")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    #[test]
    fn atomic_save_preserves_mode_and_keeps_edits_made_by_someone_else() {
        let mut number = 0;
        let directory = loop {
            let candidate = PathBuf::from(format!(
                "target/catalog-save-{}-{number}",
                std::process::id()
            ));
            match fs::create_dir(&candidate) {
                Ok(()) => break TemporaryDirectory(candidate),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => number += 1,
                Err(error) => panic!("cannot create test directory: {error}"),
            }
        };
        let path = directory.0.join("sample.po");
        let alias = directory.0.join("alias.po");
        let previous_temp = directory.0.join("sample.po.tmp");
        fs::write(&path, "msgid \"Test\"\nmsgstr \"\"").unwrap();
        fs::write(&previous_temp, "unrelated file").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
        symlink("sample.po", &alias).unwrap();

        let mut catalog = Catalog::open(&alias).unwrap();
        catalog.po.entry_mut(0).set_machine_translation("テスト");
        catalog.save().unwrap();
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o640
        );
        assert!(fs::symlink_metadata(alias).unwrap().is_symlink());
        assert_eq!(fs::read_to_string(&path).unwrap(), catalog.po.to_text());
        assert_eq!(fs::read_to_string(previous_temp).unwrap(), "unrelated file");
        assert_eq!(fs::read_dir(&directory.0).unwrap().count(), 3);

        catalog.po.entry_mut(0).set_machine_translation("二回目");
        fs::write(&path, "manual edit").unwrap();
        assert!(format!("{:#}", catalog.save().unwrap_err()).contains("changed since it was read"));
        assert_eq!(fs::read_to_string(path).unwrap(), "manual edit");
        assert_eq!(fs::read_dir(&directory.0).unwrap().count(), 3);
    }

    struct TemporaryDirectory(PathBuf);

    impl Drop for TemporaryDirectory {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}
