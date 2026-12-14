use crate::sysfs::Sysfs;
use serde::Serialize;
use std::{
    fs, io,
    path::{Path, PathBuf},
};

pub const POWER_SUPPLY_ROOT: &str = "/sys/class/power_supply";
pub const CHARGE_LIMIT_ATTRIBUTE: &str = "charge_control_end_threshold";

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct BatteryReport {
    pub present: bool,
    pub capacity_percent: Option<u8>,
    pub status: Option<String>,
    pub charge_limit_percent: Option<u8>,
    pub charge_limit_writable: Option<bool>,
}

pub fn read(sysfs: &Sysfs) -> io::Result<BatteryReport> {
    let Some(base) = battery_dir(sysfs)? else {
        return Ok(BatteryReport {
            present: false,
            capacity_percent: None,
            status: None,
            charge_limit_percent: None,
            charge_limit_writable: None,
        });
    };

    Ok(BatteryReport {
        present: true,
        capacity_percent: read_percent(sysfs, base.join("capacity"), "capacity")?,
        status: sysfs
            .read_trimmed(base.join("status"))?
            .filter(|value| !value.is_empty()),
        charge_limit_percent: read_percent(
            sysfs,
            base.join(CHARGE_LIMIT_ATTRIBUTE),
            CHARGE_LIMIT_ATTRIBUTE,
        )?,
        charge_limit_writable: sysfs.is_writable(base.join(CHARGE_LIMIT_ATTRIBUTE))?,
    })
}

pub fn set_limit(sysfs: &Sysfs, requested: u16) -> io::Result<BatteryReport> {
    if requested > 100 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "charge limit must be between 0 and 100 percent",
        ));
    }

    let mut report = read(sysfs)?;
    if !report.present {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "cannot set charge limit: no battery is present",
        ));
    }
    if report.charge_limit_percent.is_none() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("charge limit is not supported: {CHARGE_LIMIT_ATTRIBUTE} is missing"),
        ));
    }
    if report.charge_limit_writable == Some(false) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "permission denied writing charge limit; no privilege escalation was attempted",
        ));
    }

    let base = battery_dir(sysfs)?.ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            "cannot set charge limit: no battery is present",
        )
    })?;
    let path = base.join(CHARGE_LIMIT_ATTRIBUTE);
    let value = format!("{requested}\n");
    sysfs.write_string(&path, &value).map_err(|error| {
        if error.kind() == io::ErrorKind::PermissionDenied {
            io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!(
                    "permission denied writing charge limit; no privilege escalation was attempted: {error}"
                ),
            )
        } else {
            io::Error::new(
                error.kind(),
                format!("failed writing charge limit: {error}"),
            )
        }
    })?;

    report.charge_limit_percent = Some(requested as u8);
    report.charge_limit_writable = Some(true);
    Ok(report)
}

fn battery_dir(sysfs: &Sysfs) -> io::Result<Option<PathBuf>> {
    let root = sysfs.resolve(POWER_SUPPLY_ROOT);
    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };

    let mut candidates = Vec::new();
    for entry in entries {
        let entry = entry?;
        let filename = entry.file_name();
        if !filename.to_string_lossy().starts_with("BAT") {
            continue;
        }
        match fs::metadata(entry.path()) {
            Ok(metadata) if metadata.is_dir() => {
                candidates.push(Path::new(POWER_SUPPLY_ROOT).join(filename));
            }
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    candidates.sort();

    for candidate in candidates {
        match sysfs.read_trimmed(candidate.join("present"))? {
            Some(value) if value == "0" => continue,
            Some(value) if value == "1" => return Ok(Some(candidate)),
            Some(value) => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("invalid battery present value '{value}'"),
                ));
            }
            None => return Ok(Some(candidate)),
        }
    }
    Ok(None)
}

fn read_percent(sysfs: &Sysfs, path: PathBuf, attribute: &str) -> io::Result<Option<u8>> {
    let Some(value) = sysfs.read_trimmed(path)? else {
        return Ok(None);
    };
    let percent = value.parse::<u8>().map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("invalid {attribute} percentage value '{value}'"),
        )
    })?;
    if percent > 100 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{attribute} percentage value is out of range: {percent}"),
        ));
    }
    Ok(Some(percent))
}

#[cfg(test)]
mod tests {
    use super::{BatteryReport, CHARGE_LIMIT_ATTRIBUTE, read, set_limit};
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
                .join(format!("micontrol-battery-{}-{nonce}", std::process::id()));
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
    fn reads_battery_capacity_status_and_charge_limit() {
        let root = TempRoot::new();
        let battery = "sys/class/power_supply/BAT0";
        root.add_file(&format!("{battery}/present"), "1\n");
        root.add_file(&format!("{battery}/capacity"), "80\n");
        root.add_file(&format!("{battery}/status"), "Discharging\n");
        root.add_file(&format!("{battery}/charge_control_end_threshold"), "80\n");

        let actual = read(&Sysfs::new(&root.0)).expect("read battery fixture");

        assert_eq!(
            actual,
            BatteryReport {
                present: true,
                capacity_percent: Some(80),
                status: Some("Discharging".to_owned()),
                charge_limit_percent: Some(80),
                charge_limit_writable: Some(true),
            }
        );
    }

    #[test]
    fn set_limit_writes_existing_charge_control_attribute() {
        let root = TempRoot::new();
        let battery = "sys/class/power_supply/BAT0";
        root.add_file(&format!("{battery}/present"), "1\n");
        root.add_file(&format!("{battery}/capacity"), "60\n");
        root.add_file(&format!("{battery}/status"), "Discharging\n");
        root.add_file(&format!("{battery}/{CHARGE_LIMIT_ATTRIBUTE}"), "80\n");

        let actual = set_limit(&Sysfs::new(&root.0), 90).expect("write supported charge limit");

        assert_eq!(actual.charge_limit_percent, Some(90));
        assert_eq!(actual.charge_limit_writable, Some(true));
        assert_eq!(
            fs::read_to_string(root.0.join(format!("{battery}/{CHARGE_LIMIT_ATTRIBUTE}")))
                .expect("read written fixture"),
            "90\n"
        );
    }

    #[test]
    fn set_limit_does_not_create_missing_attribute() {
        let root = TempRoot::new();
        let battery = "sys/class/power_supply/BAT0";
        root.add_file(&format!("{battery}/present"), "1\n");

        let error = set_limit(&Sysfs::new(&root.0), 80).expect_err("reject missing limit");
        let path = root.0.join(format!("{battery}/{CHARGE_LIMIT_ATTRIBUTE}"));

        assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
        assert!(!path.exists());
    }
}
