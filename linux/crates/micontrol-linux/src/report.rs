use crate::{
    battery::{self, BatteryReport},
    hwmon::{self, FanReading, TemperatureReading},
    profile::{self, ProfileSnapshot},
    sysfs::Sysfs,
};
use serde::Serialize;
use std::{
    fs, io,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

pub const LED_ROOT: &str = "/sys/class/leds";

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LedReading {
    pub name: String,
    pub brightness: Option<u64>,
    pub max: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ProbeReport {
    pub generated_at: String,
    pub profile: ProfileSnapshot,
    pub fans: Vec<FanReading>,
    pub temps: Vec<TemperatureReading>,
    pub battery: BatteryReport,
    pub leds: Vec<LedReading>,
}

pub fn probe(sysfs: &Sysfs) -> io::Result<ProbeReport> {
    Ok(ProbeReport {
        generated_at: format_timestamp(SystemTime::now())?,
        profile: profile::read_optional(sysfs)?,
        fans: hwmon::fans(sysfs)?,
        temps: hwmon::temperatures(sysfs)?,
        battery: battery::read(sysfs)?,
        leds: read_leds(sysfs)?,
    })
}

fn read_leds(sysfs: &Sysfs) -> io::Result<Vec<LedReading>> {
    let root = sysfs.resolve(LED_ROOT);
    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };

    let mut readings = Vec::new();
    for entry in entries {
        let entry = entry?;
        match fs::metadata(entry.path()) {
            Ok(metadata) if metadata.is_dir() => {}
            Ok(_) => continue,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        }

        let name = entry.file_name().to_string_lossy().into_owned();
        let base = Path::new(LED_ROOT).join(&name);
        readings.push(LedReading {
            name,
            brightness: read_led_value(sysfs, base.join("brightness"))?,
            max: read_led_value(sysfs, base.join("max_brightness"))?,
        });
    }
    readings.sort_by(|left, right| left.name.cmp(&right.name));
    Ok(readings)
}

fn read_led_value(sysfs: &Sysfs, path: PathBuf) -> io::Result<Option<u64>> {
    let Some(value) = sysfs.read_trimmed(path)? else {
        return Ok(None);
    };
    value.parse::<u64>().map(Some).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("invalid LED brightness value '{value}'"),
        )
    })
}

fn format_timestamp(time: SystemTime) -> io::Result<String> {
    let elapsed = time.duration_since(UNIX_EPOCH).map_err(|error| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("system clock is before the Unix epoch: {error}"),
        )
    })?;
    let days = i64::try_from(elapsed.as_secs() / 86_400).map_err(|error| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("system timestamp is out of range: {error}"),
        )
    })?;
    let seconds = elapsed.as_secs() % 86_400;
    let (year, month, day) = civil_from_days(days);
    let hour = seconds / 3_600;
    let minute = (seconds % 3_600) / 60;
    let second = seconds % 60;

    Ok(format!(
        "{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z"
    ))
}

fn civil_from_days(days_since_epoch: i64) -> (i64, i64, i64) {
    let shifted_days = days_since_epoch + 719_468;
    let era = if shifted_days >= 0 {
        shifted_days
    } else {
        shifted_days - 146_096
    } / 146_097;
    let day_of_era = shifted_days - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let mut year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = month_prime + if month_prime < 10 { 3 } else { -9 };
    if month <= 2 {
        year += 1;
    }
    (year, month, day)
}

#[cfg(test)]
mod tests {
    use super::{LedReading, format_timestamp, probe};
    use crate::{battery::BatteryReport, sysfs::Sysfs};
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
                .join(format!("micontrol-report-{}-{nonce}", std::process::id()));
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
    fn probe_keeps_unsupported_fields_null_without_touching_real_sysfs() {
        let root = TempRoot::new();

        let actual = probe(&Sysfs::new(&root.0)).expect("probe empty fixture tree");

        assert!(actual.profile.current.is_none());
        assert!(actual.profile.choices.is_none());
        assert!(actual.fans.is_empty());
        assert!(actual.temps.is_empty());
        assert_eq!(
            actual.battery,
            BatteryReport {
                present: false,
                capacity_percent: None,
                status: None,
                charge_limit_percent: None,
                charge_limit_writable: None,
            }
        );
        assert!(actual.leds.is_empty());
    }

    #[test]
    fn generated_at_is_rfc3339_utc() {
        assert_eq!(
            format_timestamp(UNIX_EPOCH).expect("format epoch"),
            "1970-01-01T00:00:00Z"
        );
    }

    #[test]
    fn probe_reads_led_values_sorted_by_name() {
        let root = TempRoot::new();
        root.add_file("sys/class/leds/z-keyboard/brightness", "2\n");
        root.add_file("sys/class/leds/z-keyboard/max_brightness", "3\n");
        root.add_file("sys/class/leds/a-status/brightness", "1\n");

        let actual = probe(&Sysfs::new(&root.0)).expect("probe LED fixtures");

        assert_eq!(
            actual.leds,
            vec![
                LedReading {
                    name: "a-status".to_owned(),
                    brightness: Some(1),
                    max: None,
                },
                LedReading {
                    name: "z-keyboard".to_owned(),
                    brightness: Some(2),
                    max: Some(3),
                }
            ]
        );
    }
}
