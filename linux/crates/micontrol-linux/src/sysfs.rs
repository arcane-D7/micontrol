use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
};

pub const SYSFS_ROOT_ENV: &str = "MICONTROL_SYSFS_ROOT";

#[derive(Clone, Debug)]
pub struct Sysfs {
    root: PathBuf,
}

impl Default for Sysfs {
    fn default() -> Self {
        Self::from_env()
    }
}

impl Sysfs {
    pub fn from_env() -> Self {
        let root = std::env::var_os(SYSFS_ROOT_ENV)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/"));
        Self::new(root)
    }

    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn resolve(&self, path: impl AsRef<Path>) -> PathBuf {
        let path = path.as_ref();
        let relative = path.strip_prefix("/").unwrap_or(path);
        self.root.join(relative)
    }

    pub fn read_string(&self, path: impl AsRef<Path>) -> io::Result<Option<String>> {
        match fs::read_to_string(self.resolve(path)) {
            Ok(value) => Ok(Some(value)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    pub fn read_trimmed(&self, path: impl AsRef<Path>) -> io::Result<Option<String>> {
        self.read_string(path)
            .map(|value| value.map(|text| text.trim().to_owned()))
    }

    pub fn write_string(&self, path: impl AsRef<Path>, value: &str) -> io::Result<()> {
        let mut file = OpenOptions::new().write(true).open(self.resolve(path))?;
        file.write_all(value.as_bytes())
    }

    pub fn is_writable(&self, path: impl AsRef<Path>) -> io::Result<Option<bool>> {
        match OpenOptions::new().write(true).open(self.resolve(path)) {
            Ok(_) => Ok(Some(true)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem
                ) =>
            {
                Ok(Some(false))
            }
            Err(error) => Err(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Sysfs;
    use std::{
        fs,
        path::PathBuf,
        time::{SystemTime, UNIX_EPOCH},
    };

    struct TempRoot(PathBuf);

    impl TempRoot {
        fn new() -> Self {
            let nonce = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("system clock is after the Unix epoch")
                .as_nanos();
            let path = std::env::temp_dir()
                .join(format!("micontrol-sysfs-{}-{nonce}", std::process::id()));
            fs::create_dir_all(&path).expect("create temporary sysfs fixture root");
            Self(path)
        }
    }

    impl Drop for TempRoot {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn maps_absolute_sysfs_path_under_configured_root() {
        let root = TempRoot::new();
        let sysfs = Sysfs::new(&root.0);
        let expected = root.0.join("sys/firmware/acpi/platform_profile");

        assert_eq!(
            sysfs.resolve("/sys/firmware/acpi/platform_profile"),
            expected
        );
    }

    #[test]
    fn missing_file_returns_none() {
        let root = TempRoot::new();
        let sysfs = Sysfs::new(&root.0);

        assert_eq!(sysfs.read_trimmed("/sys/missing/value").unwrap(), None);
    }

    #[test]
    fn reads_and_trims_existing_file() {
        let root = TempRoot::new();
        let sysfs = Sysfs::new(&root.0);
        let path = root.0.join("sys/firmware/acpi/platform_profile");
        fs::create_dir_all(path.parent().expect("fixture parent"))
            .expect("create fixture directory");
        fs::write(&path, " balanced \n").expect("write fixture file");

        assert_eq!(
            sysfs
                .read_trimmed("/sys/firmware/acpi/platform_profile")
                .unwrap()
                .as_deref(),
            Some("balanced")
        );
    }
}
