//! Tauri commands for system-level operations (display, fan, battery, etc.).
//!
//! Delegates to the `hw` module for each hardware domain and wraps
//! results in Tauri-compatible response types.

use crate::elev_bridge;
use crate::hw::audio::{get_playback_volume as hw_get_audio, AudioVolumeResult};
use crate::hw::battery::{get_battery_info as hw_get_battery, BatteryInfo};
use crate::hw::charging::get_charging_threshold as hw_get_charge;
use crate::hw::discovery::{global_profile, HardwareProfile};
use crate::hw::display::{
    get_ai_brightness_config as hw_get_ai_cfg, get_available_refresh_rates as hw_get_refresh_rates,
    get_display_info as hw_get_display, set_hdr as hw_set_hdr, AiBrightnessConfig, DisplayInfo,
};
use crate::hw::errors::{ErrorResponse, HardwareError};
use crate::hw::fan::{get_fan_info as hw_get_fan, FanInfo, FanMode, FanModeResult};
use crate::hw::overview::{get_overview_snapshot as hw_get_overview, OverviewSnapshot};
use crate::hw::performance::get_performance_mode as hw_get_perf;
use crate::hw::processes::{get_process_list as hw_get_processes, ProcessInfo};
use crate::hw::startup::{get_autostart as hw_get_autostart, set_autostart as hw_set_autostart};
use crate::hw::startup_manager::{
    apply_local_toggle as hw_apply_startup_toggle, elevated_args as startup_toggle_args,
    get_startup_items as hw_get_startup_items, invalidate_cache as invalidate_startup_cache,
    plan_toggle as hw_plan_startup_toggle, StartupSnapshot, TogglePlan,
};
use crate::hw::system_info::{get_system_info as hw_get_sysinfo, SystemInfo};
use crate::hw::taskmgr::{
    get_network_interfaces as hw_get_network, get_task_manager as hw_get_task_manager,
    kill_process as hw_kill_process, NetworkInterfaceSample, ProcessTaskInfo,
};
use crate::hw::touchpad::{
    get_touchpad_info as hw_get_touchpad, set_touchpad_edge_slide as hw_set_touchpad_edge_slide,
    set_touchpad_gesture_screenshot as hw_set_touchpad_gesture_screenshot,
    set_touchpad_haptics as hw_set_touchpad_haptics,
    set_touchpad_haptics_intensity as hw_set_touchpad_haptics_intensity,
    set_touchpad_repress as hw_set_touchpad_repress,
    set_touchpad_sensitivity as hw_set_touchpad_sensitivity, TouchpadInfo, TouchpadSensitivity,
};
use crate::hw::update::{get_update_status as hw_get_update_status, UpdateStatus};
use crate::state::PerformanceMode;
use crate::util::blocking::run_blocking;

#[tauri::command]
pub async fn set_ish_sensor_consent(
    enabled: bool,
) -> Result<crate::hw::ish_sensors::IshDiagnostics, ErrorResponse> {
    crate::hw::ish_sensors::set_consent(enabled).map_err(ErrorResponse::from)
}

#[tauri::command]
pub async fn get_ish_sensor_diagnostics(
) -> Result<crate::hw::ish_sensors::IshDiagnostics, ErrorResponse> {
    crate::hw::ish_sensors::read_diagnostics().map_err(ErrorResponse::from)
}

static LAST_BATTERY_ERROR_WARN_MS: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);

fn battery_error_warn_due(now_ms: u64, previous_ms: u64) -> bool {
    previous_ms == 0 || now_ms.saturating_sub(previous_ms) >= 60_000
}

fn should_log_battery_error(now_ms: u64) -> bool {
    let previous = LAST_BATTERY_ERROR_WARN_MS.load(std::sync::atomic::Ordering::Relaxed);
    if !battery_error_warn_due(now_ms, previous) {
        return false;
    }
    LAST_BATTERY_ERROR_WARN_MS
        .compare_exchange(
            previous,
            now_ms,
            std::sync::atomic::Ordering::Relaxed,
            std::sync::atomic::Ordering::Relaxed,
        )
        .is_ok()
}

#[tauri::command]
pub async fn get_battery_info() -> Result<BatteryInfo, ErrorResponse> {
    let started = std::time::Instant::now();
    log::debug!(target: "cmd::system", "get_battery_info: start");
    let result = run_blocking(hw_get_battery)
        .await
        .map_err(ErrorResponse::from);

    // S48-001: The in-process (unprivileged) WMAA adapter-power read is
    // denied on this platform (same 0x80041003 pattern as the thermal WMI
    // classes). The elevated bridge (SYSTEM) CAN read it , the dedicated
    // `wmi_ec_read_adapter_power` command already proves it works. When the
    // local read inside get_battery_info came back None but the machine is
    // plugged in, re-probe via the elevated bridge so the UI gets a real
    // wattage instead of hiding the charging field.
    //
    // P2 (corrected): this goes through `hw::adapter_power`, which now uses a
    // *time-bounded* gate instead of a permanent latch. `0x80041002` is a
    // degraded-provider hiccup on this machine (18 451 successful reads on
    // 2026-11-02…06), so a failure pauses the probe for 60 s and then retries ,
    // it never hides the wattage for the rest of the session.
    let mut result = result;
    if let Ok(info) = &mut result {
        if info.is_plugged
            && info.ac_input_power_mw.is_none()
            && !crate::hw::adapter_power::probe_deferred()
        {
            match crate::hw::adapter_power::read_via_bridge_no_prompt().await {
                Ok(reading) => {
                    if let Some(watts) = reading.watts {
                        info.ac_input_power_mw = Some((watts.min(i32::MAX as u32) as i32) * 1000);
                        log::debug!(
                            target: "cmd::system",
                            "get_battery_info: elevated adapter-power fallback -> {} W",
                            watts
                        );
                    } else {
                        log::debug!(
                            target: "cmd::system",
                            "get_battery_info: adapter power unavailable this poll ({})",
                            reading.reason.as_deref().unwrap_or("unknown")
                        );
                    }
                }
                Err(e) => {
                    log::debug!(
                        target: "cmd::system",
                        "get_battery_info: elevated adapter-power fallback unavailable: {e}"
                    );
                }
            }
        }
    }

    match &result {
        Ok(info) => log::debug!(
            target: "cmd::system",
            "get_battery_info: ok plugged={} charging={} voltage_mv={} charge_rate_mw={} ac_input_power_mw={:?} elapsed_ms={}",
            info.is_plugged,
            info.is_charging,
            info.voltage_mv,
            info.charge_rate_mw,
            info.ac_input_power_mw,
            started.elapsed().as_millis()
        ),
        Err(error) => {
            let now_ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_millis() as u64)
                .unwrap_or(0);
            let message = format!(
                "get_battery_info: failed after {} ms: {}",
                started.elapsed().as_millis(),
                error.message
            );
            if should_log_battery_error(now_ms) {
                log::warn!(target: "cmd::system", "{message}");
            } else {
                log::debug!(target: "cmd::system", "{message}");
            }
        }
    }
    result
}

#[tauri::command]
pub async fn get_display_info() -> Result<DisplayInfo, ErrorResponse> {
    run_blocking(hw_get_display)
        .await
        .map_err(ErrorResponse::from)
}

