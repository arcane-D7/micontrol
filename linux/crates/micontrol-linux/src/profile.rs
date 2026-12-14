use crate::sysfs::Sysfs;
use serde::Serialize;
use std::io;

pub const CURRENT_PROFILE_PATH: &str = "/sys/firmware/acpi/platform_profile";
pub const PROFILE_CHOICES_PATH: &str = "/sys/firmware/acpi/platform_profile_choices";

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ProfileInfo {
    pub current: String,
    pub choices: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ProfileSnapshot {
    pub current: Option<String>,
    pub choices: Option<Vec<String>>,
}

pub fn read_optional(sysfs: &Sysfs) -> io::Result<ProfileSnapshot> {
    let current = sysfs.read_trimmed(CURRENT_PROFILE_PATH)?;
    let choices = sysfs
        .read_trimmed(PROFILE_CHOICES_PATH)?
        .map(|value| value.split_whitespace().map(str::to_owned).collect());
    Ok(ProfileSnapshot { current, choices })
}

pub fn read(sysfs: &Sysfs) -> io::Result<ProfileInfo> {
    let snapshot = read_optional(sysfs)?;
    let current = snapshot
        .current
        .ok_or_else(|| unsupported(CURRENT_PROFILE_PATH))?;
    let choices = snapshot.choices.unwrap_or_default();

    Ok(ProfileInfo { current, choices })
}

pub fn set(sysfs: &Sysfs, requested: &str) -> io::Result<ProfileInfo> {
    let current = read(sysfs)?;
    if current.choices.is_empty() {
        return Err(unsupported(PROFILE_CHOICES_PATH));
    }
    if !current.choices.iter().any(|choice| choice == requested) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "unsupported platform profile '{requested}'; available choices: {}",
                current.choices.join(" ")
            ),
        ));
    }

    let value = format!("{requested}\n");
    sysfs
        .write_string(CURRENT_PROFILE_PATH, &value)
        .map_err(|error| {
            if error.kind() == io::ErrorKind::PermissionDenied {
                io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    format!("permission denied writing platform_profile: {error}"),
                )
            } else {
                io::Error::new(
                    error.kind(),
                    format!("failed writing platform_profile: {error}"),
                )
            }
        })?;

    Ok(ProfileInfo {
        current: requested.to_owned(),
        choices: current.choices,
    })
}

fn unsupported(path: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::NotFound,
        format!("platform_profile is not supported: {path} is missing"),
    )
}

#[cfg(test)]
mod tests {
    use super::{CURRENT_PROFILE_PATH, PROFILE_CHOICES_PATH, ProfileInfo, read, set};
    use crate::sysfs::Sysfs;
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
                .join(format!("micontrol-profile-{}-{nonce}", std::process::id()));
            fs::create_dir_all(&path).expect("create temporary sysfs fixture root");
            Self(path)
        }

        fn add_file(&self, relative: &str, content: &str) {
            let path = self.0.join(relative);
            fs::create_dir_all(path.parent().expect("fixture parent"))
                .expect("create fixture directory");
            fs::write(path, content).expect("write fixture file");
        }
    }

    impl Drop for TempRoot {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn reads_current_profile_and_choices() {
        let root = TempRoot::new();
        root.add_file("sys/firmware/acpi/platform_profile", "balanced\n");
        root.add_file(
            "sys/firmware/acpi/platform_profile_choices",
            "low-power balanced performance\n",
        );

        let actual = read(&Sysfs::new(&root.0)).expect("read supported profile");

        assert_eq!(
            actual,
            ProfileInfo {
                current: "balanced".to_owned(),
                choices: vec![
                    "low-power".to_owned(),
                    "balanced".to_owned(),
                    "performance".to_owned()
                ]
            }
        );
    }

    #[test]
    fn set_writes_an_available_profile() {
        let root = TempRoot::new();
        root.add_file(CURRENT_PROFILE_PATH.trim_start_matches('/'), "balanced\n");
        root.add_file(
            PROFILE_CHOICES_PATH.trim_start_matches('/'),
            "balanced performance\n",
        );

        let actual = set(&Sysfs::new(&root.0), "performance").expect("write an available profile");

        assert_eq!(actual.current, "performance");
        assert_eq!(actual.choices, vec!["balanced", "performance"]);
        assert_eq!(
            fs::read_to_string(root.0.join(CURRENT_PROFILE_PATH.trim_start_matches('/')))
                .expect("read written fixture"),
            "performance\n"
        );
    }

    #[test]
    fn set_rejects_a_profile_not_offered_by_kernel() {
        let root = TempRoot::new();
        root.add_file(CURRENT_PROFILE_PATH.trim_start_matches('/'), "balanced\n");
        root.add_file(
            PROFILE_CHOICES_PATH.trim_start_matches('/'),
            "balanced performance\n",
        );

        let error = set(&Sysfs::new(&root.0), "turbo").expect_err("reject unknown profile");

        assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
        assert_eq!(
            fs::read_to_string(root.0.join(CURRENT_PROFILE_PATH.trim_start_matches('/')))
                .expect("read unchanged fixture"),
            "balanced\n"
        );
    }
}
