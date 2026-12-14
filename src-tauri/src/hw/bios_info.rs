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
    pub cpuid_signature: BiosObserved<String>,
    pub microcode_revision: BiosObserved<String>,
    pub microcode_revision_raw: BiosObserved<String>,
}

#[derive(Deserialize)]
struct RawSnapshot {
    captured_at: String,
    version: Option<String>,
    release_date: Option<String>,
    cpuid: Option<String>,
    microcode_revision: Option<String>,
}

fn decode_microcode_revision(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.len() != 8 || !raw.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let value = u32::from_str_radix(raw, 16).ok()?;
    // Registry snapshots may already be rendered as a numeric DWORD (for example 0000002C).
    let revision = if value & 0xFFFF_0000 == 0 {
        value
    } else {
        u32::from_le_bytes(value.to_be_bytes())
    };
    let formatted = if revision >= 0x100 {
        format!("0x{revision:04X}")
    } else {
        format!("0x{revision:X}")
    };
    Some(formatted)
}

fn decode_cpuid_signature(processor_id: &str) -> Option<String> {
    let processor_id = processor_id.trim();
    if !matches!(processor_id.len(), 8 | 16)
        || !processor_id.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return None;
    }
    let signature = processor_id.get(processor_id.len() - 8..)?;
    let signature = u32::from_str_radix(signature, 16).ok()?;
    let base_family = (signature >> 8) & 0xF;
    let base_model = (signature >> 4) & 0xF;
    let stepping = signature & 0xF;
    let family = if base_family == 0xF {
        base_family + ((signature >> 20) & 0xFF)
    } else {
        base_family
    };
    let model = if matches!(base_family, 0x6 | 0xF) {
        base_model | (((signature >> 16) & 0xF) << 4)
    } else {
        base_model
    };
    Some(format!(
        "Family {family}, Model {model:X}, Stepping {stepping}"
    ))
}

pub fn parse_snapshot(json: &str) -> Result<BiosInfo, serde_json::Error> {
    let raw: RawSnapshot = serde_json::from_str(json)?;
    let field = |value: Option<String>, source: &str| BiosObserved {
        stale: false,
        value: value.filter(|value| !value.trim().is_empty()),
        source: source.to_owned(),
        timestamp: Some(raw.captured_at.clone()),
    };
    let microcode_raw = field(
        raw.microcode_revision,
        "Registry Update Revision, little-endian bytes",
    );
    let cpuid_signature = field(
        raw.cpuid.as_deref().and_then(decode_cpuid_signature),
        "WMI Win32_Processor.ProcessorId (CPUID signature)",
    );
    let microcode_revision = field(
        microcode_raw
            .value
            .as_deref()
            .and_then(decode_microcode_revision),
        "Active CPU microcode from registry Update Revision (MSR 0x8B)",
    );
    Ok(BiosInfo {
        version: field(raw.version, "WMI Win32_BIOS.SMBIOSBIOSVersion"),
        release_date: field(raw.release_date, "WMI Win32_BIOS.ReleaseDate"),
        cpuid: field(raw.cpuid, "WMI Win32_Processor.ProcessorId"),
        cpuid_signature,
        microcode_revision,
        microcode_revision_raw: microcode_raw,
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
  if ($value -is [byte[]] -and $value.Length -eq 4) { $microcode = [BitConverter]::ToString($value).Replace('-', '') }
  elseif ($null -ne $value) { $microcode = [BitConverter]::ToString([BitConverter]::GetBytes([uint32]$value)).Replace('-', '') }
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
        cpuid_signature: missing("WMI Win32_Processor.ProcessorId (CPUID signature)"),
        microcode_revision: missing(
            "Active CPU microcode from registry Update Revision (MSR 0x8B)",
        ),
        microcode_revision_raw: missing("Registry Update Revision, little-endian bytes"),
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
        assert_eq!(
            parsed.cpuid_signature.value.as_deref(),
            Some("Family 6, Model A7, Stepping 1")
        );
        assert_eq!(
            decode_cpuid_signature("BFEBFBFF000906EA").as_deref(),
            Some("Family 6, Model 9E, Stepping 10")
        );
        assert_eq!(parsed.microcode_revision.value.as_deref(), Some("0x2C"));
        assert_eq!(
            parsed.microcode_revision_raw.value.as_deref(),
            Some("0000002C")
        );
        assert_eq!(
            parsed.microcode_revision.source,
            "Active CPU microcode from registry Update Revision (MSR 0x8B)"
        );
    }

    #[test]
    fn decodes_little_endian_microcode_and_keeps_missing_values_unknown() {
        assert_eq!(
            decode_microcode_revision("19010000").as_deref(),
            Some("0x0119")
        );
        assert_eq!(
            decode_microcode_revision("0000002C").as_deref(),
            Some("0x2C")
        );
        assert_eq!(decode_microcode_revision("").as_deref(), None);
        assert_eq!(decode_microcode_revision("xyz").as_deref(), None);

        let parsed = parse_snapshot(r#"{"captured_at":"now","version":null,"release_date":null,"cpuid":null,"microcode_revision":""}"#).unwrap();
        assert_eq!(parsed.microcode_revision.value, None);
        assert_eq!(parsed.microcode_revision_raw.value, None);
        assert_eq!(parsed.cpuid_signature.value, None);
    }

    #[test]
    fn unavailable_sources_remain_unknown() {
        let parsed = parse_snapshot(r#"{"captured_at":"2026-12-12T12:00:00Z","version":null,"release_date":null,"cpuid":null,"microcode_revision":null}"#).unwrap();
        assert_eq!(parsed.version.value, None);
        assert_eq!(parsed.release_date.value, None);
        assert!(!parsed.version.stale);
    }
}