#[tauri::command]
pub async fn set_brightness(level: u8) -> Result<(), ErrorResponse> {
    // If auto-brightness is active, record the delta so the adaptive loop
    // uses the user's chosen value as the new shifted baseline rather than
    // reverting to the pure lux-based calculation.
    // S26-007: Wrap in run_blocking , hw_get_ai_cfg() does sync registry I/O.
    let cfg = run_blocking(move || Ok(hw_get_ai_cfg()))
        .await
        .map_err(ErrorResponse::from)?;
    if cfg.enabled {
        crate::hw::display::record_user_brightness_override(level);
    }
    elev_bridge::run_elevated("set_brightness", serde_json::json!({ "level": level }))
        .await
        .map(|raw| {
            if let Some(source) = raw.as_str() {
                crate::hw::display::persist_brightness_source_for_user(source);
            }
        })
        .map_err(ErrorResponse::from)
}

#[tauri::command]
pub async fn set_hdr(enabled: bool) -> Result<(), ErrorResponse> {
    // DisplayConfigSetDeviceInfo operates on the current user's interactive
    // session and does NOT require administrator privileges , call directly.
    run_blocking(move || hw_set_hdr(enabled))
        .await
        .map_err(ErrorResponse::from)
}

#[tauri::command]
pub async fn set_ai_brightness(enabled: bool) -> Result<(), ErrorResponse> {
    // Always reset the user override when toggling auto-brightness so the
    // loop starts fresh with no inherited delta.
    crate::hw::display::clear_user_brightness_override();
    elev_bridge::run_elevated(
        "set_ai_brightness",
        serde_json::json!({ "enabled": enabled }),
    )
    .await
    .map(|_| ())
    .map_err(ErrorResponse::from)
}

#[tauri::command]
pub async fn get_ai_brightness_config() -> Result<AiBrightnessConfig, ErrorResponse> {
    // S24-013: Wrap in run_blocking , hw_get_ai_cfg() does sync registry I/O.
    run_blocking(move || Ok(hw_get_ai_cfg()))
        .await
        .map_err(ErrorResponse::from)
}

#[tauri::command]
pub async fn set_ai_brightness_config(config: AiBrightnessConfig) -> Result<(), ErrorResponse> {
    // Config change invalidates the old offset (different curve parameters).
    crate::hw::display::clear_user_brightness_override();
    // The mode is user state: persist it in THIS process first. Routing it
    // through the elevated helper wrote it under another profile, which is
    // why Smart always came back as Formula after an update.
    crate::hw::display::persist_brightness_mode_for_user(&config.mode)
        .map_err(ErrorResponse::from)?;
    let registry = elev_bridge::run_elevated(
        "set_ai_brightness_config",
        serde_json::json!({ "config": config }),
    )
    .await;
    if let Err(e) = registry {
        // The mode already landed; the HKLM mirror is what failed. Say so
        // without pretending the whole save failed (the UI reads the mode
        // from the user store).
        log::warn!("[display] brightness registry mirror failed after the mode was saved: {e}");
    }
    Ok(())
}

/// Get the smart-brightness learned model (for the Display settings stats bar).
#[tauri::command]
pub async fn get_smart_brightness_model() -> Result<serde_json::Value, ErrorResponse> {
    let model = crate::hw::display::get_smart_model();
    let (total, mature) = crate::hw::display::smart_model_stats();
    Ok(serde_json::json!({
        "model": model,
        "total_samples": total,
        "mature_buckets": mature,
    }))
}

/// Clear the smart-brightness learned model ("Reset learning" button).
#[tauri::command]
pub async fn reset_smart_brightness_model() -> Result<(), ErrorResponse> {
    crate::hw::display::reset_smart_model();
    Ok(())
}

#[tauri::command]
pub async fn get_fan_info() -> Result<FanInfo, ErrorResponse> {
    // S36-038: The unprivileged process is DENIED access to the thermal WMI
    // classes (EsifDeviceInformation / MSAcpi_ThermalZoneTemperature →
    // 0x80041003 "Access to a CIM resource was not available to the client").
    //
    // First try the in-process read (fast, no round-trip). If CPU/GPU
    // temperatures come back empty AND the elevated bridge is available,
    // re-run with readings fetched from the bridge service (SYSTEM process,
    // which CAN read those WMI classes).
    //
    // The EC's active performance mode has the same restriction
    // (`MICommonInterface` → "Access denied" for user-mode CIM), so it is read
    // through the elevated bridge as well. It is the *only* honest source for
    // "which mode is the machine in": the registry holds the user's preference
    // and can disagree with the EC indefinitely.
    let local = run_blocking(crate::hw::fan::get_fan_info)
        .await
        .map_err(ErrorResponse::from)?;

    if local.cpu_temp_celsius.is_none() && local.gpu_temp_celsius.is_none() {
        let elevated = crate::hw::fan::get_elevated_thermal_readings().await;
        let has_thermal = elevated.cpu_temp.is_some() || elevated.gpu_temp.is_some();
        if has_thermal {
            // The elevated round-trip just succeeded, so the same path can
            // answer for the EC mode without risking a second stall.
            let ec = crate::hw::fan::get_ec_active_mode().await;
            return run_blocking(move || crate::hw::fan::get_fan_info_seeded(elevated, ec))
                .await
                .map_err(ErrorResponse::from);
        }
    }

    let mut info = local;
    if info.ec_active.is_none() {
        // No elevated thermal reading: only ask for the EC mode when the bridge
        // is known to be running, so a missing service costs nothing per poll.
        if crate::elev_bridge::is_bridge_service_available() {
            let ec = crate::hw::fan::get_ec_active_mode().await;
            info.ec_active = ec.map(|(_, mode)| mode);
            info.ec_active_raw = ec.map(|(raw, _)| raw);
        }
    }
    Ok(info)
}

/// Apply a fan mode and return what actually happened.
///
/// The reply is a [`FanModeResult`], not a bare success: on this platform
/// "Fixed Speed" cannot pin RPM (IGCL enumerates no fans) and "Off" only
/// selects the SuperQuiet EC profile, so the UI needs the real effect to avoid
/// promising fan control it does not have.
#[tauri::command]
pub async fn set_fan_mode(
    mode: FanMode,
    speed_percent: u8,
) -> Result<FanModeResult, ErrorResponse> {
    let data = elev_bridge::run_elevated(
        "set_fan_mode",
        serde_json::json!({ "mode": mode, "speed_percent": speed_percent }),
    )
    .await
    .map_err(ErrorResponse::from)?;
    crate::hw::fan::persist_fan_last_known_good_for_user(&mode, speed_percent);
    Ok(FanModeResult::from_bridge(&data))
}

#[tauri::command]
pub async fn get_touchpad_info() -> Result<TouchpadInfo, ErrorResponse> {
    let started = std::time::Instant::now();
    log::debug!(target: "cmd::system", "get_touchpad_info: start");
    // S64: this read is registry-only (HKCU\SOFTWARE\MI\Touchpad) plus an
    // in-memory profile lookup, so it can never legitimately need 15 s. A
    // timeout here means the blocking pool itself is saturated by hung WMI
    // tasks (the battery/WMI contention), not that this read is slow , the
    // default 15 s budget only made the UI wait for a slot. A short budget
    // surfaces the real cause quickly and lets the next poll succeed.
    //
    // STAB-ROUND-1 (P2-f): 5 s still let a saturated pool park this leg for
    // five seconds, five times in a session. The normal read is milliseconds;
    // 2 s is already 100× the healthy path and fails fast.
    const TOUCHPAD_READ_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(2);
    let result =
        crate::util::blocking::run_blocking_timeout(TOUCHPAD_READ_TIMEOUT, hw_get_touchpad)
            .await
            .map_err(ErrorResponse::from);
    match &result {
        Ok(info) => log::debug!(
            target: "cmd::system",
            "get_touchpad_info: ok sensitivity={:?} haptics={} gesture_screenshot={} repress={} edge_slide={} elapsed_ms={}",
            info.sensitivity,
            info.haptics_enabled,
            info.gesture_screenshot,
            info.trackpad_repress,
            info.edge_slide,
            started.elapsed().as_millis()
        ),
        Err(error) => log::warn!(
            target: "cmd::system",
            "get_touchpad_info: failed after {} ms: {}",
            started.elapsed().as_millis(),
            error.message
        ),
    }
    result
}

