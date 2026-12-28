//! Tauri commands for direct hardware I/O (audio, charging, IoT, performance).
//!
//! Wraps IoTService IPC, audio, and performance control for frontend invocation.

use crate::elev_bridge;
use crate::hw::audio::{
    list_audio_devices as hw_list_audio, set_playback_mute as hw_set_mute,
    set_playback_volume as hw_set_volume, AudioDeviceList, AudioVolumeResult,
};
use crate::hw::charging::{get_charging_threshold as hw_get_charge, ChargingResult};
use crate::hw::errors::{ErrorResponse, HardwareError};
use crate::hw::iotservice;
use crate::hw::iotservice::{IotDeviceInfo, IotEvent, IotWifiList, WiFiItem};
use crate::hw::performance::{
    get_perf_debug as hw_perf_debug, get_performance_mode as hw_get_perf, PerfDebugInfo,
    PerformanceResult,
};
use crate::hw::screen_cast::{
    list_cast_devices as hw_list_cast, open_cast_panel as hw_open_cast_panel,
    probe_cast_capabilities as hw_probe_cast, scan_cast_devices as hw_scan_cast,
    start_casting as hw_start_cast, stop_casting as hw_stop_cast, CastCapabilityReport, CastDevice,
    CastResult, CastScanReport, CastState,
};
use crate::hw::wifi::{self, WifiNetwork, WifiStatus};
use crate::state::{AppState, PerformanceMode};
use crate::util::blocking::{run_blocking, run_blocking_timeout};
use crate::util::panic::lock_or_recover;
use tauri::State;

#[tauri::command]
pub async fn prepare_driver_install(
    id: String,
) -> Result<crate::hw::driver_prepare::PrepareDriverInstall, ErrorResponse> {
    crate::hw::driver_prepare::prepare(id)
        .await
        .map_err(ErrorResponse::from)
}

#[tauri::command]
pub fn get_driver_catalog() -> crate::hw::driver_catalog::DriverCatalog {
    crate::hw::driver_catalog::get_driver_catalog()
}

#[tauri::command]
pub async fn refresh_driver_catalog() -> crate::hw::driver_catalog::DriverCatalog {
    crate::hw::driver_catalog::refresh_driver_catalog().await
}

const RAW_ECRAM_WRITE_ENABLE_ENV: &str = "MICONTROL_ENABLE_RAW_ECRAM_WRITE";

#[tauri::command]
pub fn get_npu_utilization() -> crate::hw::npu_util::NpuUtilization {
    crate::hw::npu_util::read_npu_utilization()
}

#[tauri::command]
pub fn get_npu_sysman() -> crate::hw::npu_sysman::NpuSysman {
    crate::hw::npu_sysman::read_npu_sysman()
}
const RAW_ECRAM_WRITE_MAX_BYTES: usize = 32;

#[tauri::command]
pub fn get_wmi_inventory() -> serde_json::Value {
    serde_json::json!({
        "methods": &crate::hw::wmi_inventory::WMI_METHODS,
        "wmaaReadModes": &crate::hw::wmi_inventory::WMAA_READ_MODES,
    })
}

#[tauri::command]
pub async fn get_performance_mode(
    _state: State<'_, AppState>,
) -> Result<PerformanceMode, ErrorResponse> {
    // S24-013: Wrap in run_blocking , hw_get_perf() does sync WMI/registry I/O.
    run_blocking(hw_get_perf).await.map_err(ErrorResponse::from)
}

#[tauri::command]
pub async fn set_performance_mode(
    mode: PerformanceMode,
    state: State<'_, AppState>,
) -> Result<PerformanceResult, ErrorResponse> {
    // S62: mode switching from the UI must NEVER trigger a UAC prompt. The
    // user-visible contract is "profile changes are silent" , if the bridge
    // and the scheduled task are both unavailable, we return an error (the UI
    // shows the toast with retry) instead of popping a UAC dialog out of a
    // background action. run_elevated's UAC fallback is reserved for explicit
    // user-initiated installer/driver operations.
    let raw = elev_bridge::run_elevated_no_prompt(
        "set_performance_mode",
        serde_json::json!({ "mode": mode }),
    )
    .await?;
    let result: PerformanceResult =
        serde_json::from_value(raw).map_err(|e| format!("Unexpected elevated result: {e}"))?;
    *lock_or_recover(&state.performance_mode) = result.mode;
    Ok(result)
}

#[tauri::command]
pub async fn get_charging_threshold(_state: State<'_, AppState>) -> Result<u8, ErrorResponse> {
    // Cheap, non-elevated: the *requested* limit from the registry. It is the
    // value the segmented control edits , NOT proof the firmware took it.
    // `get_charge_limit_state` carries the firmware truth.
    run_blocking(hw_get_charge)
        .await
        .map_err(ErrorResponse::from)
}

