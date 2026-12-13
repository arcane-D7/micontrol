use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BiosObserved<T> {
    pub value: Option<T>,
    pub source: String,
    pub timestamp: Option<String>,
    pub stale: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BiosInfo {
    pub version: BiosObserved<String>,
    pub release_date: BiosObserved<String>,
    pub cpuid: BiosObserved<String>,
    pub microcode_revision: BiosObserved<String>,
}

#[derive(Deserialize)]
struct RawSnapshot {
    captured_at: String,
    version: Option<String>,
    release_date: Option<String>,
    cpuid: Option<String>,
    microcode_revision: Option<String>,
}

pub fn parse_snapshot(json: &str) -> Result<BiosInfo, serde_json::Error> {
    let raw: RawSnapshot = serde_json::from_str(json)?;
    let field = |value: Option<String>, source: &str| BiosObserved {
        stale: false,
        value: value.filter(|value| !value.trim().is_empty()),
        source: source.to_owned(),
        timestamp: Some(raw.captured_at.clone()),
    };
    Ok(BiosInfo {
        version: field(raw.version, "WMI Win32_BIOS.SMBIOSBIOSVersion"),
        release_date: field(raw.release_date, "WMI Win32_BIOS.ReleaseDate"),
        cpuid: field(raw.cpuid, "WMI Win32_Processor.ProcessorId"),
        microcode_revision: field(
            raw.microcode_revision,
            "Registry HKLM\\HARDWARE\\DESCRIPTION\\System\\CentralProcessor\\0\\Update Revision",
        ),
    })
}

#[cfg(windows)]
pub fn read() -> BiosInfo {
    let script = r#"
$ErrorActionPreference = 'Stop'
$now = [DateTime]::UtcNow.ToString('o')
$bios = $null; $cpu = $null; $microcode = $null
try { $bios = Get-CimInstance -ClassName Win32_BIOS -ErrorAction Stop | Select-Object -First 1 } catch { }
try { $cpu = Get-CimInstance -ClassName Win32_Processor -ErrorAction Stop | Select-Object -First 1 } catch { }
try {
  $item = Get-ItemProperty -LiteralPath 'HKLM:\HARDWARE\DESCRIPTION\System\CentralProcessor\0' -Name 'Update Revision' -ErrorAction Stop
  $value = $item.'Update Revision'
  if ($value -is [byte[]]) { $microcode = [BitConverter]::ToString($value).Replace('-', '') }
  elseif ($null -ne $value) { $microcode = ('{0:X8}' -f [uint32]$value) }
} catch { }
@{ captured_at=$now; version=$(if ($bios) { [string]$bios.SMBIOSBIOSVersion } else { $null }); release_date=$(if ($bios) { [string]$bios.ReleaseDate } else { $null }); cpuid=$(if ($cpu) { [string]$cpu.ProcessorId } else { $null }); microcode_revision=$microcode } | ConvertTo-Json -Compress
"#;
    powershell_json(script)
        .as_deref()
        .and_then(|json| parse_snapshot(json).ok())
        .unwrap_or_else(unknown_snapshot)
}

#[cfg(not(windows))]
pub fn read() -> BiosInfo {
    unknown_snapshot()
}

fn unknown_snapshot() -> BiosInfo {
    let timestamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs().to_string())
        .unwrap_or_else(|_| "unknown".to_owned());
    let missing = |source: &str| BiosObserved {
        value: None,
        source: source.to_owned(),
        timestamp: Some(timestamp.clone()),
        stale: false,
    };
    BiosInfo {
        version: missing("WMI Win32_BIOS.SMBIOSBIOSVersion"),
        release_date: missing("WMI Win32_BIOS.ReleaseDate"),
        cpuid: missing("WMI Win32_Processor.ProcessorId"),
        microcode_revision: missing(
            "Registry HKLM\\HARDWARE\\DESCRIPTION\\System\\CentralProcessor\\0\\Update Revision",
        ),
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
    let output = process_spawn::run_capture(&mut command, Duration::from_secs(8)).ok()?;
    output
        .success()
        .then(|| output.stdout_str().trim().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = r#"{"captured_at":"2026-12-12T12:00:00Z","version":"XMAKB5R0P0J","release_date":"2025-05-14T00:00:00Z","cpuid":"000A0671","microcode_revision":"0000002C"}"#;

    #[test]
    fn parses_bios_cpuid_and_microcode_fixture_with_sources() {
        let parsed = parse_snapshot(FIXTURE).expect("fixture should parse");
        assert_eq!(parsed.version.value.as_deref(), Some("XMAKB5R0P0J"));
        assert_eq!(parsed.cpuid.value.as_deref(), Some("000A0671"));
        assert_eq!(parsed.microcode_revision.value.as_deref(), Some("0000002C"));
        assert_eq!(
            parsed.microcode_revision.source,
            "Registry HKLM\\HARDWARE\\DESCRIPTION\\System\\CentralProcessor\\0\\Update Revision"
        );
    }

    #[test]
    fn unavailable_sources_remain_unknown() {
        let parsed = parse_snapshot(r#"{"captured_at":"2026-12-12T12:00:00Z","version":null,"release_date":null,"cpuid":null,"microcode_revision":null}"#).unwrap();
        assert_eq!(parsed.version.value, None);
        assert_eq!(parsed.release_date.value, None);
        assert!(!parsed.version.stale);
    }
}