#[tauri::command]
pub async fn set_touchpad_sensitivity(
    sensitivity: TouchpadSensitivity,
) -> Result<(), ErrorResponse> {
    run_blocking(move || hw_set_touchpad_sensitivity(sensitivity))
        .await
        .map_err(ErrorResponse::from)
}

#[tauri::command]
pub async fn set_touchpad_haptics(enabled: bool) -> Result<(), ErrorResponse> {
    run_blocking(move || hw_set_touchpad_haptics(enabled))
        .await
        .map_err(ErrorResponse::from)
}

#[tauri::command]
pub async fn set_touchpad_haptics_intensity(
    intensity: crate::hw::touchpad::HapticsIntensity,
) -> Result<(), ErrorResponse> {
    run_blocking(move || hw_set_touchpad_haptics_intensity(intensity))
        .await
        .map_err(ErrorResponse::from)
}

#[tauri::command]
pub async fn set_touchpad_gesture_screenshot(enabled: bool) -> Result<(), ErrorResponse> {
    run_blocking(move || hw_set_touchpad_gesture_screenshot(enabled))
        .await
        .map_err(ErrorResponse::from)
}

#[tauri::command]
pub async fn set_touchpad_repress(enabled: bool) -> Result<(), ErrorResponse> {
    run_blocking(move || hw_set_touchpad_repress(enabled))
        .await
        .map_err(ErrorResponse::from)
}

#[tauri::command]
pub async fn set_touchpad_edge_slide(enabled: bool) -> Result<(), ErrorResponse> {
    run_blocking(move || hw_set_touchpad_edge_slide(enabled))
        .await
        .map_err(ErrorResponse::from)
}

#[tauri::command]
pub async fn get_system_info() -> Result<SystemInfo, ErrorResponse> {
    run_blocking(hw_get_sysinfo)
        .await
        .map_err(ErrorResponse::from)
}

/// Hardware identity + specs for the Overview tab.
///
/// Static fields are read once per process and cached; the per-call work is a
/// free-space query and the tick counter. See `hw::overview` for the costs.
#[tauri::command]
pub async fn get_overview_snapshot() -> Result<OverviewSnapshot, ErrorResponse> {
    run_blocking(hw_get_overview)
        .await
        .map_err(ErrorResponse::from)
}

#[tauri::command]
pub async fn get_process_list() -> Result<Vec<ProcessInfo>, ErrorResponse> {
    run_blocking(move || Ok(hw_get_processes()))
        .await
        .map_err(ErrorResponse::from)
}

#[tauri::command]
pub async fn get_task_manager() -> Result<Vec<ProcessTaskInfo>, ErrorResponse> {
    run_blocking(move || Ok(hw_get_task_manager()))
        .await
        .map_err(ErrorResponse::from)
}

#[tauri::command]
pub async fn kill_process(pid: u32) -> Result<(), ErrorResponse> {
    run_blocking(move || hw_kill_process(pid))
        .await
        .map_err(ErrorResponse::from)
}

#[tauri::command]
pub async fn get_network_perf() -> Result<Vec<NetworkInterfaceSample>, ErrorResponse> {
    run_blocking(move || Ok(hw_get_network()))
        .await
        .map_err(ErrorResponse::from)
}

#[tauri::command]
pub async fn get_available_refresh_rates() -> Result<Vec<u32>, ErrorResponse> {
    // S25-009: Propagate errors instead of silently returning empty vec.
    run_blocking(hw_get_refresh_rates)
        .await
        .map_err(ErrorResponse::from)
}

#[tauri::command]
pub async fn set_refresh_rate(hz: u32) -> Result<(), ErrorResponse> {
    elev_bridge::run_elevated("set_refresh_rate", serde_json::json!({ "hz": hz }))
        .await
        .map(|_| ())
        .map_err(ErrorResponse::from)
}

#[tauri::command]
pub async fn set_adaptive_refresh_rate(enabled: bool) -> Result<(), ErrorResponse> {
    // Writes HKLM registry key , requires elevation.
    // The value only reaches the panel on the next boot (the Intel driver reads
    // it at start-up), and there is no API to observe the switching, so record
    // the write here (user hive, so the UI can say "applied , takes effect after
    // reboot" until the machine restarts) instead of pretending it is live.
    elev_bridge::run_elevated(
        "set_adaptive_refresh_rate",
        serde_json::json!({ "enabled": enabled }),
    )
    .await
    .map(|_| ())
    .map_err(ErrorResponse::from)?;
    crate::hw::display::mark_drrs_applied();
    Ok(())
}

#[tauri::command]
pub async fn get_autostart() -> Result<bool, ErrorResponse> {
    run_blocking(hw_get_autostart)
        .await
        .map_err(ErrorResponse::from)
}

#[tauri::command]
pub async fn set_autostart(enabled: bool) -> Result<(), ErrorResponse> {
    run_blocking(move || hw_set_autostart(enabled))
        .await
        .map_err(ErrorResponse::from)?;
    // S26-005b: Keep the SYSTEM bridge watchdog in sync with the user's
    // autostart preference , no autostart ⇒ no watchdog auto-relaunch.
    crate::hw::crash_recovery::set_watchdog_enabled(enabled);
    Ok(())
}

// ── Windows startup manager ─────────────────────────────────────────────────

/// Enumerate every startup entry Windows knows about.
///
/// `refresh` bypasses the 5-second cache (manual refresh button). The snapshot
/// carries the task-scan status so the UI can say when scheduled tasks could
/// not be read instead of silently showing a shorter list.
#[tauri::command]
pub async fn get_startup_items(refresh: Option<bool>) -> Result<StartupSnapshot, ErrorResponse> {
    // STAB-ROUND-1 (P2-f): the registry + StartupApproved enumeration takes
    // ~1.15 s (36 entries), and it used to sit in the pool with the default
    // 15 s budget. A wedged pool then held a UI-open path for a quarter of a
    // minute. 5 s is >4× the measured healthy time and bounds the slot; with
    // the fixed pool now waiting asynchronously, this only costs a worker
    // thread, never the Tokio runtime.
    const STARTUP_ITEMS_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);
    crate::util::blocking::run_blocking_timeout(STARTUP_ITEMS_TIMEOUT, move || {
        hw_get_startup_items(refresh.unwrap_or(false))
    })
    .await
    .map_err(ErrorResponse::from)
}