/// Firmware truth: requested vs applied-on-hardware, plus why not.
///
/// The readback prefers the `ecram_service` pipe (SYSTEM, always alive,
/// single-digit ms, no elevation) and falls back to the elevated ladder only
/// when the service pipe cannot answer (service down, or an old deploy
/// without the `charge_limit_read` op). Before this, every readback was an
/// elevated round-trip, and a busy bridge pipe plus a missing scheduled task
/// turned a 10 ms read into "Could not be read back from the firmware".
///
/// P1-2 (recheck 2026-11-11): a read that comes back `applied=false` while
/// care is on is *also* the cheapest place to notice a drift, so it kicks off
/// the gated reconciler. The reconcile is fire-and-forget , the read must not
/// pay for an elevated write , and the gate caps it at one write per 5 min, so
/// a UI that polls this command cannot turn into a write loop.
#[tauri::command]
pub async fn get_charge_limit_state() -> Result<crate::hw::charging::ChargeLimitState, ErrorResponse>
{
    // The pipe read is blocking IO: fixed pool, never the async runtime.
    let via_pipe = run_blocking(move || {
        Ok::<crate::hw::charging::ChargeLimitState, crate::hw::errors::HardwareError>(
            crate::hw::charging::read_charge_limit_state_app(),
        )
    })
    .await
    .map_err(ErrorResponse::from)?;

    let state = if via_pipe.source != "registry" {
        via_pipe
    } else {
        let raw =
            elev_bridge::run_elevated("get_charge_limit_state", serde_json::json!({})).await?;
        let mut state: crate::hw::charging::ChargeLimitState = serde_json::from_value(raw)
            .map_err(|e| ErrorResponse::from(HardwareError::Other(format!("deserialize: {e}"))))?;
        state.requested_threshold = crate::hw::charging::get_requested_threshold();
        state.applied = state.hardware_threshold == Some(state.requested_threshold);
        state
    };

    // Refresh the app-side cache the hold state renders from: this is where
    // the app process learns the firmware value. Cached states keep their
    // original confirmation time (note_firmware_state never re-stamps).
    crate::hw::charging::note_firmware_state(&state);

    if !state.applied && state.requested_threshold < 100 {
        #[cfg(windows)]
        tauri::async_runtime::spawn(async {
            crate::hw::charging::reconcile_charge_limit("read-back").await;
        });
    }

    Ok(state)
}

/// Live hold state , the phase the machine is really in, plus the numbers the
/// UI shows ("holding at 80", "above the limit, this firmware cannot
/// discharge", "charging to 80").
///
/// Cheap by design: it reads the cached battery snapshot and the last verified
/// firmware value, so the battery tab can poll it without WMI or elevation.
#[tauri::command]
pub fn get_charge_hold_state() -> crate::hw::charging::ChargeHoldState {
    crate::hw::charging::current_hold_state()
}

#[tauri::command]
pub async fn set_charging_threshold(
    threshold: u8,
    state: State<'_, AppState>,
) -> Result<ChargingResult, ErrorResponse> {
    let raw = elev_bridge::run_elevated(
        "set_charging_threshold",
        serde_json::json!({ "threshold": threshold }),
    )
    .await?;
    let result: ChargingResult =
        serde_json::from_value(raw).map_err(|e| format!("Unexpected elevated result: {e}"))?;
    *lock_or_recover(&state.charging_threshold) = result.threshold;
    crate::hw::charging::persist_requested_threshold(result.threshold);
    Ok(result)
}

// ── Battery Care toggle (firmware field, same as the limit) ────────────────

#[tauri::command]
pub async fn get_battery_care() -> Result<bool, ErrorResponse> {
    // The MICommonInterface instance query is denied to non-admin callers
    // (0x80041003), so the read runs in the elevated helper , never in-process.
    let raw = elev_bridge::run_elevated("get_battery_care", serde_json::json!({})).await?;
    Ok(raw.as_bool().unwrap_or(false))
}

#[tauri::command]
pub async fn set_battery_care(enabled: bool) -> Result<ChargingResult, ErrorResponse> {
    let current_requested = crate::hw::charging::get_requested_threshold();
    let limit = if enabled { current_requested } else { 100 };
    let raw = elev_bridge::run_elevated(
        "set_battery_care",
        serde_json::json!({ "enabled": enabled, "limit": limit }),
    )
    .await?;
    let result: ChargingResult = serde_json::from_value(raw).map_err(|e| {
        ErrorResponse::from(HardwareError::Other(format!(
            "Unexpected elevated result: {e}"
        )))
    })?;
    crate::hw::charging::persist_requested_threshold(crate::hw::charging::battery_care_target(
        enabled, limit,
    ));
    Ok(result)
}

/// Returns diagnostic information about the performance mode control channel:
/// - which WMI instance was found
/// - whether a live SetPerformanceMode call succeeds
/// - current registry and overlay mode
/// - VHF device path if discovered
/// This runs in the main (non-elevated) process since it's read-only.
#[tauri::command]
pub async fn get_perf_debug() -> Result<PerfDebugInfo, ErrorResponse> {
    // S24-013: Wrap in run_blocking , hw_perf_debug() does sync I/O.
    run_blocking(move || Ok(hw_perf_debug()))
        .await
        .map_err(ErrorResponse::from)
}

// ── Scenario rules (P2-6: auto perf-mode on AC/DC) ───────────────────────────
//
// The rules themselves live in `hw::scenario_rules` and are applied by the IoT
// event listener (5 s tick) through the elevated dispatcher , i.e. they keep
// working with the Performance tab unmounted and the window hidden. These
// commands are the **user-scope** half: they read/create the HKCU config and
// expose the backend's last-application status so the UI can subscribe instead
// of owning the loop.

/// Scenario-rules state exposed to the UI.
///
/// Flat fields (rather than nested `LastApplication`) keep the TypeScript
/// contract trivial and tolerant of a not-yet-applied rule.
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct ScenarioRulesView {
    /// Rules master switch , the registry `RulesEnabled` value, NOT the
    /// notification switch `Enabled`.
    pub enabled: bool,
    pub on_ac_mode: Option<PerformanceMode>,
    pub on_battery_mode: Option<PerformanceMode>,
    pub last_event: Option<String>,
    pub last_mode: Option<PerformanceMode>,
    pub last_ok: Option<bool>,
    pub last_detail: Option<String>,
    pub last_at_unix_ms: Option<u64>,
    pub applied_total: u64,
    pub failed_total: u64,
}

#[cfg(windows)]
fn scenario_rules_view() -> ScenarioRulesView {
    let cfg = crate::hw::scenario_rules::ScenarioRulesConfig::load_or_create();
    let status = crate::hw::scenario_rules::status();
    let last = status.last_application;
    ScenarioRulesView {
        enabled: cfg.enabled,
        on_ac_mode: cfg.on_ac_mode,
        on_battery_mode: cfg.on_battery_mode,
        last_event: last.as_ref().map(|l| l.event.clone()),
        last_mode: last.as_ref().map(|l| l.mode),
        last_ok: last.as_ref().map(|l| l.ok),
        last_detail: last.as_ref().map(|l| l.detail.clone()),
        last_at_unix_ms: last.as_ref().map(|l| l.at_unix_ms),
        applied_total: status.applied_total,
        failed_total: status.failed_total,
    }
}

