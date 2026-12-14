use crate::sysfs::Sysfs;
use serde::Serialize;
use std::{
    fs, io,
    path::{Path, PathBuf},
};

pub const HWMON_ROOT: &str = "/sys/class/hwmon";

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FanReading {
    pub name: String,
    pub label: Option<String>,
    pub rpm: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct TemperatureReading {
    pub name: String,
    pub label: Option<String>,
    pub celsius: f64,
}

struct HwmonDevice {
    name: String,
    base: PathBuf,
    files: Vec<String>,
}

pub fn fans(sysfs: &Sysfs) -> io::Result<Vec<FanReading>> {
    let mut readings = Vec::new();
    for device in devices(sysfs)? {
        for filename in device
            .files
            .iter()
            .filter(|file| sensor_index(file, "fan").is_some())
        {
            let Some(value) = sysfs.read_trimmed(device.base.join(filename))? else {
                continue;
            };
            let rpm = value
                .parse::<u64>()
                .map_err(|_| invalid_sensor_value(&device, filename, &value))?;
            let index = sensor_index(filename, "fan").expect("filter selected a fan input");
            let label = sysfs
                .read_trimmed(device.base.join(format!("fan{index}_label")))?
                .filter(|value| !value.is_empty());
            readings.push(FanReading {
                name: device.name.clone(),
                label,
                rpm,
            });
        }
    }
    readings.sort_by(|left, right| {
        left.name
            .cmp(&right.name)
            .then_with(|| left.label.cmp(&right.label))
            .then_with(|| left.rpm.cmp(&right.rpm))
    });
    Ok(readings)
}

pub fn temperatures(sysfs: &Sysfs) -> io::Result<Vec<TemperatureReading>> {
    let mut readings = Vec::new();
    for device in devices(sysfs)? {
        for filename in device
            .files
            .iter()
            .filter(|file| sensor_index(file, "temp").is_some())
        {
            let Some(value) = sysfs.read_trimmed(device.base.join(filename))? else {
                continue;
            };
            let millidegrees = value
                .parse::<i64>()
                .map_err(|_| invalid_sensor_value(&device, filename, &value))?;
            let index =
                sensor_index(filename, "temp").expect("filter selected a temperature input");
            let label = sysfs
                .read_trimmed(device.base.join(format!("temp{index}_label")))?
                .filter(|value| !value.is_empty());
            readings.push(TemperatureReading {
                name: device.name.clone(),
                label,
                celsius: millidegrees as f64 / 1000.0,
            });
        }
    }
    readings.sort_by(|left, right| {
        left.name
            .cmp(&right.name)
            .then_with(|| left.label.cmp(&right.label))
            .then_with(|| left.celsius.total_cmp(&right.celsius))
    });
    Ok(readings)
}

fn devices(sysfs: &Sysfs) -> io::Result<Vec<HwmonDevice>> {
    let root = sysfs.resolve(HWMON_ROOT);
    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };

    let mut devices = Vec::new();
    for entry in entries {
        let entry = entry?;
        let base = Path::new(HWMON_ROOT).join(entry.file_name());
        let Some(name) = sysfs.read_trimmed(base.join("name"))? else {
            continue;
        };
        if name.is_empty() {
            continue;
        }
        let files = match fs::read_dir(entry.path()) {
            Ok(files) => files,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        let mut filenames = Vec::new();
        for file in files {
            filenames.push(file?.file_name().to_string_lossy().into_owned());
        }
        filenames.sort();
        devices.push(HwmonDevice {
            name,
            base,
            files: filenames,
        });
    }
    devices.sort_by(|left, right| left.name.cmp(&right.name));
    Ok(devices)
}

fn sensor_index(filename: &str, prefix: &str) -> Option<u32> {
    filename
        .strip_prefix(prefix)?
        .strip_suffix("_input")?
        .parse()
        .ok()
}

fn invalid_sensor_value(device: &HwmonDevice, filename: &str, value: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!(
            "invalid {filename} value '{value}' in hwmon device '{}'",
            device.name
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::{FanReading, TemperatureReading, fans, temperatures};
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
                .join(format!("micontrol-hwmon-{}-{nonce}", std::process::id()));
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
    fn discovers_fans_sorted_by_hwmon_name() {
        let root = TempRoot::new();
        root.add_file("sys/class/hwmon/hwmon0/name", "zeta\n");
        root.add_file("sys/class/hwmon/hwmon0/fan1_input", "2600\n");
        root.add_file("sys/class/hwmon/hwmon0/fan1_label", "CPU\n");
        root.add_file("sys/class/hwmon/hwmon1/name", "alpha\n");
        root.add_file("sys/class/hwmon/hwmon1/fan1_input", "1200\n");
        root.add_file("sys/class/hwmon/hwmon1/fan1_label", "System\n");

        let actual = fans(&Sysfs::new(&root.0)).expect("discover fans");

        assert_eq!(
            actual,
            vec![
                FanReading {
                    name: "alpha".to_owned(),
                    label: Some("System".to_owned()),
                    rpm: 1200,
                },
                FanReading {
                    name: "zeta".to_owned(),
                    label: Some("CPU".to_owned()),
                    rpm: 2600,
                }
            ]
        );
    }

    #[test]
    fn discovers_temperatures_in_celsius_sorted_by_hwmon_name() {
        let root = TempRoot::new();
        root.add_file("sys/class/hwmon/hwmon0/name", "zeta\n");
        root.add_file("sys/class/hwmon/hwmon0/temp2_input", "57000\n");
        root.add_file("sys/class/hwmon/hwmon0/temp2_label", "CPU\n");
        root.add_file("sys/class/hwmon/hwmon1/name", "alpha\n");
        root.add_file("sys/class/hwmon/hwmon1/temp1_input", "45000\n");

        let actual = temperatures(&Sysfs::new(&root.0)).expect("discover temperatures");

        assert_eq!(
            actual,
            vec![
                TemperatureReading {
                    name: "alpha".to_owned(),
                    label: None,
                    celsius: 45.0,
                },
                TemperatureReading {
                    name: "zeta".to_owned(),
                    label: Some("CPU".to_owned()),
                    celsius: 57.0,
                }
            ]
        );
    }
}