/// Enable/disable one startup entry.
///
/// Run keys and Startup-folder shortcuts are switched through the same
/// `StartupApproved` blob Task Manager writes; scheduled tasks through the
/// Task Scheduler API. Machine-wide entries go through the elevated bridge
/// (`startup_toggle`) with an enum-only payload , no arbitrary paths.
#[tauri::command]
pub async fn set_startup_item(id: String, enabled: bool) -> Result<(), ErrorResponse> {
    let plan = run_blocking(move || hw_plan_startup_toggle(&id))
        .await
        .map_err(ErrorResponse::from)?;

    match &plan {
        TogglePlan::ElevatedApproved { .. } => {
            elev_bridge::run_elevated("startup_toggle", startup_toggle_args(&plan, enabled))
                .await
                .map_err(ErrorResponse::from)?;
        }
        TogglePlan::LocalApproved { .. } => {
            let plan = plan.clone();
            run_blocking(move || hw_apply_startup_toggle(&plan, enabled))
                .await
                .map_err(ErrorResponse::from)?;
        }
        TogglePlan::Task { .. } => {
            let local_plan = plan.clone();
            let local = run_blocking(move || hw_apply_startup_toggle(&local_plan, enabled)).await;
            if let Err(local_err) = local {
                // A rejection that is not a permissions problem (e.g. the task
                // has no logon trigger) will not be fixed by elevation.
                if matches!(&local_err, HardwareError::NotSupported(_)) {
                    return Err(ErrorResponse::from(local_err));
                }
                // A user task normally flips in-process; protected folders
                // only expose SetEnabled to an administrator. Escalate once
                // and keep both failures in the message if that also fails.
                elev_bridge::run_elevated("startup_toggle", startup_toggle_args(&plan, enabled))
                    .await
                    .map_err(|e| {
                        ErrorResponse::from(anyhow::anyhow!(
                            "{local_err}; elevated retry failed: {e}"
                        ))
                    })?;
            }
        }
    }

    invalidate_startup_cache();
    Ok(())
}

#[tauri::command]
pub async fn get_update_status() -> Result<UpdateStatus, ErrorResponse> {
    run_blocking(hw_get_update_status)
        .await
        .map_err(ErrorResponse::from)
}

/// Trigger a driver scan (pnputil /scan-devices).
///
/// `pnputil` requires administrator rights, so this runs through the
/// elevated bridge (autonomous service → scheduled task → UAC last resort)
/// exactly like `install_driver`. Previously it invoked the scan directly in
/// the app process, which failed as a normal user (access denied) and
/// surfaced the raw error in the UI.
#[tauri::command]
pub async fn trigger_driver_scan() -> Result<String, ErrorResponse> {
    let raw = elev_bridge::run_elevated("trigger_driver_scan", serde_json::json!({})).await?;
    Ok(raw.as_str().unwrap_or("scan triggered").to_string())
}

// ── Hardware Discovery (Phase 10) ────────────────────────────────────────────

#[tauri::command]
pub async fn get_hardware_profile() -> Option<HardwareProfile> {
    // A-L06: Log when profile is None so missing hardware discovery is visible.
    let profile = global_profile();
    if profile.is_none() {
        log::warn!(
            "get_hardware_profile: hardware profile not available (discovery not initialized)"
        );
    }
    profile
}

#[tauri::command]
pub async fn run_hardware_discovery() -> Result<HardwareProfile, ErrorResponse> {
    // No UAC: discovery runs at startup (auto-discovery when no cached
    // profile exists) and must never pop a consent prompt.
    let raw =
        elev_bridge::run_elevated_no_prompt("run_hardware_discovery", serde_json::Value::Null)
            .await?;
    let profile: HardwareProfile = serde_json::from_value(raw)
        .map_err(|e| ErrorResponse::from(anyhow::anyhow!("Unexpected profile result: {e}")))?;
    crate::hw::discovery::persist_profile_for_user(&profile);
    Ok(profile)
}

/// Install a specific driver by name.  The bundled .inf must exist in resources.
/// Runs through the elevated scheduled task (no UAC prompt during install).
#[tauri::command]
pub async fn install_driver(driver_name: String) -> Result<String, ErrorResponse> {
    let raw = elev_bridge::run_elevated(
        "install_driver",
        serde_json::json!({ "driver_name": driver_name }),
    )
    .await?;
    Ok(raw.as_str().unwrap_or("installed").to_string())
}

/// Read raw ECRAM bytes for debugging.
/// Returns a hex dump string (one line per 16 bytes) of the EC's known data ranges.
/// Use this to identify which byte offset corresponds to charger wattage:
/// plug/unplug the charger and call this command to see which bytes change.
#[tauri::command]
pub async fn debug_ecram_dump() -> Result<String, ErrorResponse> {
    crate::hw::ecram::debug_ecram_hex().map_err(ErrorResponse::from)
}

// ── Batched hardware state (S4-002) ──────────────────────────────────────────

/// Consolidated snapshot of all polled hardware properties returned in a single
/// IPC call. Each field is `Option<T>` so partial failures don't block the whole batch.
#[derive(Debug, Clone, serde::Serialize)]
pub struct HardwareState {
    pub battery: Option<BatteryInfo>,
    pub display: Option<DisplayInfo>,
    pub fan: Option<FanInfo>,
    pub touchpad: Option<TouchpadInfo>,
    pub system_info: Option<SystemInfo>,
    pub performance_mode: Option<PerformanceMode>,
    pub charging_threshold: Option<u8>,
    pub audio: Option<AudioVolumeResult>,
}

/// Poll all hardware state at once with parallel queries via rayon.
///
/// `rayon::join` runs closures in parallel using the global rayon thread pool.
/// Since WMI connections are thread-local (see `wmi_cache`), each closure
/// lazily creates its own WMI connection on the first query, making shared
/// rayon threads safe for concurrent WMI access.
///
/// Each subsystem query is wrapped in `ok()` so a transient WMI/pipe failure
/// on one sensor doesn't prevent the rest from returning.
#[tauri::command]
pub async fn get_hardware_state_batch() -> Result<HardwareState, ErrorResponse> {
    run_blocking(|| {
        // Wave 1: battery, display, fan, touchpad in parallel
        let ((battery, display), (fan, touchpad)) = rayon::join(
            || rayon::join(|| hw_get_battery().ok(), || hw_get_display().ok()),
            || rayon::join(|| hw_get_fan().ok(), || hw_get_touchpad().ok()),
        );

        // Wave 2: system_info, performance_mode, charging_threshold, audio in parallel
        let ((system_info, performance_mode), (charging_threshold, audio)) = rayon::join(
            || rayon::join(|| hw_get_sysinfo().ok(), || hw_get_perf().ok()),
            || rayon::join(|| hw_get_charge().ok(), || hw_get_audio().ok()),
        );

        Ok(HardwareState {
            battery,
            display,
            fan,
            touchpad,
            system_info,
            performance_mode,
            charging_threshold,
            audio,
        })
    })
    .await
    .map_err(ErrorResponse::from)
}

// ── Eye Protection ──────────────────────────────────────────────────────────

#[tauri::command]
pub async fn get_eye_protection(
) -> Result<crate::hw::eye_protection::EyeProtectionStatus, ErrorResponse> {
    run_blocking(crate::hw::eye_protection::get_eye_protection)
        .await
        .map_err(ErrorResponse::from)
}

#[tauri::command]
pub async fn set_eye_protection(enabled: bool, intensity: Option<u8>) -> Result<(), ErrorResponse> {
    elev_bridge::run_elevated(
        "set_eye_protection",
        serde_json::json!({ "enabled": enabled, "intensity": intensity }),
    )
    .await?;
    crate::hw::eye_protection::persist_eye_protection_for_user(enabled, intensity)
        .map_err(ErrorResponse::from)?;
    Ok(())
}

// ── OS Turbo ─────────────────────────────────────────────────────────────────

#[tauri::command]
pub async fn get_os_turbo() -> Result<crate::hw::os_turbo::OsTurboStatus, ErrorResponse> {
    run_blocking(crate::hw::os_turbo::get_os_turbo)
        .await
        .map_err(ErrorResponse::from)
}