#[cfg(not(windows))]
fn scenario_rules_view() -> ScenarioRulesView {
    ScenarioRulesView::default()
}

/// Read the scenario-rule config (HKCU, no elevation) + last application.
#[tauri::command]
pub async fn get_scenario_rules() -> Result<ScenarioRulesView, ErrorResponse> {
    run_blocking(|| -> crate::hw::errors::HardwareResult<ScenarioRulesView> {
        Ok(scenario_rules_view())
    })
    .await
    .map_err(ErrorResponse::from)
}

/// Persist the scenario-rule config (HKCU, no elevation) and echo it back.
#[tauri::command]
pub async fn set_scenario_rules(
    enabled: bool,
    on_ac_mode: Option<PerformanceMode>,
    on_battery_mode: Option<PerformanceMode>,
) -> Result<ScenarioRulesView, ErrorResponse> {
    run_blocking(
        move || -> crate::hw::errors::HardwareResult<ScenarioRulesView> {
            #[cfg(windows)]
            crate::hw::scenario_rules::set_rules(enabled, on_ac_mode, on_battery_mode)
                .map_err(HardwareError::Registry)?;
            #[cfg(not(windows))]
            {
                let _ = (enabled, on_ac_mode, on_battery_mode);
            }
            Ok(scenario_rules_view())
        },
    )
    .await
    .map_err(ErrorResponse::from)
}

/// Read all ACPI ERAM fields via direct IoTDriver IOCTL access.
///
/// Returns the decoded `EramMap` with all known register fields.
#[tauri::command]
pub async fn get_ecram_map() -> Result<crate::hw::ecram::EramMap, ErrorResponse> {
    run_blocking(crate::hw::ecram::read_eram_map)
        .await
        .map_err(ErrorResponse::from)
}

/// The current driver exposes fixed ECRAM ranges only; EC Log paging is not supported.
#[tauri::command]
pub async fn get_ec_log_diagnostics() -> crate::hw::ec_log::EcLogDiagnostics {
    crate::hw::ec_log::unavailable_diagnostics()
}

/// Read a named IoT region via direct IoTDriver IOCTL and return it as hex.
///
/// Supported values: `ERAM`, `SMA2`, `IOT_STATUS`, `IOT_SENSORS`.
#[tauri::command]
pub async fn get_iot_region_hex(region: String) -> Result<String, ErrorResponse> {
    run_blocking(move || {
        let bytes = crate::hw::ecram::read_named_region(&region)?;
        Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
    })
    .await
    .map_err(ErrorResponse::from)
}

/// Write raw hex bytes into EC RAM via direct IoTDriver IOCTL.
#[tauri::command]
pub async fn write_iot_hex(address: String, hex_data: String) -> Result<(), ErrorResponse> {
    run_blocking(move || {
        let addr = u64::from_str_radix(address.trim_start_matches("0x"), 16)
            .map_err(|e| HardwareError::Other(format!("invalid address: {e}")))?;

        let normalized: String = hex_data
            .chars()
            .filter(|c| !c.is_ascii_whitespace() && *c != ',' && *c != '-')
            .collect();

        if normalized.is_empty() || !normalized.len().is_multiple_of(2) {
            return Err(HardwareError::Other(
                "hex_data must contain an even number of hex digits".to_string(),
            ));
        }

        let bytes = (0..normalized.len())
            .step_by(2)
            .map(|i| {
                u8::from_str_radix(&normalized[i..i + 2], 16)
                    .map_err(|e| HardwareError::Other(format!("invalid hex byte: {e}")))
            })
            .collect::<Result<Vec<u8>, HardwareError>>()?;

        let is_known_safe = is_known_safe_single_byte_write(addr, bytes.as_slice());
        if !is_known_safe {
            if !raw_ecram_write_enabled() {
                return Err(HardwareError::Other(format!(
                    "Raw ECRAM writes are disabled. Set {}=1 to enable advanced writes.",
                    RAW_ECRAM_WRITE_ENABLE_ENV
                )));
            }
            if bytes.len() > RAW_ECRAM_WRITE_MAX_BYTES {
                return Err(HardwareError::Other(format!(
                    "Raw write too large: {} bytes (max {})",
                    bytes.len(),
                    RAW_ECRAM_WRITE_MAX_BYTES
                )));
            }
            if !is_eram_range(addr, bytes.len()) {
                let eram_start = crate::hw::ecram::get_eram_base();
                return Err(HardwareError::Other(format!(
                    "Raw write denied: address range must stay inside ERAM (0x{:#X}..0x{:#X})",
                    eram_start,
                    eram_start + crate::hw::ecram::ERAM_SIZE as u64
                )));
            }
        }

        crate::hw::ecram::write_ecram(addr, &bytes)
    })
    .await
    .map_err(ErrorResponse::from)
}

