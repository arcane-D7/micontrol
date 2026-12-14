use serde_json::{Value, json};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Output},
    time::{SystemTime, UNIX_EPOCH},
};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/sysfs")
        .join(name)
}

fn run_cli(root: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_micontrol-linux"))
        .args(args)
        .env("MICONTROL_SYSFS_ROOT", root)
        .output()
        .expect("run micontrol-linux")
}

struct TempRoot(PathBuf);

impl TempRoot {
    fn new() -> Self {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock is after the Unix epoch")
            .as_nanos();
        let path =
            std::env::temp_dir().join(format!("micontrol-cli-{}-{nonce}", std::process::id()));
        fs::create_dir_all(&path).expect("create temporary fixture root");
        Self(path)
    }

    fn copy_fixture(name: &str) -> Self {
        let root = Self::new();
        copy_tree(&fixture(name), &root.0).expect("copy checked-in sysfs fixture");
        root
    }
}

impl Drop for TempRoot {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn copy_tree(source: &Path, destination: &Path) -> std::io::Result<()> {
    fs::create_dir_all(destination)?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let target = destination.join(entry.file_name());
        let file_type = entry.file_type()?;
        if file_type.is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else if file_type.is_file() {
            fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

fn json_output(output: &Output) -> Value {
    assert!(
        output.status.success(),
        "CLI failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).expect("stdout contains valid JSON")
}

#[test]
fn probe_reports_all_present_fixture_values_as_json() {
    let output = run_cli(&fixture("all-present"), &["probe"]);
    let report = json_output(&output);

    assert!(
        report["generated_at"]
            .as_str()
            .is_some_and(|value| { value.ends_with('Z') && value.contains('T') })
    );
    assert_eq!(report["profile"]["current"], "balanced");
    assert_eq!(
        report["profile"]["choices"],
        json!(["low-power", "balanced", "performance"])
    );
    assert_eq!(report["fans"][0]["name"], "cpu");
    assert_eq!(report["fans"][0]["label"], "CPU");
    assert_eq!(report["fans"][0]["rpm"], 2400);
    assert_eq!(report["temps"][0]["celsius"], 45.0);
    assert_eq!(report["battery"]["present"], true);
    assert_eq!(report["battery"]["capacity_percent"], 80);
    assert_eq!(report["battery"]["status"], "Discharging");
    assert_eq!(report["battery"]["charge_limit_percent"], 80);
    assert_eq!(report["leds"][0]["name"], "platform::kbd_backlight");
    assert_eq!(report["leds"][0]["brightness"], 2);
    assert_eq!(report["leds"][0]["max"], 3);
}

#[test]
fn battery_command_reports_absence_and_null_fields() {
    let output = run_cli(&fixture("no-battery"), &["battery"]);
    let battery = json_output(&output);

    assert_eq!(battery["present"], false);
    assert!(battery["capacity_percent"].is_null());
    assert!(battery["status"].is_null());
    assert!(battery["charge_limit_percent"].is_null());
    assert!(battery["charge_limit_writable"].is_null());
}

#[test]
fn fan_and_temperature_commands_return_empty_arrays_without_hwmon() {
    for command in ["fans", "temps"] {
        let output = run_cli(&fixture("no-hwmon"), &[command]);
        assert_eq!(json_output(&output), json!([]));
    }
}

#[test]
fn battery_limit_reports_permission_denied_without_changing_fixture() {
    let root = TempRoot::copy_fixture("readonly-limit");
    let attribute = root
        .0
        .join("sys/class/power_supply/BAT0/charge_control_end_threshold");
    let before = fs::read_to_string(&attribute).expect("read fixture charge limit");
    let mut permissions = fs::metadata(&attribute)
        .expect("read fixture permissions")
        .permissions();
    permissions.set_mode(0o444);
    fs::set_permissions(&attribute, permissions).expect("make copied fixture read-only");

    let output = run_cli(&root.0, &["battery", "limit", "85"]);

    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("permission denied"));
    assert_eq!(
        fs::read_to_string(&attribute).expect("re-read fixture charge limit"),
        before
    );
}

#[test]
fn profile_cli_reads_and_sets_a_supported_profile() {
    let root = TempRoot::copy_fixture("all-present");
    let read = json_output(&run_cli(&root.0, &["profile"]));
    assert_eq!(read["current"], "balanced");

    let updated = json_output(&run_cli(&root.0, &["profile", "set", "performance"]));
    assert_eq!(updated["current"], "performance");
    assert_eq!(
        fs::read_to_string(root.0.join("sys/firmware/acpi/platform_profile"))
            .expect("read updated profile fixture"),
        "performance\n"
    );
}

#[test]
fn battery_limit_cli_writes_an_existing_attribute() {
    let root = TempRoot::copy_fixture("all-present");
    let updated = json_output(&run_cli(&root.0, &["battery", "limit", "85"]));

    assert_eq!(updated["charge_limit_percent"], 85);
    assert_eq!(
        fs::read_to_string(
            root.0
                .join("sys/class/power_supply/BAT0/charge_control_end_threshold")
        )
        .expect("read updated charge limit fixture"),
        "85\n"
    );
}

#[test]
fn probe_serializes_missing_fields_as_json_null() {
    let report = json_output(&run_cli(&fixture("no-battery"), &["probe"]));

    assert!(report["profile"]["current"].is_null());
    assert!(report["profile"]["choices"].is_null());
    assert!(report["battery"]["capacity_percent"].is_null());
    assert_eq!(report["fans"], json!([]));
    assert_eq!(report["temps"], json!([]));
    assert_eq!(report["leds"], json!([]));
}