#[tauri::command]
pub async fn set_os_turbo(
    enabled: bool,
) -> Result<crate::hw::os_turbo::OsTurboStatus, ErrorResponse> {
    let raw = elev_bridge::run_elevated_bridge_only(
        "set_os_turbo",
        serde_json::json!({ "enabled": enabled }),
    )
    .await?;
    let result: crate::hw::os_turbo::OsTurboStatus =
        serde_json::from_value(raw).map_err(|e| format!("Unexpected elevated result: {e}"))?;
    // S39-003: the enable path is authoritative and measured. Transfer it into
    // the worker's measured slot so the periodic worker and reads agree, then
    // ensure the worker is running (disabled-state no-op on disable). On
    // disable, cancel the worker: the loop observes the stop flag at its next
    // tick and a running sweep finishes its bounded work first , no overlap,
    // no leaked tasks.
    crate::hw::os_turbo::note_user_action(&result);
    if enabled {
        crate::hw::os_turbo::start_worker();
    } else {
        crate::hw::os_turbo::stop_worker();
    }
    Ok(result)
}

// ── System Optimization (S53 , debloat/telemetry, all HKLM → elevated) ──────

/// List all System Optimization tweaks and their applied state.
#[tauri::command]
pub async fn get_sys_opt_status() -> Result<Vec<crate::hw::sys_opt::SysOptStatus>, ErrorResponse> {
    // HKLM reads are allowed unprivileged.
    run_blocking(crate::hw::sys_opt::get_status)
        .await
        .map_err(ErrorResponse::from)
}

/// Apply/restore one System Optimization tweak (goes through the elevated
/// bridge , every tweak writes HKLM policies, services or scheduled tasks).
#[tauri::command]
pub async fn set_sys_opt_tweak(id: String, enabled: bool) -> Result<(), ErrorResponse> {
    elev_bridge::run_elevated(
        "set_sys_opt_tweak",
        serde_json::json!({ "id": id, "enabled": enabled }),
    )
    .await
    .map_err(ErrorResponse::from)?;
    Ok(())
}

// ── Crash Recovery ───────────────────────────────────────────────────────────

#[tauri::command]
pub async fn get_crash_recovery_status(
) -> Result<crate::hw::crash_recovery::CrashRecoveryStatus, ErrorResponse> {
    run_blocking(crate::hw::crash_recovery::init_crash_recovery)
        .await
        .map_err(ErrorResponse::from)
}

#[tauri::command]
pub async fn get_last_watchdog_event() -> Result<Option<serde_json::Value>, ErrorResponse> {
    Ok(crate::hw::crash_recovery::last_watchdog_event())
}

#[tauri::command]
pub async fn mark_clean_exit() -> Result<(), ErrorResponse> {
    run_blocking(|| {
        crate::hw::crash_recovery::mark_clean_exit();
        Ok::<(), crate::hw::errors::HardwareError>(())
    })
    .await
    .map_err(ErrorResponse::from)
}

// ── Driver Details ───────────────────────────────────────────────────────────

/// Get detailed driver information via Win32_PnPSignedDriver WMI class.
#[tauri::command]
pub async fn get_drivers_detail() -> Result<Vec<crate::hw::update::DriverDetail>, ErrorResponse> {
    run_blocking(crate::hw::update::get_drivers_detail)
        .await
        .map_err(ErrorResponse::from)
}

/// Read Intel ME telemetry without elevation or HECI access.
#[tauri::command]
pub async fn get_me_health() -> Result<crate::hw::me_health::MeHealth, ErrorResponse> {
    run_blocking(|| Ok(crate::hw::me_health::read()))
        .await
        .map_err(ErrorResponse::from)
}

/// Read BIOS, processor identifier, and active microcode registry metadata.
#[tauri::command]
pub async fn get_bios_info() -> Result<crate::hw::bios_info::BiosInfo, ErrorResponse> {
    run_blocking(|| Ok(crate::hw::bios_info::read()))
        .await
        .map_err(ErrorResponse::from)
}

// ── Security Scan ────────────────────────────────────────────────────────────

/// Run a quick security scan via Windows Defender.
#[tauri::command]
pub async fn quick_security_scan(
) -> Result<crate::hw::security_scan::SecurityScanResult, ErrorResponse> {
    run_blocking(crate::hw::security_scan::quick_scan)
        .await
        .map_err(ErrorResponse::from)
}

/// Run a full system security scan.
#[tauri::command]
pub async fn full_security_scan(
) -> Result<crate::hw::security_scan::SecurityScanResult, ErrorResponse> {
    run_blocking(crate::hw::security_scan::full_scan)
        .await
        .map_err(ErrorResponse::from)
}

/// Run a custom security scan on a specific path.
#[tauri::command]
pub async fn custom_security_scan(
    path: String,
) -> Result<crate::hw::security_scan::SecurityScanResult, ErrorResponse> {
    run_blocking(move || crate::hw::security_scan::custom_scan(&path))
        .await
        .map_err(ErrorResponse::from)
}

/// Update Windows Defender signatures.
#[tauri::command]
pub async fn update_defender_signatures(
) -> Result<crate::hw::security_scan::SecurityScanResult, ErrorResponse> {
    run_blocking(crate::hw::security_scan::update_signatures)
        .await
        .map_err(ErrorResponse::from)
}

/// Get Windows Defender status.
#[tauri::command]
pub async fn get_defender_status() -> Result<crate::hw::security_scan::DefenderStatus, ErrorResponse>
{
    run_blocking(crate::hw::security_scan::get_defender_status)
        .await
        .map_err(ErrorResponse::from)
}

/// Get threat detection history.
///
/// Runs a PowerShell child process (Defender cmdlets), which is slower than a
/// WMI query , give it a wider budget than the 15 s default so a busy Defender
/// does not turn into a spurious error in the UI.
#[tauri::command]
pub async fn get_threat_history() -> Result<crate::hw::security_scan::ThreatHistory, ErrorResponse>
{
    crate::util::blocking::run_blocking_timeout(
        std::time::Duration::from_secs(45),
        crate::hw::security_scan::get_threat_history,
    )
    .await
    .map_err(ErrorResponse::from)
}

/// Open Windows Security app (Windows Defender).
#[tauri::command]
pub async fn open_windows_security() -> Result<(), ErrorResponse> {
    run_blocking(|| {
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            std::process::Command::new("powershell")
                .args(["-NoProfile", "-Command", "Start-Process 'windowsdefender:'"])
                .creation_flags(CREATE_NO_WINDOW)
                .status()
                .map_err(|e| {
                    HardwareError::Other(format!("Failed to open Windows Security: {e}"))
                })?;
        }
        #[cfg(not(windows))]
        {
            return Err(HardwareError::Other(
                "Windows Security is only available on Windows".to_string(),
            ));
        }
        Ok(())
    })
    .await
    .map_err(ErrorResponse::from)
}

// ── Phone Link ────────────────────────────────────────────────────────────────

/// Get Phone Link status.
#[tauri::command]
pub async fn get_phone_link_status() -> Result<crate::hw::phone_link::PhoneLinkStatus, ErrorResponse>
{
    run_blocking(|| Ok(crate::hw::phone_link::get_phone_link_status()))
        .await
        .map_err(ErrorResponse::from)
}

/// Launch Phone Link app.
#[tauri::command]
pub async fn launch_phone_link() -> Result<(), ErrorResponse> {
    run_blocking(crate::hw::phone_link::launch_phone_link)
        .await
        .map_err(ErrorResponse::from)
}

/// Launch a specific Phone Link feature.
#[tauri::command]
pub async fn launch_phone_link_feature(feature: String) -> Result<(), ErrorResponse> {
    run_blocking(move || crate::hw::phone_link::launch_phone_link_feature(&feature))
        .await
        .map_err(ErrorResponse::from)
}

/// Open Phone Link settings in Windows Settings.
#[tauri::command]
pub async fn open_phone_link_settings() -> Result<(), ErrorResponse> {
    run_blocking(crate::hw::phone_link::open_phone_link_settings)
        .await
        .map_err(ErrorResponse::from)
}