/// Read `count` bytes (1–256) from ECRAM at `address`.
///
/// Tries the direct IoTDriver IOCTL first; the unprivileged app is refused by
/// the driver's process-name check, so it falls back to the ecram_service JSON
/// pipe (which runs as SYSTEM from the DriverStore). Returns the bytes as a
/// lowercase hex string.
#[tauri::command]
pub async fn read_ecram_raw(address: String, count: u32) -> Result<String, ErrorResponse> {
    run_blocking(move || {
        let addr = u64::from_str_radix(address.trim_start_matches("0x"), 16)
            .map_err(|e| HardwareError::Other(format!("invalid address: {e}")))?;

        if !(1..=256).contains(&count) {
            return Err(HardwareError::Other("count must be 1–256".to_string()));
        }

        // S32-002: Restrict raw reads to the known EC address regions.
        // Arbitrary physical-address reads should not be exposed to the webview.
        if !is_known_ec_range(addr, count as usize) {
            return Err(HardwareError::Other(format!(
                "address 0x{addr:08X} is outside the known EC register regions"
            )));
        }

        // The direct IOCTL requires the caller to be the DriverStore
        // `IoTService.exe`; the unprivileged app is always refused at open
        // ("Open IoT driver device") , expected, not the reason a read fails.
        // The ecram_service JSON pipe is the authoritative source.
        let count = count as usize;
        let direct_err = match crate::hw::ecram::read_ecram(addr, count) {
            Ok(bytes) => {
                return Ok(bytes.iter().map(|b| format!("{b:02x}")).collect());
            }
            Err(e) => e,
        };
        log::debug!(
            target: "commands::hardware",
            "read_ecram_raw: direct IOCTL failed for 0x{addr:08X} ({direct_err}); trying ecram_service pipe"
        );

        match crate::hw::ecram::read_ecram_via_pipe_result(addr, count) {
            Ok(bytes) if bytes.len() == count => {
                Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
            }
            Ok(bytes) => Err(HardwareError::Ecram(format!(
                "Short read from ecram_service pipe at 0x{addr:08X}: {} of {count} bytes",
                bytes.len()
            ))),
            Err(pipe_err) => {
                let kind = crate::hw::ecram::classify_region_block(&pipe_err);
                Err(HardwareError::EcramBlocked {
                    region: format!("0x{addr:08X}"),
                    kind,
                    detail: format!(
                        "read of 0x{addr:08X} ({count} bytes) failed , ecram_service: {pipe_err}; \
                         the app's own direct IOCTL was refused by the driver: {direct_err}"
                    ),
                })
            }
        }
    })
    .await
    .map_err(ErrorResponse::from)
}

/// S32-002: Returns true when `addr..addr+len` is within one of the known EC
/// register regions (ERAM, SMA2, IOT_STATUS, IOT_SENSORS, sensor block).
fn is_known_ec_range(addr: u64, len: usize) -> bool {
    use crate::hw::ecram;
    let regions = [
        (ecram::get_eram_base(), ecram::ERAM_SIZE as u64),
        (ecram::SMA2_BASE, ecram::SMA2_SIZE as u64),
        (ecram::IOT_STATUS_BASE, ecram::IOT_STATUS_SIZE as u64),
        (ecram::ECRAM_SENSOR_BLOCK, ecram::ECRAM_SENSOR_SIZE as u64),
    ];
    let end = addr.saturating_add(len as u64);
    regions
        .iter()
        .any(|(start, size)| addr >= *start && end <= start + size)
}

/// Returns whether the current process is running with an elevated (Administrator) token.
#[tauri::command]
pub fn is_elevated() -> bool {
    crate::hw::ecram::is_process_elevated()
}

// ── IoTService IPC commands ──────────────────────────────────────────────────

/// Check whether the IoTService named pipe is available.
#[tauri::command]
pub async fn iot_pipe_available() -> Result<bool, ErrorResponse> {
    Ok(iotservice::is_available())
}

/// Ensure the ecram_service (IoT bridge) is installed and running.
/// Called from the frontend when the IoT pipe is not available.
///
/// Garante IoTSvc através do MiControlBridge, executado como SYSTEM e com
/// permissões para configurar as ações de recuperação do serviço.
#[tauri::command]
pub async fn ensure_iot_service() -> Result<serde_json::Value, ErrorResponse> {
    let result =
        elev_bridge::run_elevated_bridge_only("ensure_ecram_service", serde_json::Value::Null)
            .await
            .map_err(ErrorResponse::from)?;
    Ok(result)
}

/// Ensure the autonomous MiControlBridge service is installed and running.
/// Returns the service status. Called at startup by the backend and exposed
/// so the UI can surface bridge status in the System tab.
#[tauri::command]
pub async fn ensure_bridge_service() -> Result<serde_json::Value, ErrorResponse> {
    crate::elev_bridge::ensure_bridge_service()
        .await
        .map_err(ErrorResponse::from)
}

/// Get all available IoT device info via IoTService IPC.
#[tauri::command]
pub async fn get_iot_device_info() -> Result<IotDeviceInfo, ErrorResponse> {
    run_blocking(move || Ok(iotservice::get_device_info()))
        .await
        .map_err(ErrorResponse::from)
}

/// Get the full IoT WiFi provisioning list in one call.
///
/// Consolidates `get_iot_wifi_status`, `get_iot_wifi_count`, and
/// `get_iot_wifi_by_index` into a single command that returns an
/// [`IotWifiList`] with the connection status, count, and all networks.
#[tauri::command]
pub async fn get_iot_wifi_list() -> Result<IotWifiList, ErrorResponse> {
    run_blocking(move || Ok(iotservice::get_wifi_list()))
        .await
        .map_err(ErrorResponse::from)
}

/// Force IoT device to connect to provisioned WiFi via IoTService IPC.
#[tauri::command]
pub async fn iot_connect_wifi() -> Result<(), ErrorResponse> {
    run_blocking(iotservice::connect_wifi)
        .await
        .map_err(ErrorResponse::from)
}

/// Write a WiFi network to the IoT device provisioning list via IPC.
#[tauri::command]
pub async fn iot_write_wifi_item(item: WiFiItem) -> Result<(), ErrorResponse> {
    run_blocking(move || iotservice::write_wifi_item(&item))
        .await
        .map_err(ErrorResponse::from)
}

/// Delete a WiFi network from the IoT device by SSID via IPC.
#[tauri::command]
pub async fn iot_delete_wifi_item(ssid: String) -> Result<(), ErrorResponse> {
    run_blocking(move || iotservice::delete_wifi_item(&ssid))
        .await
        .map_err(ErrorResponse::from)
}

/// Clear all provisioned WiFi networks on the IoT device via IPC.
#[tauri::command]
pub async fn iot_empty_wifi_items() -> Result<(), ErrorResponse> {
    run_blocking(iotservice::empty_wifi_items)
        .await
        .map_err(ErrorResponse::from)
}

