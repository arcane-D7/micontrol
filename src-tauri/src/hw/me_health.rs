use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Observed<T> {
    pub value: Option<T>,
    pub source: String,
    pub timestamp: Option<String>,
    pub stale: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MeHealth {
    pub fw_version: Observed<String>,
    pub health_state: Observed<String>,
    pub manageability_mode: Observed<String>,
    pub user_segment_type: Observed<String>,
    pub events: Observed<Vec<MeEvent>>,
    pub services: Vec<ServiceState>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MeEvent {
    pub provider: String,
    pub id: u32,
    pub level: String,
    pub timestamp: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ServiceState {
    pub name: String,
    pub state: Observed<String>,
}

const ME_SERVICES: [&str; 5] = ["MEIx64", "issei", "IshHeci", "intcpmt", "ipf_cpu"];

#[derive(Deserialize)]
struct RawSnapshot {
    captured_at: String,
    me: Option<RawMe>,
    events: Option<Vec<MeEvent>>,
    services: Option<Vec<RawService>>,
}

#[derive(Deserialize)]
struct RawMe {
    fw_version: Option<String>,
    health_state: Option<String>,
    manageability_mode: Option<String>,
    user_segment_type: Option<String>,
    timestamp: Option<String>,
    #[serde(default)]
    stale: bool,
}

#[derive(Deserialize)]
struct RawService {
    name: String,
    state: Option<String>,
    timestamp: Option<String>,
    #[serde(default)]
    stale: bool,
}

fn observed<T>(
    value: Option<T>,
    source: &str,
    timestamp: Option<String>,
    stale: bool,
) -> Observed<T> {
    Observed {
        value,
        source: source.to_owned(),
        timestamp,
        stale,
    }
}

pub fn parse_snapshot(json: &str) -> Result<MeHealth, serde_json::Error> {
    let raw: RawSnapshot = serde_json::from_str(json)?;
    let me = raw.me;
    let me_time = Some(
        me.as_ref()
            .and_then(|m| m.timestamp.clone())
            .unwrap_or_else(|| raw.captured_at.clone()),
    );
    let make_me = |pick: fn(&RawMe) -> &Option<String>, key: &str| {
        observed(
            me.as_ref()
                .map(pick)
                .cloned()
                .flatten()
                .filter(|value| !value.trim().is_empty()),
            &format!("WMI root\\Intel_ME\\ME_System.{key}"),
            me_time.clone(),
            me.as_ref().is_some_and(|m| m.stale),
        )
    };
    let events = observed(
        raw.events,
        "Windows Event Log: Intel ME and Microsoft-Windows-WHEA-Logger",
        Some(raw.captured_at.clone()),
        false,
    );
    let raw_services = raw.services.unwrap_or_default();
    let services = ME_SERVICES
        .iter()
        .map(|name| {
            let item = raw_services
                .iter()
                .find(|service| service.name.eq_ignore_ascii_case(name));
            ServiceState {
                name: (*name).to_owned(),
                state: observed(
                    item.and_then(|service| service.state.clone())
                        .filter(|value| !value.trim().is_empty()),
                    &format!("SCM service {name}"),
                    item.and_then(|service| service.timestamp.clone())
                        .or(Some(raw.captured_at.clone())),
                    item.is_some_and(|service| service.stale),
                ),
            }
        })
        .collect();
    Ok(MeHealth {
        fw_version: make_me(|m| &m.fw_version, "FWVersion"),
        health_state: make_me(|m| &m.health_state, "HealthState"),
        manageability_mode: make_me(|m| &m.manageability_mode, "ManageabilityMode"),
        user_segment_type: make_me(|m| &m.user_segment_type, "UserSegmentType"),
        events,
        services,
    })
}

#[cfg(windows)]
pub fn read() -> MeHealth {
    let now = timestamp_now();
    let script = r#"
$ErrorActionPreference = 'Stop'
$now = [DateTime]::UtcNow.ToString('o')
$me = $null
try {
  $row = Get-WmiObject -Namespace 'root\Intel_ME' -Class 'ME_System' -ErrorAction Stop | Select-Object -First 1
  if ($row) { $me = @{ fw_version = [string]$row.FWVersion; health_state = [string]$row.HealthState; manageability_mode = [string]$row.ManageabilityMode; user_segment_type = [string]$row.UserSegmentType; timestamp = $now; stale = $false } }
} catch { }
$events = $null
try {
  $events = @(Get-WinEvent -FilterHashtable @{ LogName='System'; ProviderName=@('Intel ME','Intel(R) Management Engine Interface','Microsoft-Windows-WHEA-Logger'); StartTime=[DateTime]::Now.AddDays(-30) } -MaxEvents 40 -ErrorAction Stop | ForEach-Object { @{ provider=[string]$_.ProviderName; id=$_.Id; level=[string]$_.LevelDisplayName; timestamp=$_.TimeCreated.ToUniversalTime().ToString('o'); message=[string]$_.Message } })
} catch { }
$services = @()
foreach ($name in @('MEIx64','issei','IshHeci','intcpmt','ipf_cpu')) {
  try { $s = Get-Service -Name $name -ErrorAction Stop; $services += @{ name=$name; state=[string]$s.Status; timestamp=$now; stale=$false } } catch { }
}
@{ captured_at=$now; me=$me; events=$events; services=$services } | ConvertTo-Json -Depth 6 -Compress
"#;
    let output = powershell_json(script);
    output
        .as_deref()
        .and_then(|json| parse_snapshot(json).ok())
        .unwrap_or_else(|| unknown_snapshot(now))
}

#[cfg(not(windows))]
pub fn read() -> MeHealth {
    unknown_snapshot(timestamp_now())
}

fn timestamp_now() -> String {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs().to_string())
        .unwrap_or_else(|_| "unknown".to_owned())
}

fn unknown_snapshot(timestamp: String) -> MeHealth {
    let unknown = |source: &str| Observed {
        value: None,
        source: source.to_owned(),
        timestamp: Some(timestamp.clone()),
        stale: false,
    };
    MeHealth {
        fw_version: unknown("WMI root\\Intel_ME\\ME_System.FWVersion"),
        health_state: unknown("WMI root\\Intel_ME\\ME_System.HealthState"),
        manageability_mode: unknown("WMI root\\Intel_ME\\ME_System.ManageabilityMode"),
        user_segment_type: unknown("WMI root\\Intel_ME\\ME_System.UserSegmentType"),
        events: Observed {
            value: None,
            source: "Windows Event Log: Intel ME and Microsoft-Windows-WHEA-Logger".to_owned(),
            timestamp: Some(timestamp.clone()),
            stale: false,
        },
        services: ME_SERVICES
            .iter()
            .map(|name| ServiceState {
                name: (*name).to_owned(),
                state: unknown(&format!("SCM service {name}")),
            })
            .collect(),
    }
}

#[cfg(windows)]
fn powershell_json(script: &str) -> Option<String> {
    use crate::util::process_spawn;
    use std::time::Duration;

    let mut command = std::process::Command::new("powershell.exe");
    command.args([
        "-NoProfile",
        "-NonInteractive",
        "-ExecutionPolicy",
        "Bypass",
        "-Command",
        script,
    ]);
    let output = process_spawn::run_capture(&mut command, Duration::from_secs(12)).ok()?;
    output
        .success()
        .then(|| output.stdout_str().trim().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = r#"{"captured_at":"2026-12-12T12:00:00Z","me":{"fw_version":"16.1.30.2264","health_state":"Healthy","manageability_mode":"Consumer","user_segment_type":"Corporate","timestamp":"2026-12-12T11:59:00Z","stale":false},"events":[{"provider":"Microsoft-Windows-WHEA-Logger","id":17,"level":"Warning","timestamp":"2026-12-12T11:30:00Z","message":"Corrected hardware error"}],"services":[{"name":"MEIx64","state":"Running","timestamp":"2026-12-12T11:59:00Z","stale":false}]}"#;

    #[test]
    fn parses_me_and_whea_fixture_and_marks_unreported_services_unknown() {
        let parsed = parse_snapshot(FIXTURE).expect("fixture should parse");
        assert_eq!(parsed.fw_version.value.as_deref(), Some("16.1.30.2264"));
        assert_eq!(parsed.health_state.value.as_deref(), Some("Healthy"));
        assert_eq!(parsed.events.value.as_ref().unwrap()[0].id, 17);
        assert!(!parsed.health_state.stale);
        let absent = parsed
            .services
            .iter()
            .find(|service| service.name == "issei")
            .unwrap();
        assert_eq!(absent.state.value, None);
        assert_eq!(absent.state.source, "SCM service issei");
    }

    #[test]
    fn stale_values_remain_visible_and_are_marked_stale() {
        let fixture = FIXTURE.replace("\"stale\":false", "\"stale\":true");
        let parsed = parse_snapshot(&fixture).expect("fixture should parse");
        assert_eq!(parsed.fw_version.value.as_deref(), Some("16.1.30.2264"));
        assert!(parsed.fw_version.stale);
    }

    #[test]
    fn missing_me_data_is_unknown_not_healthy() {
        let parsed = parse_snapshot(
            r#"{"captured_at":"2026-12-12T12:00:00Z","me":null,"events":[],"services":[]}"#,
        )
        .unwrap();
        assert_eq!(parsed.health_state.value, None);
        assert!(!parsed.health_state.stale);
    }
}