// ── Color Calibration ─────────────────────────────────────────────────────────

/// Get color profile information for all displays.
#[tauri::command]
pub async fn get_color_status(
) -> Result<crate::hw::color_calibration::ColorCalibrationStatus, ErrorResponse> {
    run_blocking(crate::hw::color_calibration::get_color_status)
        .await
        .map_err(ErrorResponse::from)
}

/// Load an ICC profile for a display.
#[tauri::command]
pub async fn load_icc_profile(display: String, profile_path: String) -> Result<(), ErrorResponse> {
    run_blocking(move || crate::hw::color_calibration::load_icc_profile(&display, &profile_path))
        .await
        .map_err(ErrorResponse::from)
}

/// Unload ICC profile (revert to sRGB).
#[tauri::command]
pub async fn unload_icc_profile(display: String) -> Result<(), ErrorResponse> {
    run_blocking(move || crate::hw::color_calibration::unload_icc_profile(&display))
        .await
        .map_err(ErrorResponse::from)
}

/// Open Windows Color Management settings.
#[tauri::command]
pub async fn open_color_management_settings() -> Result<(), ErrorResponse> {
    run_blocking(crate::hw::color_calibration::open_color_management_settings)
        .await
        .map_err(ErrorResponse::from)
}

/// Launch Windows Display Color Calibration wizard.
#[tauri::command]
pub async fn launch_color_calibration_wizard() -> Result<(), ErrorResponse> {
    run_blocking(crate::hw::color_calibration::launch_color_calibration_wizard)
        .await
        .map_err(ErrorResponse::from)
}

// ── ICC catalogue (curated profiles) ────────────────────────────────────────