/// Set the IoT device status via IPC.
#[tauri::command]
pub async fn iot_set_device_status(status: String) -> Result<(), ErrorResponse> {
    run_blocking(move || iotservice::set_device_status(&status))
        .await
        .map_err(ErrorResponse::from)
}

/// Reset the IoT device via IPC.
#[tauri::command]
pub async fn iot_reset_device() -> Result<(), ErrorResponse> {
    run_blocking(iotservice::reset_device)
        .await
        .map_err(ErrorResponse::from)
}

/// Send a unified IoT event notification to IoTService via IPC.
///
/// Consolidates `iot_notify_power_event`, `iot_notify_ec_event`,
/// `iot_report_suspending`, `iot_report_shutting_down`, and
/// `iot_report_windows_ready` into a single command that accepts an
/// [`IotEvent`] enum.
#[tauri::command]
pub async fn iot_notify_event(event: IotEvent) -> Result<(), ErrorResponse> {
    run_blocking(move || iotservice::notify_event(&event))
        .await
        .map_err(ErrorResponse::from)
}

/// Re-launch the application as administrator (UAC prompt) and exit the current instance.
///
/// This triggers the standard Windows UAC prompt.  If the user approves, a new
/// elevated instance of the app starts and this instance exits.
#[tauri::command]
pub async fn relaunch_as_admin(app: tauri::AppHandle) -> Result<(), ErrorResponse> {
    #[cfg(windows)]
    {
        crate::elev_bridge::relaunch_self_as_admin()?;
        app.exit(0);
    }
    #[cfg(not(windows))]
    {
        let _ = app;
        return Err(ErrorResponse::new(
            "NOT_SUPPORTED",
            "re-launch as admin is only supported on Windows",
        ));
    }
    #[allow(unreachable_code)]
    Ok(())
}

fn raw_ecram_write_enabled() -> bool {
    std::env::var(RAW_ECRAM_WRITE_ENABLE_ENV)
        .map(|v| {
            let v = v.trim().to_ascii_lowercase();
            v == "1" || v == "true" || v == "yes" || v == "on"
        })
        .unwrap_or(false)
}

fn is_eram_range(addr: u64, len: usize) -> bool {
    if len == 0 {
        return false;
    }
    // S23-002: Use DSDT-discovered base instead of compile-time constant.
    let start = crate::hw::ecram::get_eram_base();
    let end = start + crate::hw::ecram::ERAM_SIZE as u64;
    let write_end = addr.saturating_add(len as u64);
    addr >= start && write_end <= end
}

fn is_known_safe_single_byte_write(addr: u64, data: &[u8]) -> bool {
    if data.len() != 1 || !is_eram_range(addr, 1) {
        return false;
    }
    let offset = (addr - crate::hw::ecram::get_eram_base()) as usize;
    crate::hw::ecram::get_safe_write_offsets().contains(&(offset as u8))
}

// ── WiFi commands ────────────────────────────────────────────────────────

/// Scan for available WiFi networks.
#[tauri::command]
pub async fn wifi_scan() -> Result<Vec<WifiNetwork>, ErrorResponse> {
    // `scan_networks` is async on purpose: the 4 s radio settle is an async
    // sleep, so it no longer parks a fixed-pool thread doing nothing.
    wifi::scan_networks().await.map_err(ErrorResponse::from)
}

/// Get current WiFi connection status.
#[tauri::command]
pub async fn wifi_status() -> Result<WifiStatus, ErrorResponse> {
    run_blocking(wifi::get_status)
        .await
        .map_err(ErrorResponse::from)
}

/// Connect to a WiFi network.
///
/// `security` is the label reported by `wifi_scan` (`WPA2-Personal`,
/// `WPA3-Personal`, `Open`, `Enterprise (802.1X)`, …). It selects the profile
/// that is written, and lets 802.1X / legacy networks fail with an explicit
/// reason instead of a 15 s "association not confirmed" timeout.
#[tauri::command]
pub async fn wifi_connect(
    ssid: String,
    password: Option<String>,
    security: Option<String>,
) -> Result<(), ErrorResponse> {
    run_blocking(move || wifi::connect(&ssid, password.as_deref(), security.as_deref()))
        .await
        .map_err(ErrorResponse::from)
}

/// Disconnect from current WiFi network.
#[tauri::command]
pub async fn wifi_disconnect() -> Result<(), ErrorResponse> {
    run_blocking(wifi::disconnect)
        .await
        .map_err(ErrorResponse::from)
}

// ── Audio device commands ──────────────────────────────────────────────────

/// List all audio devices grouped by playback/capture.
#[tauri::command]
pub async fn get_audio_devices() -> Result<AudioDeviceList, ErrorResponse> {
    run_blocking(hw_list_audio)
        .await
        .map_err(ErrorResponse::from)
}

/// Get the current playback volume and mute state.
#[tauri::command]
pub async fn get_audio_volume() -> Result<AudioVolumeResult, ErrorResponse> {
    run_blocking(crate::hw::audio::get_playback_volume)
        .await
        .map_err(ErrorResponse::from)
}

/// Set the master playback volume (0-100).
#[tauri::command]
pub async fn set_audio_volume(volume: u8) -> Result<AudioVolumeResult, ErrorResponse> {
    run_blocking(move || hw_set_volume(volume))
        .await
        .map_err(ErrorResponse::from)
}

/// Mute/unmute the default playback device.
#[tauri::command]
pub async fn set_audio_mute(muted: bool) -> Result<AudioVolumeResult, ErrorResponse> {
    run_blocking(move || hw_set_mute(muted))
        .await
        .map_err(ErrorResponse::from)
}

/// Set the default audio playback device by device ID.
#[tauri::command]
pub async fn set_audio_default_endpoint(device_id: String) -> Result<(), ErrorResponse> {
    run_blocking(move || crate::hw::audio::set_default_endpoint(&device_id))
        .await
        .map_err(ErrorResponse::from)
}

// ── Screen Cast commands ──────────────────────────────────────────────────

/// List known projection endpoints with their live connection state.
#[tauri::command]
pub async fn get_cast_devices() -> Result<Vec<CastDevice>, ErrorResponse> {
    run_blocking(hw_list_cast)
        .await
        .map_err(ErrorResponse::from)
}

/// Bounded discovery run (DeviceWatcher). The picker selector needs a ~30 s
/// discovery window on this host (probed), so the command carries its own
/// timeout instead of the 15 s default.
#[tauri::command]
pub async fn scan_cast_devices() -> Result<CastScanReport, ErrorResponse> {
    run_blocking_timeout(std::time::Duration::from_secs(45), hw_scan_cast)
        .await
        .map_err(ErrorResponse::from)
}

/// Attempt a real connection to a device. Windows takes up to ~30 s to
/// answer a cast request on this host (probed), so the command carries its
/// own timeout instead of the 15 s default.
#[tauri::command]
pub async fn start_casting(device_id: String) -> Result<CastResult, ErrorResponse> {
    run_blocking_timeout(std::time::Duration::from_secs(45), move || {
        hw_start_cast(&device_id)
    })
    .await
    .map_err(ErrorResponse::from)
}

/// Open the Windows projection panel (Win+K equivalent). Explicit fallback.
#[tauri::command]
pub async fn open_cast_panel() -> Result<CastResult, ErrorResponse> {
    run_blocking(hw_open_cast_panel)
        .await
        .map_err(ErrorResponse::from)
}

/// Session state summary (per-endpoint IsConnected + last attempt).
#[tauri::command]
pub async fn get_cast_state() -> Result<CastState, ErrorResponse> {
    run_blocking(crate::hw::screen_cast::get_cast_state)
        .await
        .map_err(ErrorResponse::from)
}

/// Live capability probe with per-API evidence (cached per process). The
/// first run includes a real cast attempt (~30 s on this host).
#[tauri::command]
pub async fn probe_cast_capabilities() -> Result<CastCapabilityReport, ErrorResponse> {
    run_blocking_timeout(std::time::Duration::from_secs(60), hw_probe_cast)
        .await
        .map_err(ErrorResponse::from)
}

/// Stop casting (closes the Windows Connect panel).
#[tauri::command]
pub async fn stop_casting() -> Result<CastResult, ErrorResponse> {
    run_blocking(hw_stop_cast)
        .await
        .map_err(ErrorResponse::from)
}

// ── WMAA / WMI MiInterface commands (elevated) ──────────────────────────────
//
// All WMAA commands require admin privileges and are dispatched through the
// elevated bridge. The WMI MiInterface (MiInterface method on
// MICommonInterface class) provides direct EC access via ACPI WMAA method,
// bypassing the IoTDriver.sys process name check.

/// Read a WMAA register via WMI MiInterface (elevated).
///
/// - `fun2`: Sub-command group (0x0800=EC func, 0x0A00=MI info, 0x0C00=misc, 0x1000=sensor)
/// - `fun3`: Parameter / sub-command ID
#[tauri::command]
pub async fn wmi_ec_read(
    fun2: u16,
    fun3: u16,
) -> Result<crate::hw::wmi_ec::WmaaResponse, ErrorResponse> {
    let raw = elev_bridge::run_elevated(
        "wmi_ec_read",
        serde_json::json!({ "fun2": fun2, "fun3": fun3 }),
    )
    .await?;
    serde_json::from_value(raw)
        .map_err(|e| ErrorResponse::from(HardwareError::Other(format!("deserialize: {e}"))))
}

/// Write a WMAA register via WMI MiInterface (elevated).
///
/// - `fun2`: Sub-command group
/// - `fun3`: Parameter / sub-command ID
/// - `fun4`: Extended data (for write commands)
#[tauri::command]
pub async fn wmi_ec_write(
    fun2: u16,
    fun3: u16,
    fun4: u32,
) -> Result<crate::hw::wmi_ec::WmaaResponse, ErrorResponse> {
    let raw = elev_bridge::run_elevated(
        "wmi_ec_write",
        serde_json::json!({ "fun2": fun2, "fun3": fun3, "fun4": fun4 }),
    )
    .await?;
    serde_json::from_value(raw)
        .map_err(|e| ErrorResponse::from(HardwareError::Other(format!("deserialize: {e}"))))
}

/// Get the current performance mode via WMAA (elevated).
#[tauri::command]
pub async fn wmi_ec_get_performance_mode() -> Result<String, ErrorResponse> {
    let raw =
        elev_bridge::run_elevated("wmi_ec_get_performance_mode", serde_json::json!({})).await?;
    Ok(raw.as_str().unwrap_or("Unknown").to_string())
}

/// Set the performance mode via WMAA (elevated).
///
/// Mode values: 5=Performance, 6=Balanced, 7=Quiet, 8=SuperQuiet, 9=UltraPerformance, 10=Extreme
#[tauri::command]
pub async fn wmi_ec_set_performance_mode(mode: u16) -> Result<(), ErrorResponse> {
    let _ = elev_bridge::run_elevated(
        "wmi_ec_set_performance_mode",
        serde_json::json!({ "mode": mode }),
    )
    .await?;
    Ok(())
}

/// Read battery state of health (0-100%) via WMAA (elevated).
#[tauri::command]
pub async fn wmi_ec_read_battery_health() -> Result<u32, ErrorResponse> {
    let raw =
        elev_bridge::run_elevated("wmi_ec_read_battery_health", serde_json::json!({})).await?;
    Ok(raw.as_u64().unwrap_or(0) as u32)
}