/// Download a catalogue profile into the staging directory, validating the ICC
/// header and the pinned sha256/size. Nothing is applied here.
#[tauri::command]
pub async fn download_color_profile(
    entry_id: String,
) -> Result<crate::hw::icc_catalog::DownloadResult, ErrorResponse> {
    crate::hw::icc_catalog::download_entry(&entry_id)
        .await
        .map_err(ErrorResponse::from)
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct AppliedColorProfile {
    pub entry_id: String,
    pub installed_path: String,
    pub sha256: String,
    pub bytes: u64,
    /// `local` , the file was already in the system directory;
    /// `installed` , copied there by the elevated helper just now.
    pub source: String,
}

/// Install (when needed) and apply a catalogue profile to one display.
///
/// Downloads are copied into the system colour directory by the authenticated
/// bridge service (`install_icc_profile`) , never through a UAC prompt , and
/// then applied by the unprivileged process via
/// `AssociateColorProfileWithDeviceW` (`hw::color_calibration::load_icc_profile`).
#[tauri::command]
pub async fn apply_color_profile(
    display: String,
    entry_id: String,
) -> Result<AppliedColorProfile, ErrorResponse> {
    use crate::hw::icc_catalog::{self, IccKind};

    let entry = icc_catalog::find_entry(&entry_id).map_err(ErrorResponse::from)?;
    let (path, sha256, bytes, source) = match entry.kind {
        IccKind::Local => {
            let path = icc_catalog::system_profiles_dir().join(entry.file_name());
            let info = icc_catalog::validate_local_profile(&path).map_err(ErrorResponse::from)?;
            (path, info.sha256, info.bytes, "local".to_string())
        }
        IccKind::Download => {
            // Already installed by a previous session? Re-use it when the bytes
            // still match the pin , no pointless re-download.
            let installed_path = icc_catalog::system_profiles_dir().join(entry.file_name());
            if icc_catalog::installed_profile_matches(entry, &icc_catalog::system_profiles_dir()) {
                let info = icc_catalog::validate_local_profile(&installed_path)
                    .map_err(ErrorResponse::from)?;
                (installed_path, info.sha256, info.bytes, "local".to_string())
            } else {
                let value = elev_bridge::run_elevated_bridge_only(
                    "install_icc_profile",
                    serde_json::json!({ "file_name": entry.file_name() }),
                )
                .await
                .map_err(|e| {
                    if e.to_string().contains("Unknown elevated command") {
                        // The bridge is a separate SYSTEM binary installed with
                        // the app; a dev/older build will not know this command.
                        ErrorResponse::from(
                            "the installed MiControl Bridge predates this build and does not \
                             know install_icc_profile , update MiControl so the bridge matches \
                             the app"
                                .to_string(),
                        )
                    } else {
                        ErrorResponse::from(format!(
                            "installing a profile needs the MiControl Bridge service, and no UAC \
                             prompt is used: {e}"
                        ))
                    }
                })?;
                let result: icc_catalog::InstallResult = serde_json::from_value(value)
                    .map_err(|e| ErrorResponse::from(format!("unexpected install result: {e}")))?;
                if let Some(expected) = entry.sha256.as_deref() {
                    if !result.sha256.eq_ignore_ascii_case(expected) {
                        return Err(ErrorResponse::from(format!(
                            "installed profile does not match the catalogue hash ({} != {expected})",
                            result.sha256
                        )));
                    }
                }
                (
                    std::path::PathBuf::from(&result.installed_path),
                    result.sha256,
                    result.bytes,
                    "installed".to_string(),
                )
            }
        }
    };

    let profile_path = path.display().to_string();
    let display_for_load = display;
    run_blocking(move || {
        crate::hw::color_calibration::load_icc_profile(&display_for_load, &profile_path)
    })
    .await
    .map_err(ErrorResponse::from)?;

    Ok(AppliedColorProfile {
        entry_id,
        installed_path: path.display().to_string(),
        sha256,
        bytes,
        source,
    })
}

/// Open a real panel-research search in the default browser.
///
/// `kind` is `notebookcheck` or `panelook`; the URL is built backend-side from a
/// fixed template (the query is validated, never interpolated into a shell).
#[tauri::command]
pub async fn open_color_profile_search(kind: String, query: String) -> Result<(), ErrorResponse> {
    run_blocking(move || crate::hw::icc_catalog::open_profile_search(&kind, &query))
        .await
        .map_err(ErrorResponse::from)
}

// ── AI Noise Cancellation ────────────────────────────────────────────────────

#[tauri::command]
pub async fn get_audio_effects(
) -> Result<crate::hw::audio_effects::AudioEffectsStatus, ErrorResponse> {
    run_blocking(crate::hw::audio_effects::get_audio_effects)
        .await
        .map_err(ErrorResponse::from)
}

// These three write a per-user preference under HKEY_CURRENT_USER. They must
// NOT go through `elev_bridge::run_elevated`: its service runs as LocalSystem,
// so an `HKCU` write lands in `HKU\S-1-5-18` while `get_audio_effects` reads the
// signed-in user's hive , the toggle appeared to do nothing (always "off").
#[tauri::command]
pub async fn set_mic_noise_canceling(enabled: bool) -> Result<(), ErrorResponse> {
    run_blocking(move || crate::hw::audio_effects::set_mic_noise_canceling(enabled))
        .await
        .map_err(ErrorResponse::from)
}

#[tauri::command]
pub async fn set_speaker_noise_canceling(enabled: bool) -> Result<(), ErrorResponse> {
    run_blocking(move || crate::hw::audio_effects::set_speaker_noise_canceling(enabled))
        .await
        .map_err(ErrorResponse::from)
}

#[tauri::command]
pub async fn set_voice_focus(enabled: bool) -> Result<(), ErrorResponse> {
    run_blocking(move || crate::hw::audio_effects::set_voice_focus(enabled))
        .await
        .map_err(ErrorResponse::from)
}

// ── System Cleanup ───────────────────────────────────────────────────────────

/// Budget for the unprivileged half of a cleanup.
///
/// Deleting ~1.5 GB across 8k+ files legitimately exceeds the 15 s hardware
/// query budget used elsewhere. The job is idempotent, so a timeout only means
/// the UI stops waiting , never that the deletion is undone.
const CLEANUP_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(180);

#[tauri::command]
pub async fn scan_junk_files() -> Result<Vec<crate::hw::cleanup::CleanupItem>, ErrorResponse> {
    run_blocking(crate::hw::cleanup::scan_junk_files)
        .await
        .map_err(ErrorResponse::from)
}

/// Clean the selected categories, each in the process context that matches it.
///
/// Audit F2.1: the previous implementation dispatched **every** category to
/// `run_elevated`, which normally lands on the LocalSystem bridge. There
/// `%TEMP%` is `C:\Windows\Temp` and `%LOCALAPPDATA%` is the system profile's,
/// so the button freed ~91 MB of Windows logs and none of the 1.5 GB the scan
/// had just shown. Now:
///
/// * user-owned categories (temp, browser caches, thumbnails, Recycle Bin) run
///   **in this process**, as the interactive user, unprivileged;
/// * the two machine-wide categories run **elevated**, by absolute path.
///
/// A failure on the elevated half is reported as a per-category error result
/// instead of aborting the whole call: the user half may already have freed
/// gigabytes and must not be thrown away.
#[tauri::command]
pub async fn clean_junk_files(
    categories: Vec<crate::hw::cleanup::CleanupCategory>,
) -> Result<Vec<crate::hw::cleanup::CleanupResult>, ErrorResponse> {
    use crate::hw::cleanup::{partition_context, CleanupResult};

    let (user_categories, system_categories) = partition_context(categories);

    let mut results: Vec<CleanupResult> = Vec::new();

    if !user_categories.is_empty() {
        let cleaned = crate::util::blocking::run_blocking_timeout(CLEANUP_TIMEOUT, move || {
            crate::hw::cleanup::clean_user_junk(user_categories)
        })
        .await
        .map_err(ErrorResponse::from)?;
        results.extend(cleaned);
    }

    if !system_categories.is_empty() {
        let requested = system_categories.clone();
        let reply = elev_bridge::run_elevated(
            "clean_system_junk",
            serde_json::json!({ "categories": system_categories }),
        )
        .await;

        match reply.map(serde_json::from_value::<Vec<CleanupResult>>) {
            Ok(Ok(cleaned)) => results.extend(cleaned),
            // A contract change must never look like "nothing to clean".
            Ok(Err(e)) => results.extend(requested.into_iter().map(|category| {
                CleanupResult::failure(
                    category,
                    format!("elevated cleanup returned an unexpected payload: {e}"),
                )
            })),
            Err(e) => results.extend(requested.into_iter().map(|category| {
                CleanupResult::failure(category, format!("elevated cleanup unavailable: {e}"))
            })),
        }
    }

    Ok(results)
}

// ── Error Logging ────────────────────────────────────────────────────────────

/// Get the error logging configuration.
#[tauri::command]
pub async fn get_error_log_config() -> Result<crate::util::error_log::ErrorLogConfig, ErrorResponse>
{
    Ok(crate::util::error_log::get_config())
}

/// Enable or disable error logging.
#[tauri::command]
pub async fn set_error_logging_enabled(enabled: bool) -> Result<(), ErrorResponse> {
    crate::util::error_log::set_enabled(enabled);
    Ok(())
}

/// Read the error log (last N lines).
#[tauri::command]
pub async fn read_error_log(max_lines: Option<usize>) -> Result<String, ErrorResponse> {
    Ok(crate::util::error_log::read_log(max_lines.unwrap_or(500)))
}

/// Clear the error log file.
#[tauri::command]
pub async fn clear_error_log() -> Result<(), ErrorResponse> {
    crate::util::error_log::clear_log();
    Ok(())
}

/// Log a frontend error to the error log file.
#[tauri::command]
pub async fn log_frontend_error(target: String, message: String) -> Result<(), ErrorResponse> {
    crate::util::error_log::log_error(&target, &message);
    Ok(())
}

// ── Self-Update via the "Ponte Elevada" bridge (S45-001) ─────────────────────

/// Install a MiControl update WITHOUT a UAC prompt by dispatching
/// `install_update` through the autonomous `MiControlBridge` service (SYSTEM).
///
/// The main process calls `elev_bridge::run_elevated` which prefers the bridge
/// pipe, then the scheduled task, and only as a last resort shows UAC. The
/// bridge launches the NSIS installer silently (`/S /UPDATE /R`), which kills
/// the current app + bridge, deploys the new files, re-creates the
/// `MiControlBridge` service (POSTINSTALL hook) and relaunches MiControl for
/// the logged-on user.
///
/// `installer_path` is the absolute path to `MiControl_<version>-setup.exe`
/// (or the updater-downloaded artifact). Returns the bridge's status object.
#[tauri::command]
pub async fn install_update(installer_path: String) -> Result<serde_json::Value, ErrorResponse> {
    // S50 SECURITY: only a genuine MiControl installer may be relayed to the
    // SYSTEM bridge. Accepting an arbitrary .exe would let a malicious user
    // gain privileged execution. The name must match the release pattern
    // `MiControl_<version>[-<channel>]_x64-setup.exe` (case-insensitive).
    let p = std::path::PathBuf::from(&installer_path);
    if !p.is_file() {
        return Err(ErrorResponse::from(anyhow::anyhow!(
            "Installer not found: {installer_path}"
        )));
    }
    let name = p.file_name().and_then(|n| n.to_str()).unwrap_or_default();
    if !crate::elevated::is_micontrol_installer_name(name)
        && !crate::elevated::is_micontrol_payload_name(name)
    {
        return Err(ErrorResponse::from(anyhow::anyhow!(
            "Not a MiControl installer (expected MiControl_<version>_x64-setup.exe or MiControl_<version>_payload.zip): {installer_path}"
        )));
    }

    let result = elev_bridge::run_elevated(
        "install_update",
        serde_json::json!({ "installer": installer_path }),
    )
    .await?;
    Ok(result)
}

/// S57 (extended for the DECOUPLED INSTALLER): locate the artifact most
/// recently downloaded by the Tauri updater plugin, so the UI can hand it to
/// the bridge (`install_update`) instead of letting the plugin run it
/// unelevated (the "Access is denied" perMachine update bug).
///
/// The plugin writes to `%TEMP%\<app>-<version>-updater-<random>\` and the
/// downloaded file name is the last URL segment , either the legacy NSIS
/// setup (`<app>-<version>-installer.exe`) or the decoupled payload
/// (`MiControl_<version>_payload.zip`). That name does NOT always match the
/// S50 release-pattern gate, so we COPY the signature-verified file to
/// `%LOCALAPPDATA%\MiControl\` under a canonical name and return that path.
/// The bytes themselves were already minisign-verified by the plugin during
/// download; the copy only gives the file a name that satisfies the
/// anti-arbitrary-executable gate at every layer.
#[tauri::command]
pub async fn find_latest_downloaded_installer() -> Result<Option<String>, ErrorResponse> {
    // S69: FIXED pool (no tokio blocking-pool churn → no handle leak).
    let result = crate::util::fixed_pool::run_blocking_timeout(
        std::time::Duration::from_secs(30),
        || -> Option<String> {
            let temp = std::env::var_os("TEMP")?;
            let app_name = "MiControl";
            let mut best: Option<(std::time::SystemTime, String, std::path::PathBuf)> = None;

            let entries = std::fs::read_dir(&temp).ok()?;
            for entry in entries.flatten() {
                let dir_name = entry.file_name();
                let dir_name = dir_name.to_string_lossy();
                // Match "<App>-<version>-updater-*" (plugin tempdir prefix).
                if !dir_name.starts_with(&format!("{app_name}-")) || !dir_name.contains("-updater-")
                {
                    continue;
                }
                let Ok(files) = std::fs::read_dir(entry.path()) else {
                    continue;
                };
                for file in files.flatten() {
                    let path = file.path();
                    let ext = path
                        .extension()
                        .and_then(|e| e.to_str())
                        .map(|e| e.to_ascii_lowercase());
                    if !matches!(ext.as_deref(), Some("exe") | Some("zip")) {
                        continue;
                    }
                    let name = path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or_default();
                    let lower = name.to_ascii_lowercase();
                    let version = if lower.ends_with("-installer.exe") {
                        name.strip_prefix(&format!("{app_name}-"))
                            .and_then(|rest| rest.strip_suffix("-installer.exe"))
                    } else if lower.ends_with("_payload.zip") {
                        name.strip_prefix("MiControl_")
                            .and_then(|rest| rest.strip_suffix("_payload.zip"))
                    } else {
                        None
                    };
                    let Some(version) = version else { continue };
                    if version.is_empty() || version.contains(['\\', '/']) {
                        continue;
                    }
                    let Ok(meta) = file.metadata() else { continue };
                    let Ok(modified) = meta.modified() else {
                        continue;
                    };
                    if best.as_ref().is_none_or(|(t, _, _)| {
                        modified > *t
                            || (modified == *t && version.len() > best.as_ref().unwrap().1.len())
                    }) {
                        best = Some((modified, version.to_string(), path));
                    }
                }
            }

            let (_, version, source) = best?;
            let is_zip = source
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.eq_ignore_ascii_case("zip"))
                .unwrap_or(false);

            // Canonical release-artifact names so the S50 gate passes at both the
            // Tauri command and the SYSTEM bridge.
            let canonical = if is_zip {
                format!("MiControl_{version}_payload.zip")
            } else {
                format!("MiControl_{version}_x64-setup.exe")
            };
            let local_app = std::env::var_os("LOCALAPPDATA")?;
            let dest_dir = std::path::PathBuf::from(local_app).join("MiControl");
            std::fs::create_dir_all(&dest_dir).ok()?;
            let dest = dest_dir.join(&canonical);
            // Remove stale copies of previous versions so only the newest remains.
            if let Ok(old) = std::fs::read_dir(&dest_dir) {
                for entry in old.flatten() {
                    let n = entry.file_name();
                    let n = n.to_string_lossy().to_ascii_lowercase();
                    let stale = (n.starts_with("micontrol_") && n.ends_with("_x64-setup.exe"))
                        || (n.starts_with("micontrol_") && n.ends_with("_payload.zip"));
                    if stale && entry.path() != dest {
                        let _ = std::fs::remove_file(entry.path());
                    }
                }
            }
            std::fs::copy(&source, &dest).ok()?;
            Some(dest.to_string_lossy().into_owned())
        },
    )
    .await
    .map_err(|e| ErrorResponse::from(anyhow::anyhow!("installer scan failed: {e}")))?;

    Ok(result)
}