/// Read AC adapter power in watts via WMAA (elevated).
///
/// P2 (audit 2026-11-07): on machines without the WMAA adapter-power class this
/// used to fail with `0x80041002` (`WBEM_E_NOT_FOUND`) on every poll , 115
/// failures in 49 h. It now returns a **structured answer**:
/// `{ supported: false, watts: null, reason }`. That is a success, not an error,
/// and the caller can simply hide the field.
#[tauri::command]
pub async fn wmi_ec_read_adapter_power(
) -> Result<crate::hw::adapter_power::AdapterPowerReading, ErrorResponse> {
    crate::hw::adapter_power::read_via_bridge()
        .await
        .map_err(ErrorResponse::from)
}

/// Read all EC sensor data in one call via WMAA (elevated).
#[tauri::command]
pub async fn wmi_ec_read_sensor_data() -> Result<crate::hw::wmi_ec::EcSensorData, ErrorResponse> {
    let raw = elev_bridge::run_elevated("wmi_ec_read_sensor_data", serde_json::json!({})).await?;
    serde_json::from_value(raw)
        .map_err(|e| ErrorResponse::from(HardwareError::Other(format!("deserialize: {e}"))))
}

// `wmi_ec_set_brightness_data` was removed: WMAA (0x1000, 0x02, FUN4) is the
// charging-protection setter, not display brightness. Writing a brightness
// level there rewrote the battery limit (see hw::charging module docs).

/// Set SAGV (System Agent Geyserville) mode via WMAA (elevated).
#[tauri::command]
pub async fn wmi_ec_set_sagv_mode(mode: u32) -> Result<(), ErrorResponse> {
    let _ = elev_bridge::run_elevated("wmi_ec_set_sagv_mode", serde_json::json!({ "mode": mode }))
        .await?;
    Ok(())
}

/// Set PL1 power limit flag via WMAA (elevated).
#[tauri::command]
pub async fn wmi_ec_set_pl1_flag(enabled: bool) -> Result<(), ErrorResponse> {
    let _ = elev_bridge::run_elevated(
        "wmi_ec_set_pl1_flag",
        serde_json::json!({ "enabled": enabled }),
    )
    .await?;
    Ok(())
}

/// Set EPOF (emergency power off) flag via WMAA (elevated).
#[tauri::command]
pub async fn wmi_ec_set_epof_flag(enabled: bool) -> Result<(), ErrorResponse> {
    let _ = elev_bridge::run_elevated(
        "wmi_ec_set_epof_flag",
        serde_json::json!({ "enabled": enabled }),
    )
    .await?;
    Ok(())
}

/// Set MI usage type via WMAA (elevated).
#[tauri::command]
pub async fn wmi_ec_set_mi_usage_type(enabled: bool) -> Result<(), ErrorResponse> {
    let _ = elev_bridge::run_elevated(
        "wmi_ec_set_mi_usage_type",
        serde_json::json!({ "enabled": enabled }),
    )
    .await?;
    Ok(())
}

/// Set WMID type via WMAA (elevated).
#[tauri::command]
pub async fn wmi_ec_set_wmid_type(val: u32) -> Result<(), ErrorResponse> {
    let _ = elev_bridge::run_elevated("wmi_ec_set_wmid_type", serde_json::json!({ "val": val }))
        .await?;
    Ok(())
}

/// Set lid open type via WMAA (elevated).
#[tauri::command]
pub async fn wmi_ec_set_lid_open_type(val: u32) -> Result<(), ErrorResponse> {
    let _ = elev_bridge::run_elevated(
        "wmi_ec_set_lid_open_type",
        serde_json::json!({ "val": val }),
    )
    .await?;
    Ok(())
}

/// Set removable type via WMAA (elevated).
#[tauri::command]
pub async fn wmi_ec_set_removable_type(val: u32) -> Result<(), ErrorResponse> {
    let _ = elev_bridge::run_elevated(
        "wmi_ec_set_removable_type",
        serde_json::json!({ "val": val }),
    )
    .await?;
    Ok(())
}

/// Set auto-adjustable illumination via WMAA (elevated).
#[tauri::command]
pub async fn wmi_ec_set_auto_illumination(enabled: bool) -> Result<(), ErrorResponse> {
    let _ = elev_bridge::run_elevated(
        "wmi_ec_set_auto_illumination",
        serde_json::json!({ "enabled": enabled }),
    )
    .await?;
    Ok(())
}

/// Set label mode via WMAA (elevated).
#[tauri::command]
pub async fn wmi_ec_set_label_mode(enabled: bool) -> Result<(), ErrorResponse> {
    let _ = elev_bridge::run_elevated(
        "wmi_ec_set_label_mode",
        serde_json::json!({ "enabled": enabled }),
    )
    .await?;
    Ok(())
}

// ── HQWmiCommonInterface (BIOS control via WMI) ────────────────────────────
//
// SEC-11: these seven commands write to the BIOS. They no longer accept a raw
// `req: String`. Each takes a typed, `deny_unknown_fields` envelope so an
// unknown field or an out-of-allowlist value is rejected at the Tauri boundary
// (before any elevation), then routes through the elevated bridge, where the
// dispatcher re-validates the same envelope and derives a fixed wire token.
// A compromised webview cannot reorder boot devices, reset the BIOS or flip
// the radio domain: the arbitrary string never exists in the protocol.
//
// Shape follows `wmi_ec_read`: serialize the typed envelope, `run_elevated`
// (whose bridge error converts to `ErrorResponse` via `?`), then deserialize
// the `HqWmiResponse`. No bare-String result signature is introduced, keeping
// the central error-catalog ratchet green.

#[tauri::command]
pub async fn hq_set_performance_mode(
    req: crate::hw::hq_wmi::HqSetPerformanceModeReq,
) -> Result<crate::hw::hq_wmi::HqWmiResponse, ErrorResponse> {
    let args = serde_json::to_value(&req)
        .map_err(|e| ErrorResponse::from(HardwareError::Other(format!("serialize: {e}"))))?;
    let raw = elev_bridge::run_elevated("hq_set_performance_mode", args).await?;
    serde_json::from_value(raw)
        .map_err(|e| ErrorResponse::from(HardwareError::Other(format!("deserialize: {e}"))))
}

#[tauri::command]
pub async fn hq_change_boot_option(
    req: crate::hw::hq_wmi::HqChangeBootOptionReq,
) -> Result<crate::hw::hq_wmi::HqWmiResponse, ErrorResponse> {
    let args = serde_json::to_value(&req)
        .map_err(|e| ErrorResponse::from(HardwareError::Other(format!("serialize: {e}"))))?;
    let raw = elev_bridge::run_elevated("hq_change_boot_option", args).await?;
    serde_json::from_value(raw)
        .map_err(|e| ErrorResponse::from(HardwareError::Other(format!("deserialize: {e}"))))
}

#[tauri::command]
pub async fn hq_load_default(
    req: crate::hw::hq_wmi::HqLoadDefaultReq,
) -> Result<crate::hw::hq_wmi::HqWmiResponse, ErrorResponse> {
    let args = serde_json::to_value(&req)
        .map_err(|e| ErrorResponse::from(HardwareError::Other(format!("serialize: {e}"))))?;
    let raw = elev_bridge::run_elevated("hq_load_default", args).await?;
    serde_json::from_value(raw)
        .map_err(|e| ErrorResponse::from(HardwareError::Other(format!("deserialize: {e}"))))
}

#[tauri::command]
pub async fn hq_s5_rtc_wake_enable(
    req: crate::hw::hq_wmi::HqS5RtcWakeEnableReq,
) -> Result<crate::hw::hq_wmi::HqWmiResponse, ErrorResponse> {
    let args = serde_json::to_value(&req)
        .map_err(|e| ErrorResponse::from(HardwareError::Other(format!("serialize: {e}"))))?;
    let raw = elev_bridge::run_elevated("hq_s5_rtc_wake_enable", args).await?;
    serde_json::from_value(raw)
        .map_err(|e| ErrorResponse::from(HardwareError::Other(format!("deserialize: {e}"))))
}

#[tauri::command]
pub async fn hq_enable_pxe_boot(
    req: crate::hw::hq_wmi::HqEnablePxeBootReq,
) -> Result<crate::hw::hq_wmi::HqWmiResponse, ErrorResponse> {
    let args = serde_json::to_value(&req)
        .map_err(|e| ErrorResponse::from(HardwareError::Other(format!("serialize: {e}"))))?;
    let raw = elev_bridge::run_elevated("hq_enable_pxe_boot", args).await?;
    serde_json::from_value(raw)
        .map_err(|e| ErrorResponse::from(HardwareError::Other(format!("deserialize: {e}"))))
}

#[tauri::command]
pub async fn hq_set_wifi_country_code(
    req: crate::hw::hq_wmi::HqSetWifiCountryCodeReq,
) -> Result<crate::hw::hq_wmi::HqWmiResponse, ErrorResponse> {
    let args = serde_json::to_value(&req)
        .map_err(|e| ErrorResponse::from(HardwareError::Other(format!("serialize: {e}"))))?;
    let raw = elev_bridge::run_elevated("hq_set_wifi_country_code", args).await?;
    serde_json::from_value(raw)
        .map_err(|e| ErrorResponse::from(HardwareError::Other(format!("deserialize: {e}"))))
}

#[tauri::command]
pub async fn hq_set_shipping_country_code(
    req: crate::hw::hq_wmi::HqSetShippingCountryCodeReq,
) -> Result<crate::hw::hq_wmi::HqWmiResponse, ErrorResponse> {
    let args = serde_json::to_value(&req)
        .map_err(|e| ErrorResponse::from(HardwareError::Other(format!("serialize: {e}"))))?;
    let raw = elev_bridge::run_elevated("hq_set_shipping_country_code", args).await?;
    serde_json::from_value(raw)
        .map_err(|e| ErrorResponse::from(HardwareError::Other(format!("deserialize: {e}"))))
}

// ── Thermal Zone (ACPI temperature) ────────────────────────────────────────

#[tauri::command]
pub async fn get_thermal_zones() -> Result<Vec<crate::hw::thermal::ThermalZoneInfo>, ErrorResponse>
{
    run_blocking(crate::hw::thermal::get_thermal_zones)
        .await
        .map_err(ErrorResponse::from)
}

#[tauri::command]
pub async fn get_primary_thermal_zone() -> Result<crate::hw::thermal::ThermalZoneInfo, ErrorResponse>
{
    run_blocking(crate::hw::thermal::get_primary_thermal_zone)
        .await
        .map_err(ErrorResponse::from)
}

// ── Fn-Key Customization (EC 0x4A) ──────────────────────────────────────────

/// Get the current Fn-key mode (Fn-lock state).
#[tauri::command]
pub async fn get_function_key() -> Result<crate::hw::fn_key::FnKeyStatus, ErrorResponse> {
    run_blocking(crate::hw::fn_key::get_function_key)
        .await
        .map_err(ErrorResponse::from)
}

/// Set the Fn-key mode (Fn-lock toggle). Requires elevation.
#[tauri::command]
pub async fn set_function_key(mode: crate::hw::fn_key::FnKeyMode) -> Result<(), ErrorResponse> {
    elev_bridge::run_elevated("set_function_key", serde_json::json!({ "mode": mode })).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_safe_offsets_are_allowed() {
        let addr = crate::hw::ecram::ERAM_BASE + 0x96;
        assert!(is_known_safe_single_byte_write(addr, &[80]));
    }

    #[test]
    fn non_whitelisted_offset_is_not_known_safe() {
        let addr = crate::hw::ecram::ERAM_BASE + 0x10;
        assert!(!is_known_safe_single_byte_write(addr, &[1]));
    }

    #[test]
    fn eram_range_check_rejects_outside() {
        let addr = crate::hw::ecram::ERAM_BASE + crate::hw::ecram::ERAM_SIZE as u64 + 1;
        assert!(!is_eram_range(addr, 1));
    }
}