// ── Auto-update config (S45-002) ─────────────────────────────────────────────

/// Read the persisted auto-update config (master switch + hidden beta feed).
#[tauri::command]
pub fn get_auto_update_config() -> Result<crate::util::auto_update::AutoUpdateConfig, ErrorResponse>
{
    Ok(crate::util::auto_update::config())
}

/// Persist the auto-update master switch (off by default , opt-in).
#[tauri::command]
pub fn set_auto_update_enabled(enabled: bool) -> Result<(), ErrorResponse> {
    crate::util::auto_update::set_enabled(enabled);
    Ok(())
}

/// Persist the hidden dev beta feed URL. Pass `Some("")` (or omit) to clear.
/// This is the CLI/MCP hook for "instalar a versão beta que queremos" ,
/// the value is stored in HKCU and consumed by the bridge's `auto-update`
/// mode at trigger time.
#[tauri::command]
pub fn set_auto_update_beta_feed(url: Option<String>) -> Result<(), ErrorResponse> {
    crate::util::auto_update::set_beta_feed_url(url.as_deref());
    Ok(())
}

/// Download the update installer and dispatch it via the bridge.
///
/// * If a **beta feed URL** is configured (hidden dev option), that URL is
///   downloaded to `%TEMP%\MiControl\updates\` and installed (silent).
/// * Otherwise the caller must supply an `installer_url` explicitly.
///
/// Returns what the bridge reported for `install_update`.
#[tauri::command]
pub async fn trigger_auto_update(
    installer_url: Option<String>,
) -> Result<serde_json::Value, ErrorResponse> {
    let feed = crate::util::auto_update::beta_feed_url();
    let url = match installer_url.or(feed) {
        Some(u) if !u.trim().is_empty() => u.trim().to_string(),
        _ => {
            return Err(ErrorResponse::from(anyhow::anyhow!(
                "No update URL configured , set the beta feed first (dev option) or pass installer_url."
            )));
        }
    };

    let temp_dir = std::env::temp_dir().join("MiControl").join("updates");
    std::fs::create_dir_all(&temp_dir)
        .map_err(|e| ErrorResponse::from(anyhow::anyhow!("Cannot create update dir: {e}")))?;

    let filename = url
        .rsplit('/')
        .next()
        .filter(|f| !f.is_empty())
        .unwrap_or("MiControl_update-setup.exe");
    // S50: the downloaded artifact must be a genuine MiControl installer name,
    // otherwise the SYSTEM bridge will refuse it (and we fail fast with a
    // clear message instead of a cryptic bridge error).
    if !crate::elevated::is_micontrol_installer_name(filename) {
        return Err(ErrorResponse::from(anyhow::anyhow!(
            "Update URL must point to a MiControl installer (MiControl_<version>_x64-setup.exe): {filename}"
        )));
    }
    let dest = temp_dir.join(filename);

    let client = reqwest::Client::builder()
        .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) MiControl/0.2")
        .timeout(std::time::Duration::from_secs(600)) // 10 min for large installers
        .build()
        .map_err(|e| ErrorResponse::from(anyhow::anyhow!("HTTP client: {e}")))?;

    log::info!("[auto_update] Downloading {} -> {}", url, dest.display());
    let bytes = client
        .get(&url)
        .send()
        .await
        .map_err(|e| ErrorResponse::from(anyhow::anyhow!("Download failed: {e}")))?
        .error_for_status()
        .map_err(|e| ErrorResponse::from(anyhow::anyhow!("HTTP error: {e}")))?
        .bytes()
        .await
        .map_err(|e| ErrorResponse::from(anyhow::anyhow!("Read bytes: {e}")))?;

    if !filename.to_lowercase().ends_with(".exe") {
        // Enforce .exe , the bridge refuses anything else.
        return Err(ErrorResponse::from(anyhow::anyhow!(
            "Downloaded file is not an .exe installer: {filename}"
        )));
    }

    std::fs::write(&dest, &bytes)
        .map_err(|e| ErrorResponse::from(anyhow::anyhow!("Cannot write update: {e}")))?;
    log::info!(
        "[auto_update] Downloaded {} ({} bytes)",
        dest.display(),
        bytes.len()
    );

    let installer = dest.to_string_lossy().to_string();
    let result = elev_bridge::run_elevated(
        "install_update",
        serde_json::json!({ "installer": installer }),
    )
    .await?;
    Ok(result)
}
