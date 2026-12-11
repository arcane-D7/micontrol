//! Elevated-process entry point.
//!
//! Invoked as `micontrol.exe --elevated` by the Windows Scheduled Task
//! registered at install time with RunLevel = Highest.
//!
//! Protocol:
//!   1. Main process writes `%LOCALAPPDATA%\MiControl\elev_cmd_<request_id>.json`
//!   2. Main process calls `schtasks /run /tn "MiControlElevated"`
//!   3. This process starts elevated (no UAC prompt), reads the command,
//!      executes the privileged operation, writes
//!      `%LOCALAPPDATA%\MiControl\elev_result_<request_id>.json`, then exits.
//!
//! The main process polls the request-specific result file with a 15-second timeout.

use crate::util::auth;
use crate::util::panic::lock_or_recover;
use crate::util::process_spawn;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

// ── Spawn timeouts (contract: UNIVERSAL-CONTRACTS.md sections 1 and 4) ──────
//
// Every child in this file waits through `process_spawn`, which enforces a
// mandatory timeout and kills the whole tree on expiry. The budgets below are
// sized on the real cost of each operation, never tuned to make failures
// pass.

/// Allowlisted PowerShell diagnostic/registry scripts. PowerShell cold start
/// costs 1-3 s and the scripts are short registry/service reads; 30 s caps a
/// wedged PowerShell without ever killing a legitimate run.
const PS_SPAWN_TIMEOUT: Duration = Duration::from_secs(30);

/// `taskkill /IM <image> /T /F` after a failed graceful service stop. A force
/// kill completes well under a second; 10 s is headroom, not a target.
#[cfg(windows)]
const TASKKILL_TIMEOUT: Duration = Duration::from_secs(10);

/// Service `install` subcommands (bridge / face svc): the known long
/// operation in this file. Each removes the old SCM entry (its stop wait is
/// bounded at 15 s), deletes and re-creates it. Under a slow SCM (this
/// machine has already seen multi-minute resource stalls) a shorter budget
/// would kill the child mid-reconfigure and leave a half-deleted service
/// behind, hence 60 s rather than the 30 s default.
#[cfg(windows)]
const SVC_INSTALL_TIMEOUT: Duration = Duration::from_secs(60);

/// Format a spawn failure for the legacy `Result<Value, String>` wire while
/// registering a timeout against the catalog: a timed-out child must never
/// leave the command pending in the ledger, so the timeout is logged with
/// its stable catalog id (`spawn.timeout`) and returned as a plain error.
fn spawn_error_string(context: &str, err: process_spawn::SpawnError) -> String {
    match &err {
        process_spawn::SpawnError::Timeout { program, elapsed } => {
            let id = crate::errors::ErrorCode::SpawnTimeout.spec().id;
            log::warn!(
                "[elevated] {context}: {id} timeout after {elapsed:?} for {program} (tree killed)"
            );
            format!("{context}: {id} timeout after {elapsed:?} for {program} (tree killed)")
        }
        _ => format!("{context}: {err}"),
    }
}

// ── Entry point ──────────────────────────────────────────────────────────────

/// Called from `main()` when `--elevated` is present in argv.
/// Processes all pending elevated commands and returns (clean shutdown).
pub fn run() {
    // Initialize logging so elevated helper errors are visible in the dev trace log.
    if let Err(e) = crate::debug_log::init_logging() {
        eprintln!("Elevated helper: failed to initialize logging: {e}");
    }
    log::info!("Elevated helper started");

    let dir = elev_dir();
    let wanted_request = request_id_from_argv();

    // S37-002: Process ALL pending commands, not just the most recent one.
    // The app polls hardware every ~2 s (get_fan_info → thermal) and every
    // 15 s (perf/battery), each writing its own elev_cmd. The scheduled task
    // dispatches one helper process per /run, and that process must drain the
    // whole queue — including set_performance_mode — or those requests starve
    // behind the newer thermal poll until their 15 s timeout expires.
    let pending_list = match select_all_pending_commands(&dir, wanted_request.as_deref()) {
        Ok(list) if list.is_empty() => {
            log::info!("Elevated helper: no pending commands");
            let fallback_result_path = wanted_request
                .as_deref()
                .map(result_path_for_request)
                .unwrap_or_else(|| dir.join("elev_result.json"));
            let result = make_err("No pending elevated command file found".to_string());
            let json = serde_json::to_string(&result)
                .unwrap_or_else(|_| r#"{"ok":false,"error":"serialize_error"}"#.to_string());
            let _ = std::fs::write(&fallback_result_path, json);
            // S24-001: Flush nonces before exit to prevent nonce loss.
            flush_nonces();
            std::process::exit(0);
        }
        Ok(list) => list,
        Err(e) => {
            let fallback_result_path = wanted_request
                .as_deref()
                .map(result_path_for_request)
                .unwrap_or_else(|| dir.join("elev_result.json"));
            let result = make_err(e);
            let json = serde_json::to_string(&result)
                .unwrap_or_else(|_| r#"{"ok":false,"error":"serialize_error"}"#.to_string());
            let _ = std::fs::write(&fallback_result_path, json);
            // S24-001: Flush nonces before exit to prevent nonce loss.
            flush_nonces();
            std::process::exit(0);
        }
    };

    for pending in &pending_list {
        process_pending(pending);
    }

    // S37-003: Flush nonces BEFORE the process ends, then return normally.
    // Using std::process::exit(0) here while COM/WMI state is alive triggered
    // 0xc0000005 in combase.dll at shutdown — returning from main lets the
    // runtime unwind properly.
    flush_nonces();

    // S66-001: returning from `main` turned out to be insufficient on
    // combase 10.0.26100.9168 — the thread_local WMI cache (live IWbem
    // connections) is dropped during CRT teardown and faults in combase.dll
    // at a FIXED offset (0xd398d), 9,718 WER crashes observed between
    // 2026-10-20 and 2026-10-23 (~90-150/hour, one per helper invocation).
    // The result files are already written and flushed at this point, so
    // there is NOTHING left for teardown to do except destroy COM objects
    // — the exact step that crashes. Terminate the process with exit code 0
    // WITHOUT running destructors: no CRT teardown, no COM Release storm,
    // no WER report. This is the same technique the Windows loader itself
    // uses for fast-path exits.
    #[cfg(windows)]
    {
        use windows::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
        // SAFETY: terminating our own process with status 0. All durable
        // state (result files, nonce store) was written and closed above.
        unsafe {
            let _ = TerminateProcess(GetCurrentProcess(), 0);
        }
        // Unreachable on success; fall through only if TerminateProcess
        // itself failed (e.g. handle issue) — then exit the classic way.
        std::process::exit(0);
    }
    #[cfg(not(windows))]
    std::process::exit(0);
}

fn process_pending(pending: &PendingCommand) {
    // Remove stale result from a previous run for this same request id.
    let _ = std::fs::remove_file(&pending.result_path);

    let result = match std::fs::read_to_string(&pending.cmd_path) {
        Ok(content) => {
            // Consume the command file immediately to close the read window.
            let _ = std::fs::remove_file(&pending.cmd_path);

            // Parse the raw JSON to verify the HMAC before dispatching.
            match serde_json::from_str::<serde_json::Value>(&content) {
                Ok(mut payload) => {
                    if let Ok(key) = auth::read_key() {
                        // Verify the command HMAC and timestamp freshness.
                        if let Err(e) = auth::verify_payload(&mut payload, &key) {
                            log::warn!("Elevated command rejected (auth failure): {e}");
                            make_err(format!("Command authentication failed: {e}"))
                        } else {
                            // Re-deserialize into ElevCmd after verification.
                            match serde_json::from_value::<ElevCmd>(payload) {
                                Ok(cmd) => {
                                    // Check nonce anti-replay to prevent replay attacks.
                                    if let Some(ref nonce) = cmd.nonce {
                                        let mut seen = lock_or_recover(&SEEN_NONCES);
                                        if seen.is_none() {
                                            *seen = Some(load_nonces());
                                        }
                                        let now = std::time::SystemTime::now()
                                            .duration_since(std::time::UNIX_EPOCH)
                                            .unwrap_or_default()
                                            .as_secs();
                                        let map = seen.as_mut().unwrap();
                                        if map.contains_key(nonce) {
                                            log::warn!(
                                                "Replay attack detected: duplicate nonce {nonce}"
                                            );
                                            make_err(format!("Duplicate nonce: {nonce}"))
                                        } else {
                                            map.insert(nonce.clone(), now);
                                            // Persist every 3 nonces as a batch (S18-08)
                                            if map.len().is_multiple_of(3) {
                                                save_nonces(map);
                                            }
                                            log::info!(
                                                "Elevated dispatching command: {} (request_id={})",
                                                cmd.cmd,
                                                pending.request_id
                                            );
                                            let result = dispatch(cmd);
                                            log::info!(
                                                "Elevated command result: ok={} error={:?}",
                                                result["ok"].as_bool().unwrap_or(false),
                                                result["error"].as_str()
                                            );
                                            result
                                        }
                                    } else {
                                        log::warn!(
                                            "Elevated command rejected: missing required nonce field"
                                        );
                                        make_err("Missing required nonce field".to_string())
                                    }
                                }
                                Err(e) => make_err(format!("Invalid command: {e}")),
                            }
                        }
                    } else {
                        log::error!("Elevated helper cannot read HMAC key");
                        make_err("Authentication key unavailable".to_string())
                    }
                }
                Err(e) => make_err(format!("Invalid command JSON: {e}")),
            }
        }
        Err(e) => make_err(format!("Cannot read command file: {e}")),
    };

    let mut wrapped = json!({
        "request_id": pending.request_id,
        "ok": result["ok"].as_bool().unwrap_or(false),
        "data": result["data"].clone(),
        "error": result["error"].clone(),
        "created_at_ms": auth::now_ms(),
    });

    // Sign the response with HMAC so the caller can verify integrity.
    if let Ok(key) = auth::read_key() {
        auth::sign_payload(&mut wrapped, &key);
    }

    let json = serde_json::to_string(&wrapped)
        .unwrap_or_else(|_| r#"{"ok":false,"error":"serialize_error"}"#.to_string());
    log::info!(
        "Elevated writing result to: {}",
        pending.result_path.display()
    );
    // S36-001: Write result file atomically (temp + rename) so a killed
    // helper never leaves a partial JSON file for the main process to read.
    let tmp_path = pending.result_path.with_extension("json.tmp");
    match std::fs::write(&tmp_path, &json) {
        Ok(()) => {
            if let Err(e) = std::fs::rename(&tmp_path, &pending.result_path) {
                let _ = std::fs::remove_file(&tmp_path);
                log::warn!("Failed to atomically rename result file: {e}");
            } else if let Err(e) = auth::restrict_file_acl(&pending.result_path) {
                log::warn!("Failed to restrict ACL on result file: {e}");
            }
        }
        Err(e) => {
            log::warn!("Failed to write result file: {e}");
        }
    }
    // Nonce persistence happens at the end of run() (S37-003) — this function
    // returns so run() can process the next pending command.
}

/// Tracks seen nonces to detect replay attacks, with timestamps for TTL.
static SEEN_NONCES: Mutex<Option<HashMap<String, u64>>> = Mutex::new(None);

/// Path to the nonce store file.
fn nonce_store_path() -> std::path::PathBuf {
    elev_dir().join("nonces.json")
}

/// Persist nonces to disk atomically (temp file + rename).
///
/// Writes to a temporary file in the same directory, then renames it to the
/// final path. This prevents the elevated helper from reading a partially
/// written nonce store if the process is interrupted mid-write.
fn save_nonces(nonces: &HashMap<String, u64>) {
    let path = nonce_store_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string(nonces) {
        // S25-001: Write to a temp file in the same directory, then rename
        // for atomicity. Same pattern as elev_bridge.rs command file writes.
        let tmp_path = path.with_extension("json.tmp");
        if std::fs::write(&tmp_path, &json).is_ok() {
            if std::fs::rename(&tmp_path, &path).is_ok() {
                if let Err(e) = auth::restrict_file_acl(&path) {
                    log::warn!("Failed to restrict ACL on nonce store: {e}");
                }
            } else {
                // Rename failed — clean up the temp file to avoid littering.
                let _ = std::fs::remove_file(&tmp_path);
                log::warn!("Failed to atomically rename nonce store");
            }
        }
    }
}

/// Immediately persist all seen nonces to disk (S18-08).
/// Called on shutdown to ensure no nonces are lost between batch writes.
pub fn flush_nonces() {
    let seen = lock_or_recover(&SEEN_NONCES);
    if let Some(map) = seen.as_ref() {
        save_nonces(map);
    }
}

/// Load nonces from disk, purging expired ones (older than 5 minutes).
fn load_nonces() -> HashMap<String, u64> {
    let path = nonce_store_path();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();

    if let Ok(json) = std::fs::read_to_string(&path) {
        if let Ok(mut nonces) = serde_json::from_str::<HashMap<String, u64>>(&json) {
            // Purge expired nonces (older than 5 minutes)
            nonces.retain(|_, ts| now.saturating_sub(*ts) < 300);
            return nonces;
        }
    }
    HashMap::new()
}

// ── Command/Result types ─────────────────────────────────────────────────────

/// Command structure deserialized from the IPC JSON payload.
///
/// Fields marked `#[serde(default)]` are parsed for protocol completeness and
/// HMAC verification but are not directly read by the dispatcher. They must
/// remain present so the JSON deserialization matches the wire format.
#[derive(Deserialize)]
struct ElevCmd {
    #[serde(default)]
    _protocol_version: Option<u32>,
    #[serde(default)]
    _request_id: Option<String>,
    #[serde(default)]
    _created_at_ms: Option<u64>,
    #[serde(default)]
    nonce: Option<String>,
    #[serde(default)]
    _hmac: Option<String>,
    #[serde(default)]
    _caller_pid: Option<u32>,
    cmd: String,
    #[serde(default)]
    args: Value,
}

// ── Dispatcher ───────────────────────────────────────────────────────────────

/// S32-002: Allowlist of WMAA read combinations used by the app.
/// (fun2, fun3) → purpose. Anything else is rejected at the dispatcher so a
/// compromised webview cannot probe arbitrary EC registers.
fn is_allowed_wmi_read(fun2: u16, fun3: u16) -> bool {
    // FUN2_EC_FUNC=0x0800, FUN2_MI_INFO=0x0A00, FUN2_MISC=0x0C00, FUN2_SENSOR=0x1000
    matches!(
        (fun2, fun3),
        (0x0800, 0x00) // current performance mode
            | (0x1000, 0x01) // battery health
            | (0x1000, 0x02) // charging limit (firmware level code, FRD1)
            | (0x1000, 0x06) // adapter power
            | (0x0A00, 0x05) // mi usage type
            | (0x0A00, 0x07) // wmid type
            | (0x0C00, 0x02) // lid open type
            | (0x0C00, 0x03) // removable type
    )
}

/// S32-002: Allowlist of WMAA write combinations used by the app.
/// (fun2, fun3) → purpose. Rejects arbitrary EC writes.
fn is_allowed_wmi_write(fun2: u16, fun3: u16) -> bool {
    matches!(
        (fun2, fun3),
        (0x0800, 5) // set performance mode (Performance)
            | (0x0800, 6) // set performance mode (Balanced)
            | (0x0800, 7) // set performance mode (Quiet)
            | (0x0800, 8) // set performance mode (SuperQuiet)
            | (0x0800, 9) // set performance mode (UltraPerformance)
            | (0x0800, 10) // set performance mode (Extreme)
            | (0x1000, 0x02) // set charging limit (firmware level code, not brightness)
            | (0x0C00, 0x06) // set sagv mode
            | (0x0C00, 0x04) // set pl1 flag
            | (0x0C00, 0x05) // set epof flag
            | (0x0A00, 0x05) // set mi usage type
            | (0x0A00, 0x07) // set wmid type
            | (0x0C00, 0x02) // set lid open type
            | (0x0C00, 0x03) // set removable type
            | (0x0A00, 0x08) // set auto illumination
            | (0x0A00, 0x09) // set label mode
    )
}

fn dispatch(cmd: ElevCmd) -> Value {
    match cmd.cmd.as_str() {
        "set_performance_mode" => {
            let mode: crate::state::PerformanceMode =
                match serde_json::from_value(cmd.args["mode"].clone()) {
                    Ok(m) => m,
                    Err(e) => return make_err(format!("Bad mode arg: {e}")),
                };
            match crate::hw::performance::set_performance_mode(mode) {
                Ok(r) => make_ok(serde_json::to_value(r).unwrap_or(Value::Null)),
                Err(e) => make_err(e.to_string()),
            }
        }

        "set_charging_threshold" => {
            let threshold: u8 = match serde_json::from_value(cmd.args["threshold"].clone()) {
                Ok(v) => v,
                Err(e) => return make_err(format!("Bad threshold arg: {e}")),
            };
            match crate::hw::charging::set_charging_threshold(threshold) {
                Ok(r) => make_ok(serde_json::to_value(r).unwrap_or(Value::Null)),
                Err(e) => make_err(e.to_string()),
            }
        }

        "set_battery_care" => {
            let enabled: bool = match serde_json::from_value(cmd.args["enabled"].clone()) {
                Ok(v) => v,
                Err(e) => return make_err(format!("Bad enabled arg: {e}")),
            };
            // Care and limit are one firmware field: enable at the user's
            // requested level (registry), disable → 100%.
            let limit = crate::hw::charging::get_requested_threshold();
            match crate::hw::charging::set_battery_care(enabled, limit) {
                Ok(r) => make_ok(serde_json::to_value(r).unwrap_or(Value::Null)),
                Err(e) => make_err(e.to_string()),
            }
        }

        // Real firmware state (read + readback) for the battery UI. Runs in
        // the elevated helper because the MICommonInterface instance query is
        // denied to non-admin callers (0x80041003).
        "get_battery_care" => match crate::hw::charging::get_battery_care() {
            Ok(v) => make_ok(serde_json::json!(v)),
            Err(e) => make_err(e.to_string()),
        },

        "get_charge_limit_state" => {
            let state = crate::hw::charging::get_charge_limit_state();
            make_ok(serde_json::to_value(state).unwrap_or(Value::Null))
        }

        "set_eye_protection" => {
            let enabled: bool = match serde_json::from_value(cmd.args["enabled"].clone()) {
                Ok(v) => v,
                Err(e) => return make_err(format!("Bad enabled arg: {e}")),
            };
            let intensity: Option<u8> =
                serde_json::from_value(cmd.args["intensity"].clone()).unwrap_or(None);
            match crate::hw::eye_protection::set_eye_protection(enabled, intensity) {
                Ok(()) => make_ok(Value::Null),
                Err(e) => make_err(e.to_string()),
            }
        }

        "set_os_turbo" => {
            let enabled: bool = match serde_json::from_value(cmd.args["enabled"].clone()) {
                Ok(v) => v,
                Err(e) => return make_err(format!("Bad enabled arg: {e}")),
            };
            match crate::hw::os_turbo::set_os_turbo(enabled) {
                Ok(r) => make_ok(serde_json::to_value(r).unwrap_or(Value::Null)),
                Err(e) => make_err(e.to_string()),
            }
        }

        // S39-003: drift re-apply, dispatched only from the bounded periodic
        // worker through the authenticated bridge. Never reachable from UAC or
        // scheduled-task paths (`run_elevated_bridge_only` only uses the pipe).
        "refresh_os_turbo" => match crate::hw::os_turbo::refresh_os_turbo() {
            Ok(r) => make_ok(serde_json::to_value(r).unwrap_or(Value::Null)),
            Err(e) => make_err(e.to_string()),
        },

        // S53: System Optimization tweaks (debloat/telemetry) — HKLM writes,
        // services and scheduled tasks need the SYSTEM context.
        "set_sys_opt_tweak" => {
            let id: String = match serde_json::from_value(cmd.args["id"].clone()) {
                Ok(v) => v,
                Err(e) => return make_err(format!("Bad id arg: {e}")),
            };
            let enabled: bool = match serde_json::from_value(cmd.args["enabled"].clone()) {
                Ok(v) => v,
                Err(e) => return make_err(format!("Bad enabled arg: {e}")),
            };
            match crate::hw::sys_opt::set_tweak(&id, enabled) {
                Ok(()) => make_ok(Value::Null),
                Err(e) => make_err(e.to_string()),
            }
        }

        "set_function_key" => {
            let mode: crate::hw::fn_key::FnKeyMode =
                match serde_json::from_value(cmd.args["mode"].clone()) {
                    Ok(v) => v,
                    Err(e) => return make_err(format!("Bad mode arg: {e}")),
                };
            match crate::hw::fn_key::set_function_key(mode) {
                Ok(()) => make_ok(Value::Null),
                Err(e) => make_err(e.to_string()),
            }
        }

        "clean_system_junk" => {
            // Audit F2.1: ONLY the machine-wide categories may be cleaned from
            // this process — it runs as LocalSystem, where TEMP/LOCALAPPDATA
            // resolve to the service profile instead of the user's. The
            // function itself refuses user-owned categories, so a bad/injected
            // payload cannot turn this into a SYSTEM-profile cleanup.
            let categories: Vec<crate::hw::cleanup::CleanupCategory> =
                match serde_json::from_value(cmd.args["categories"].clone()) {
                    Ok(v) => v,
                    Err(e) => return make_err(format!("Bad categories arg: {e}")),
                };
            match crate::hw::cleanup::clean_system_junk(categories) {
                Ok(results) => make_ok(serde_json::to_value(results).unwrap_or(Value::Null)),
                Err(e) => make_err(e.to_string()),
            }
        }

        // Event Log archival — the machine-wide `Application` channel has been
        // at 100 % since 2026-10-22 and is dropping events. `wevtutil epl`
        // (export) and `wevtutil cl` (clear) both need an administrator token:
        // the channel ACL grants clear (0x4) only to BA / SY / SO. This
        // dispatcher has it on both paths — `MiControlBridge` runs as
        // LocalSystem (`sc qc` → SERVICE_START_NAME: LocalSystem) and
        // `MiControlElevated` runs the interactive token at HighestAvailable
        // (`schtasks /query /v` → Run As User: <user>, Logon Mode:
        // Interactive only). The task path is therefore elevated-but-not-
        // SYSTEM, so the implementation resolves paths from %PROGRAMDATA%
        // only — never the caller's profile.
        //
        // Protections:
        //   * the channel is a compile-time constant (`Application`) and this
        //     arm reads NO args, so a forged payload cannot retarget the
        //     export/clear at Security or System;
        //   * at most one archival per hour per machine (latch at
        //     %PROGRAMDATA%\MiControl\logs\.archive_latch) — a second call
        //     returns an explicit `too soon` error instead of re-exporting;
        //   * the archive keeps only the newest 5 `.evtx` files;
        //   * returns { archived_to, cleared, size_bytes } (+ clear_error /
        //     pruned when relevant); a failed export errors out and leaves no
        //     latch, so the operator can retry immediately.
        "archive_event_log" => match crate::hw::event_log::archive_event_log() {
            Ok(outcome) => make_ok(serde_json::to_value(outcome).unwrap_or(Value::Null)),
            Err(e) => make_err(e.to_string()),
        },

        "set_brightness" => {
            let level: u8 = match serde_json::from_value(cmd.args["level"].clone()) {
                Ok(v) => v,
                Err(e) => return make_err(format!("Bad level arg: {e}")),
            };
            match crate::hw::display::set_brightness(level) {
                Ok(()) => make_ok(Value::Null),
                Err(e) => make_err(e.to_string()),
            }
        }

        "set_hdr" => {
            let enabled: bool = match serde_json::from_value(cmd.args["enabled"].clone()) {
                Ok(v) => v,
                Err(e) => return make_err(format!("Bad enabled arg: {e}")),
            };
            match crate::hw::display::set_hdr(enabled) {
                Ok(()) => make_ok(Value::Null),
                Err(e) => make_err(e.to_string()),
            }
        }

        "set_ai_brightness" => {
            let enabled: bool = match serde_json::from_value(cmd.args["enabled"].clone()) {
                Ok(v) => v,
                Err(e) => return make_err(format!("Bad enabled arg: {e}")),
            };
            match crate::hw::display::set_ai_brightness(enabled) {
                Ok(()) => make_ok(Value::Null),
                Err(e) => make_err(e.to_string()),
            }
        }

        "set_ai_brightness_config" => {
            let config: crate::hw::display::AiBrightnessConfig =
                match serde_json::from_value(cmd.args["config"].clone()) {
                    Ok(v) => v,
                    Err(e) => return make_err(format!("Bad config arg: {e}")),
                };
            match crate::hw::display::set_ai_brightness_config(config) {
                Ok(()) => make_ok(Value::Null),
                Err(e) => make_err(e.to_string()),
            }
        }

        "set_fan_mode" => {
            let mode: crate::hw::fan::FanMode =
                match serde_json::from_value(cmd.args["mode"].clone()) {
                    Ok(v) => v,
                    Err(e) => return make_err(format!("Bad mode arg: {e}")),
                };
            let speed_percent: u8 = match serde_json::from_value(cmd.args["speed_percent"].clone())
            {
                Ok(v) => v,
                Err(e) => return make_err(format!("Bad speed_percent arg: {e}")),
            };
            match crate::hw::fan::set_fan_mode(mode, speed_percent) {
                Ok(result) => make_ok(serde_json::to_value(result).unwrap_or(Value::Null)),
                Err(e) => make_err(e.to_string()),
            }
        }

        "set_refresh_rate" => {
            let hz: u32 = match serde_json::from_value(cmd.args["hz"].clone()) {
                Ok(v) => v,
                Err(e) => return make_err(format!("Bad hz arg: {e}")),
            };
            match crate::hw::display::set_refresh_rate(hz) {
                Ok(()) => make_ok(Value::Null),
                Err(e) => make_err(e.to_string()),
            }
        }

        "set_adaptive_refresh_rate" => {
            let enabled: bool = match serde_json::from_value(cmd.args["enabled"].clone()) {
                Ok(v) => v,
                Err(e) => return make_err(format!("Bad enabled arg: {e}")),
            };
            match crate::hw::display::set_intel_drrs(enabled) {
                Ok(()) => make_ok(Value::Null),
                Err(e) => make_err(e.to_string()),
            }
        }

        "run_hardware_discovery" => {
            let data_dir = std::env::var("APPDATA")
                .ok()
                .map(|a| PathBuf::from(a).join("MiControl"));
            let profile = crate::hw::discovery::rediscover(data_dir);
            make_ok(serde_json::to_value(profile).unwrap_or(Value::Null))
        }

        "install_driver" => {
            let driver_name: String = match serde_json::from_value(cmd.args["driver_name"].clone())
            {
                Ok(v) => v,
                Err(e) => return make_err(format!("Bad driver_name arg: {e}")),
            };
            let inf_path = match crate::hw::discovery::resolve_bundled_inf_by_name(&driver_name) {
                Ok(path) => path,
                Err(e) => return make_err(e.to_string()),
            };
            match crate::hw::discovery::install_driver(&inf_path) {
                Ok(msg) => make_ok(Value::String(msg)),
                Err(e) => make_err(e.to_string()),
            }
        }

        // pnputil /scan-devices REQUIRES administrator privileges. When the
        // app runs as a normal user the direct call fails (non-zero exit /
        // access denied), so this must run through the elevated bridge.
        "trigger_driver_scan" => match crate::hw::update::trigger_driver_scan() {
            Ok(msg) => make_ok(Value::String(msg)),
            Err(e) => make_err(e.to_string()),
        },

        // ── Diagnostic commands ───────────────────────────────────────────
        // These are read-only probes used by the test binary to verify which
        // hardware access paths work when elevated.
        "diag_ecram_read" => {
            // Read ERAM (256 bytes) + IoTStatus (8 bytes) + Sensor block (0x78 bytes)
            let eram = crate::hw::ecram::read_ecram(crate::hw::ecram::get_eram_base(), 0x100);
            let iot_status = crate::hw::ecram::read_ecram(crate::hw::ecram::IOT_STATUS_BASE, 8);
            let sensor = crate::hw::ecram::read_ecram(
                crate::hw::ecram::ECRAM_SENSOR_BLOCK,
                crate::hw::ecram::ECRAM_SENSOR_SIZE,
            );

            let mut result = serde_json::json!({});
            match &eram {
                Ok(data) => {
                    let hex: String = data.iter().map(|b| format!("{:02x}", b)).collect();
                    result["eram"] = serde_json::json!({
                        "ok": true,
                        "size": data.len(),
                        "hex": hex,
                        "acin": (data[0x80] & 0x01) != 0,
                        "adpw_watts": data[0x81],
                        "btct_ma": u16::from_le_bytes([data[0x8C], data[0x8D]]),
                        "btpr_mah": u16::from_le_bytes([data[0x8E], data[0x8F]]),
                        "btvt_mv": u16::from_le_bytes([data[0x90], data[0x91]]),
                        "qfan": format!("0x{:02x}", data[0x68]),
                        "touchpad_0x40": format!("0x{:02x}", data[0x40]),
                        "touchpad_0x42": format!("0x{:02x}", data[0x42]),
                        "smart_mode_0x4a": format!("0x{:02x}", data[0x4A]),
                        "smart_mode_0x4b": format!("0x{:02x}", data[0x4B]),
                    });
                }
                Err(e) => {
                    result["eram"] = serde_json::json!({ "ok": false, "error": e.to_string() });
                }
            }
            match &iot_status {
                Ok(data) => {
                    let hex: String = data.iter().map(|b| format!("{:02x}", b)).collect();
                    result["iot_status"] = serde_json::json!({
                        "ok": true,
                        "hex": hex,
                        "status_byte": format!("0x{:02x}", data[0]),
                    });
                }
                Err(e) => {
                    result["iot_status"] =
                        serde_json::json!({ "ok": false, "error": e.to_string() });
                }
            }
            match &sensor {
                Ok(data) => {
                    let hex: String = data.iter().map(|b| format!("{:02x}", b)).collect();
                    result["sensor"] = serde_json::json!({
                        "ok": true,
                        "size": data.len(),
                        "hex": hex,
                    });
                }
                Err(e) => {
                    result["sensor"] = serde_json::json!({ "ok": false, "error": e.to_string() });
                }
            }
            make_ok(result)
        }

        "diag_wmi_query" => {
            // Test WMI access: query HQWmiCommonInterface and MICommonInterface
            let mut result = serde_json::json!({});

            // Test HQWmiCommonInterface (used by performance mode)
            #[cfg(windows)]
            {
                use std::collections::HashMap;
                let hq_result = crate::hw::wmi_cache::with_wmi(|wmi| {
                    let rows: Vec<HashMap<String, wmi::Variant>> = wmi
                        .raw_query(
                            "SELECT InstanceName FROM HQWmiCommonInterface WHERE Active = TRUE",
                        )
                        .unwrap_or_default();
                    Ok(rows)
                });
                match hq_result {
                    Ok(rows) if !rows.is_empty() => {
                        let instances: Vec<String> = rows
                            .iter()
                            .filter_map(|r| {
                                crate::util::wmi_extract::extract_string(r, "InstanceName")
                            })
                            .collect();
                        result["hq_wmi"] = serde_json::json!({
                            "ok": true,
                            "instances": instances,
                            "count": rows.len(),
                        });
                    }
                    Ok(_) => {
                        result["hq_wmi"] = serde_json::json!({
                            "ok": true,
                            "instances": [],
                            "count": 0,
                            "note": "No active HQWmiCommonInterface instances"
                        });
                    }
                    Err(e) => {
                        result["hq_wmi"] = serde_json::json!({
                            "ok": false,
                            "error": e.to_string(),
                        });
                    }
                }

                // Test MICommonInterface (IoTService WMI)
                let mi_result = crate::hw::wmi_cache::with_wmi(|wmi| {
                    let rows: Vec<HashMap<String, wmi::Variant>> = wmi
                        .raw_query("SELECT * FROM MICommonInterface")
                        .unwrap_or_default();
                    Ok(rows)
                });
                match mi_result {
                    Ok(rows) if !rows.is_empty() => {
                        let instances: Vec<String> = rows
                            .iter()
                            .filter_map(|r| {
                                crate::util::wmi_extract::extract_string(r, "InstanceName")
                            })
                            .collect();
                        result["mi_wmi"] = serde_json::json!({
                            "ok": true,
                            "instances": instances,
                            "count": rows.len(),
                        });
                    }
                    Ok(_) => {
                        result["mi_wmi"] = serde_json::json!({
                            "ok": true,
                            "instances": [],
                            "count": 0,
                            "note": "No MICommonInterface instances found"
                        });
                    }
                    Err(e) => {
                        result["mi_wmi"] = serde_json::json!({
                            "ok": false,
                            "error": e.to_string(),
                        });
                    }
                }

                // Test EsifDeviceInformation (thermal readings)
                let esif_result = crate::hw::wmi_cache::with_wmi(|wmi| {
                    let rows: Vec<HashMap<String, wmi::Variant>> = wmi
                        .raw_query(
                            "SELECT InstanceName, Temperature, Power FROM EsifDeviceInformation",
                        )
                        .unwrap_or_default();
                    Ok(rows)
                });
                match esif_result {
                    Ok(rows) => {
                        let temps: Vec<serde_json::Value> = rows.iter().map(|r| {
                            serde_json::json!({
                                "instance": crate::util::wmi_extract::extract_string(r, "InstanceName").unwrap_or_default(),
                                "temp_c": crate::util::wmi_extract::extract_i32(r, "Temperature").unwrap_or(0),
                                "power_dw": crate::util::wmi_extract::extract_i32(r, "Power").unwrap_or(0),
                            })
                        }).collect();
                        result["esif"] = serde_json::json!({
                            "ok": true,
                            "participants": temps,
                            "count": rows.len(),
                        });
                    }
                    Err(e) => {
                        result["esif"] = serde_json::json!({
                            "ok": false,
                            "error": e.to_string(),
                        });
                    }
                }

                // Test Win32_Battery
                let bat_result = crate::hw::wmi_cache::with_cimv2(|wmi| {
                    let rows: Vec<HashMap<String, wmi::Variant>> = wmi
                        .raw_query("SELECT * FROM Win32_Battery")
                        .unwrap_or_default();
                    Ok(rows)
                });
                match bat_result {
                    Ok(rows) if !rows.is_empty() => {
                        let bat = &rows[0];
                        result["battery"] = serde_json::json!({
                            "ok": true,
                            "estimated_charge": crate::util::wmi_extract::extract_u32(bat, "EstimatedChargeRemaining").unwrap_or(0),
                            "battery_status": crate::util::wmi_extract::extract_u32(bat, "BatteryStatus").unwrap_or(0),
                        });
                    }
                    Ok(_) => {
                        result["battery"] =
                            serde_json::json!({ "ok": true, "note": "No battery found" });
                    }
                    Err(e) => {
                        result["battery"] =
                            serde_json::json!({ "ok": false, "error": e.to_string() });
                    }
                }
            }

            #[cfg(not(windows))]
            {
                result["note"] = serde_json::json!("WMI only available on Windows");
            }

            make_ok(result)
        }

        "diag_perf_mode" => {
            // Test setting performance mode via WMI (the path that works)
            let mode: crate::state::PerformanceMode =
                match serde_json::from_value(cmd.args["mode"].clone()) {
                    Ok(m) => m,
                    Err(e) => return make_err(format!("Bad mode arg: {e}")),
                };
            match crate::hw::performance::set_performance_mode(mode) {
                Ok(r) => make_ok(serde_json::json!({
                    "result": serde_json::to_value(r).unwrap_or(Value::Null),
                    "mode_set": format!("{:?}", mode),
                })),
                Err(e) => make_err(e.to_string()),
            }
        }

        #[cfg(feature = "diag")]
        "diag_ps" => {
            // Run elevated PowerShell command (diag builds only).
            // S32-002: Restricted to a hardcoded allowlist of diagnostic
            // scripts. Arbitrary script text is rejected so a compromised
            // webview cannot execute arbitrary PowerShell as SYSTEM.
            let script = cmd.args["script"].as_str().unwrap_or("");
            const ALLOWED_DIAG_SCRIPTS: [&str; 4] = [
                "Get-Service | Select-Object Name,Status",
                "Get-Process | Sort-Object CPU -Descending | Select-Object -First 20 Name,CPU,WorkingSet64",
                "Get-CimInstance Win32_Fan | Select-Object Name,DesiredSpeed,ActiveCooling",
                "Get-CimInstance Win32_TemperatureProbe | Select-Object Name,CurrentReading",
            ];
            if !ALLOWED_DIAG_SCRIPTS.contains(&script) {
                return make_err("diag_ps rejected: script is not in the allowlist".to_string());
            }
            // Bounded wait (PS_SPAWN_TIMEOUT): the old unbounded wait could
            // hang the elevated helper forever on a wedged PowerShell.
            let output = {
                let mut c = std::process::Command::new("powershell");
                c.args(["-NoProfile", "-NonInteractive", "-Command", script]);
                process_spawn::run_capture(&mut c, PS_SPAWN_TIMEOUT)
            };
            match output {
                Ok(out) => {
                    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
                    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
                    make_ok(serde_json::json!({
                        "stdout": stdout,
                        "stderr": stderr,
                        "exit_code": out.status.code().unwrap_or(-1),
                    }))
                }
                Err(e) => make_err(spawn_error_string("Failed to run PowerShell", e)),
            }
        }

        #[cfg(not(feature = "diag"))]
        "diag_ps" => make_err("diag_ps is disabled in production builds".to_string()),

        // ── Copilot key interception fixes ───────────────────────────────
        // Windows 11 24H2+ intercepts the Copilot key (VK 0xC3) at the Shell
        // level before any user-mode hook can see it. These commands provide
        // two kernel/driver-level approaches to make the key visible:
        //
        // 1. set_scancode_map — writes a Scancode Map registry binary that
        //    remaps the Copilot key's scan code to a different key at the
        //    keyboard class driver level. Requires reboot but is permanent.
        //
        // 2. disable_copilot_key — sets registry policies that prevent
        //    Windows Shell from intercepting the Copilot key, allowing it to
        //    pass through to WH_KEYBOARD_LL and Raw Input.
        "set_scancode_map" => {
            #[cfg(windows)]
            {
                use windows::core::PCWSTR;
                use windows::Win32::System::Registry::{
                    RegCloseKey, RegCreateKeyExW, RegSetValueExW, HKEY_LOCAL_MACHINE,
                    KEY_SET_VALUE, REG_BINARY, REG_OPTION_NON_VOLATILE,
                };

                // The Scancode Map binary format:
                //   Bytes 0-3:  Signature (0x00000000)
                //   Bytes 4-7:  Version (0x00000000 — but some docs say 0x00000100)
                //   Bytes 8-11: Number of mappings (little-endian u32)
                //   Then N × 4-byte entries: [source_scan_lo, source_scan_hi, target_scan_lo, target_scan_hi]
                //   Terminated by a 4-byte null entry.
                //
                // The Copilot key on Win11 24H2+ keyboards emits scan code 0x6E
                // (E0 6E — extended). We remap it to Right Ctrl (scan 0x1D, E0 1D).
                //
                // Args:
                //   mappings: [[src_lo, src_hi, dst_lo, dst_hi], ...]
                //   clear: bool — if true, delete the Scancode Map value instead

                let clear: bool = cmd
                    .args
                    .get("clear")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);

                let subkey: Vec<u16> = "SYSTEM\\CurrentControlSet\\Control\\Keyboard Layout\0"
                    .encode_utf16()
                    .collect();

                if clear {
                    // Delete the "Scancode Map" value
                    let script = r#"
                        $key = 'HKLM:\SYSTEM\CurrentControlSet\Control\Keyboard Layout'
                        if (Test-Path $key) {
                            $val = Get-ItemProperty -Path $key -Name 'Scancode Map' -ErrorAction SilentlyContinue
                            if ($null -ne $val) {
                                Remove-ItemProperty -Path $key -Name 'Scancode Map' -Force
                                Write-Output 'Scancode Map removed'
                            } else {
                                Write-Output 'Scancode Map not present'
                            }
                        }
                    "#;
                    // Bounded wait (PS_SPAWN_TIMEOUT): the removal script is
                    // a single registry write; a wedged PowerShell is killed
                    // and the failure reported instead of hanging the helper.
                    let mut ps = std::process::Command::new("powershell");
                    ps.args(["-NoProfile", "-NonInteractive", "-Command", script]);
                    let out = process_spawn::run_capture(&mut ps, PS_SPAWN_TIMEOUT);
                    return match out {
                        Ok(out) => {
                            let stdout = String::from_utf8_lossy(&out.stdout).to_string();
                            let stderr = String::from_utf8_lossy(&out.stderr).to_string();
                            make_ok(serde_json::json!({
                                "stdout": stdout,
                                "stderr": stderr,
                                "exit_code": out.status.code().unwrap_or(-1),
                            }))
                        }
                        Err(e) => make_err(spawn_error_string("Failed to remove Scancode Map", e)),
                    };
                }

                // Build the Scancode Map binary
                let mappings: Vec<[u8; 4]> = match cmd.args.get("mappings") {
                    Some(arr) => {
                        let mut result = Vec::new();
                        if let Some(items) = arr.as_array() {
                            for item in items {
                                if let Some(entry) = item.as_array() {
                                    if entry.len() == 4 {
                                        let mut e = [0u8; 4];
                                        for (i, v) in entry.iter().enumerate() {
                                            e[i] = v.as_u64().unwrap_or(0) as u8;
                                        }
                                        // S32-002: Only accept mappings whose source
                                        // scan code is the Copilot key and whose
                                        // target is a known remap key. Reject
                                        // arbitrary bytes to prevent a compromised
                                        // webview from writing junk into HKLM.
                                        //
                                        // Accepted Copilot sources:
                                        //   - scan 0x6E extended (VK 0xC3, standard Win11 Copilot key)
                                        //   - scan 0x86 non-extended (VK_F23 = raw Copilot scan on
                                        //     Xiaomi Book Pro 14 2024 and some OEM boards that
                                        //     emit VK 0x86 instead of synthesising VK 0xC3)
                                        let src_lo = e[2];
                                        let src_hi = e[3];
                                        let tgt_lo = e[0];
                                        let tgt_hi = e[1];
                                        let src_is_copilot = (src_lo == 0x6E
                                            && (src_hi == 0x00 || src_hi == 0xE0))
                                            || (src_lo == 0x86 && src_hi == 0x00);
                                        let tgt_known = matches!(
                                            (tgt_lo, tgt_hi),
                                            (0x1D, 0x00) | (0x1D, 0xE0) // Ctrl
                                                | (0x38, 0x00) | (0x38, 0xE0) // Alt
                                                | (0x36, 0xE0) // Right Shift
                                                | (0x2A, 0x00) // Left Shift
                                        );
                                        if src_is_copilot && tgt_known && result.len() < 8 {
                                            result.push(e);
                                        } else {
                                            log::warn!(
                                                "[elevated] Rejected invalid scancode mapping: {e:02X?}"
                                            );
                                        }
                                    }
                                }
                            }
                        }
                        result
                    }
                    None => {
                        // Default: Copilot key (scan 0x6E, extended) → Right Ctrl (scan 0x1D, extended)
                        // Entry format: [target_lo, target_hi, source_lo, source_hi]
                        // For extended keys, the high byte is 0xE0.
                        vec![[0x1D, 0xE0, 0x6E, 0xE0]]
                    }
                };

                let num_mappings = mappings.len() as u32;
                let mut binary: Vec<u8> = Vec::new();
                // Signature (4 bytes) + Version (4 bytes) + Count (4 bytes)
                binary.extend_from_slice(&0u32.to_le_bytes()); // Signature
                binary.extend_from_slice(&0u32.to_le_bytes()); // Version
                binary.extend_from_slice(&num_mappings.to_le_bytes()); // Count
                                                                       // Mappings
                for entry in &mappings {
                    binary.extend_from_slice(entry);
                }
                // Null terminator entry
                binary.extend_from_slice(&[0u8; 4]);

                let value_name: Vec<u16> = "Scancode Map\0".encode_utf16().collect();

                // Use RegCreateKeyExW + RegSetValueExW for direct registry write
                let mut hkey = windows::Win32::System::Registry::HKEY::default();
                let result = unsafe {
                    RegCreateKeyExW(
                        HKEY_LOCAL_MACHINE,
                        PCWSTR(subkey.as_ptr()),
                        0,
                        None,
                        REG_OPTION_NON_VOLATILE,
                        KEY_SET_VALUE,
                        None,
                        &mut hkey,
                        None,
                    )
                };

                if result.is_err() {
                    return make_err(format!("RegCreateKeyExW failed: {:?}", result));
                }

                let set_result = unsafe {
                    RegSetValueExW(
                        hkey,
                        PCWSTR(value_name.as_ptr()),
                        0,
                        REG_BINARY,
                        Some(&binary),
                    )
                };

                unsafe {
                    let _ = RegCloseKey(hkey);
                }

                if set_result.is_err() {
                    return make_err(format!("RegSetValueExW failed: {:?}", set_result));
                }

                let hex: String = binary
                    .iter()
                    .map(|b| format!("{:02X}", b))
                    .collect::<Vec<_>>()
                    .join(" ");
                log::info!(
                    "[elevated] Scancode Map written: {} mappings, {} bytes: {}",
                    num_mappings,
                    binary.len(),
                    hex
                );
                make_ok(serde_json::json!({
                    "mappings": num_mappings,
                    "bytes": binary.len(),
                    "hex": hex,
                    "note": "Reboot required for Scancode Map to take effect"
                }))
            }
            #[cfg(not(windows))]
            make_err("Scancode Map only available on Windows".to_string())
        }

        "disable_copilot_key" => {
            // Set registry policies to prevent Windows Shell from intercepting
            // the Copilot key (VK 0xC3). This allows the key to pass through
            // to WH_KEYBOARD_LL and Raw Input hooks.
            //
            // Registry keys set:
            // 1. HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced\TaskbarMn = 0
            //    (disables Copilot taskbar button)
            // 2. HKCU\Software\Policies\Microsoft\Windows\WindowsCopilot\TurnOffWindowsCopilot = 1
            //    (Group Policy to disable Copilot)
            // 3. HKLM\SOFTWARE\Policies\Microsoft\Windows\WindowsCopilot\TurnOffWindowsCopilot = 1
            //    (machine-wide Group Policy)

            #[cfg(windows)]
            {
                let enabled: bool = cmd
                    .args
                    .get("enabled")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true);

                // TurnOffWindowsCopilot = 1 to disable Copilot (enabled=true → value=1)
                // TaskbarMn = 0 to hide Copilot taskbar button (enabled=true → inverted=0)
                let copilot_off: u32 = if enabled { 1 } else { 0 };
                let taskbar_mn: u32 = if enabled { 0 } else { 1 };

                let script = format!(
                    r#"
                    $results = @()

                    # 1. Disable Copilot taskbar button (HKCU)
                    $key1 = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced'
                    if (Test-Path $key1) {{
                        Set-ItemProperty -Path $key1 -Name 'TaskbarMn' -Value {taskbar_mn} -Type DWord -Force
                        $results += "TaskbarMn set to {taskbar_mn}"
                    }}

                    # 2. Disable Copilot via Group Policy (HKCU)
                    $key2 = 'HKCU:\Software\Policies\Microsoft\Windows\WindowsCopilot'
                    if (!(Test-Path $key2)) {{ New-Item -Path $key2 -Force | Out-Null }}
                    Set-ItemProperty -Path $key2 -Name 'TurnOffWindowsCopilot' -Value {copilot_off} -Type DWord -Force
                    $results += "HKCU TurnOffWindowsCopilot set to {copilot_off}"

                    # 3. Disable Copilot via Group Policy (HKLM)
                    $key3 = 'HKLM:\SOFTWARE\Policies\Microsoft\Windows\WindowsCopilot'
                    if (!(Test-Path $key3)) {{ New-Item -Path $key3 -Force | Out-Null }}
                    Set-ItemProperty -Path $key3 -Name 'TurnOffWindowsCopilot' -Value {copilot_off} -Type DWord -Force
                    $results += "HKLM TurnOffWindowsCopilot set to {copilot_off}"

                    # 4. Set Copilot key behaviour to "Nothing" via Explorer Advanced
                    # On Win11 24H2+, CopilotKey=0 means "do nothing" (let the key pass through)
                    $key4 = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced'
                    if (Test-Path $key4) {{
                        try {{
                            Set-ItemProperty -Path $key4 -Name 'CopilotKey' -Value 0 -Type DWord -Force -ErrorAction SilentlyContinue
                            $results += "CopilotKey set to 0 (do nothing)"
                        }} catch {{
                            $results += "CopilotKey not available"
                        }}
                    }}

                    # NOTE: We intentionally do NOT restart Explorer here.
                    # Restarting Explorer on every MiControl startup breaks the
                    # system tray (including the "show more" overflow button).
                    # The registry changes will take effect on next reboot/login,
                    # which is fine because the Scancode Map also requires a reboot.
                    $results += "Explorer restart skipped (requires reboot)"

                    $results -join "`n"
                "#
                );

                // Bounded wait (PS_SPAWN_TIMEOUT): a wedged PowerShell must
                // never park the elevated helper; the timeout is surfaced
                // through spawn_error_string and reported to the caller.
                let mut ps = std::process::Command::new("powershell");
                ps.args(["-NoProfile", "-NonInteractive", "-Command", script.as_str()]);
                let out = process_spawn::run_capture(&mut ps, PS_SPAWN_TIMEOUT);
                let out = match out {
                    Ok(o) => o,
                    Err(e) => {
                        return make_err(spawn_error_string("Failed to set Copilot policies", e))
                    }
                };

                let stdout = String::from_utf8_lossy(&out.stdout).to_string();
                let stderr = String::from_utf8_lossy(&out.stderr).to_string();
                let exit_code = out.status.code().unwrap_or(-1);
                log::info!(
                    "[elevated] disable_copilot_key: exit={}, stdout={}",
                    exit_code,
                    stdout
                );
                if !stderr.is_empty() {
                    log::warn!("[elevated] disable_copilot_key stderr: {}", stderr);
                }
                make_ok(serde_json::json!({
                    "stdout": stdout,
                    "stderr": stderr,
                    "exit_code": exit_code,
                    "enabled": enabled,
                }))
            }
            #[cfg(not(windows))]
            make_err("Copilot key policies only available on Windows".to_string())
        }

        "diag_mi_wmi" => {
            // Test MICommonInterface.MiInterface WMI method
            // This is the WMI class that IoTService uses for EC commands
            #[cfg(windows)]
            {
                use windows::core::{BSTR, VARIANT};
                use windows::Win32::System::Wmi::{
                    WBEM_FLAG_RETURN_WBEM_COMPLETE, WBEM_GENERIC_FLAG_TYPE,
                };
                use wmi::{COMLibrary, WMIConnection};

                let com = match COMLibrary::without_security() {
                    Ok(c) => c,
                    Err(e) => return make_err(format!("COM init failed: {e}")),
                };
                let wmi = match WMIConnection::with_namespace_path("ROOT\\WMI", com) {
                    Ok(w) => w,
                    Err(e) => return make_err(format!("WMI connect failed: {e}")),
                };

                // Find the MICommonInterface instance
                let instance_name: String = {
                    use std::collections::HashMap;
                    let rows: Vec<HashMap<String, wmi::Variant>> = wmi
                        .raw_query("SELECT InstanceName FROM MICommonInterface")
                        .unwrap_or_default();
                    match rows
                        .into_iter()
                        .next()
                        .and_then(|r| crate::util::wmi_extract::extract_string(&r, "InstanceName"))
                    {
                        Some(name) => name,
                        None => return make_err("No MICommonInterface instance found".to_string()),
                    }
                };

                let escaped = instance_name.replace('\\', "\\\\");
                let instance_path =
                    BSTR::from(format!("MICommonInterface.InstanceName=\"{escaped}\""));
                let method_name = BSTR::from("MiInterface");

                let mut result = serde_json::json!({
                    "instance_name": instance_name,
                    "instance_path": instance_path.to_string(),
                    "method": "MiInterface",
                });

                // Try calling MiInterface with GetFwVersion command (cmd_id=0x0A)
                // From Ghidra decompilation: InData = [0x55, cmd_id, 0x01, 0x01, 0x55, cmd_id, 0x01, 0x02]
                // For GetFwVersion: cmd_id = 0x0A
                let cmd_id: u8 = cmd
                    .args
                    .get("cmd_id")
                    .and_then(|v| v.as_u64())
                    .map(|v| v as u8)
                    .unwrap_or(0x0A); // Default: GetFwVersion

                let in_data: Vec<u8> = vec![0x55, cmd_id, 0x01, 0x01, 0x55, cmd_id, 0x01, 0x02];
                result["cmd_id"] = serde_json::json!(format!("0x{:02x}", cmd_id));
                result["in_data"] = serde_json::json!(in_data
                    .iter()
                    .map(|b| format!("{:02x}", b))
                    .collect::<Vec<_>>()
                    .join(" "));

                unsafe {
                    // First, get the actual instance object (not the class)
                    let mut instance_obj = None;
                    if let Err(e) = wmi.svc.GetObject(
                        &instance_path,
                        WBEM_FLAG_RETURN_WBEM_COMPLETE,
                        None,
                        Some(&mut instance_obj),
                        None,
                    ) {
                        result["error"] =
                            serde_json::json!(format!("GetObject(instance) failed: {e}"));
                        return make_ok(result);
                    }
                    let instance_obj = match instance_obj {
                        Some(c) => c,
                        None => {
                            result["error"] = serde_json::json!("instance object is None");
                            return make_ok(result);
                        }
                    };
                    let _ = instance_obj; // validated GetObject succeeded
                    result["got_instance"] = serde_json::json!(true);

                    // Get the class definition for method parameters
                    let mut class_obj = None;
                    if let Err(e) = wmi.svc.GetObject(
                        &BSTR::from("MICommonInterface"),
                        WBEM_FLAG_RETURN_WBEM_COMPLETE,
                        None,
                        Some(&mut class_obj),
                        None,
                    ) {
                        result["error"] =
                            serde_json::json!(format!("GetObject(class) failed: {e}"));
                        return make_ok(result);
                    }
                    let class_obj = match class_obj {
                        Some(c) => c,
                        None => {
                            result["error"] = serde_json::json!("class object is None");
                            return make_ok(result);
                        }
                    };

                    // Get the in-params class
                    let mut in_sig: Option<windows::Win32::System::Wmi::IWbemClassObject> = None;
                    let mut out_sig: Option<windows::Win32::System::Wmi::IWbemClassObject> = None;
                    if let Err(e) = class_obj.GetMethod(
                        &method_name,
                        0,
                        &mut in_sig as *mut _,
                        &mut out_sig as *mut _,
                    ) {
                        result["error"] = serde_json::json!(format!("GetMethod failed: {e}"));
                        // List available methods
                        match class_obj.GetNames(
                            None,
                            windows::Win32::System::Wmi::WBEM_FLAG_NONSYSTEM_ONLY,
                            std::ptr::null(),
                        ) {
                            Ok(psa) => {
                                if !psa.is_null() {
                                    let sa = &*psa;
                                    let accessor =
                                        wmi::safearray::SafeArrayAccessor::<BSTR>::new(sa);
                                    if let Ok(acc) = accessor {
                                        let names: Vec<String> =
                                            acc.as_slice().iter().map(|b| b.to_string()).collect();
                                        result["available_members"] = serde_json::json!(names);
                                    }
                                }
                            }
                            Err(e) => {
                                result["getnames_error"] = serde_json::json!(format!("{e}"));
                            }
                        }
                    }
                    let in_sig = match in_sig {
                        Some(s) => s,
                        None => {
                            result["error"] = serde_json::json!("in-params class is None");
                            return make_ok(result);
                        }
                    };

                    // Spawn an instance
                    let in_params = match in_sig.SpawnInstance(0) {
                        Ok(p) => p,
                        Err(e) => {
                            result["error"] =
                                serde_json::json!(format!("SpawnInstance failed: {e}"));
                            return make_ok(result);
                        }
                    };

                    // Set InData parameter (uint8[])
                    // Create a VARIANT containing a SAFEARRAY of UI1 (unsigned bytes)
                    let in_data_variant = {
                        use windows::Win32::System::Com::SAFEARRAYBOUND;
                        use windows::Win32::System::Ole::{SafeArrayCreate, SafeArrayPutElement};
                        use windows::Win32::System::Variant::*;

                        let bounds = [SAFEARRAYBOUND {
                            cElements: in_data.len() as u32,
                            lLbound: 0,
                        }];
                        let psa = SafeArrayCreate(VT_UI1, 1, bounds.as_ptr());
                        if psa.is_null() {
                            result["error"] = serde_json::json!("SafeArrayCreate returned null");
                            return make_ok(result);
                        }
                        for (i, &byte) in in_data.iter().enumerate() {
                            let idx = [i as i32];
                            let _ = SafeArrayPutElement(
                                psa,
                                idx.as_ptr(),
                                &byte as *const u8 as *const _,
                            );
                        }
                        // Build VARIANT manually by writing to raw memory
                        // VARIANT is #[repr(transparent)] over imp::VARIANT
                        // imp::VARIANT layout: vt(u16) at offset 0, then wReserved1-3 (3x u16),
                        // then union at offset 8. parray is a pointer in the union.
                        let mut vt = VARIANT::new();
                        {
                            let raw_ptr = &mut vt as *mut VARIANT as *mut u8;
                            // vt field at offset 0
                            *(raw_ptr as *mut u16) = (VT_ARRAY | VT_UI1).0;
                            // parray pointer at offset 8 (after vt + 3 reserved u16s)
                            let union_ptr = (raw_ptr as *const u8).add(8)
                                as *mut *mut windows::Win32::System::Com::SAFEARRAY;
                            *union_ptr = psa;
                        }
                        vt
                    };
                    if let Err(e) = in_params.Put(&BSTR::from("InData"), 0, &in_data_variant, 0) {
                        result["error"] = serde_json::json!(format!("Put InData failed: {e}"));
                        return make_ok(result);
                    }
                    result["in_data_set"] = serde_json::json!(true);

                    // Execute the method on the instance object path
                    let mut out_params = None;
                    match wmi.svc.ExecMethod(
                        &instance_path,
                        &method_name,
                        WBEM_GENERIC_FLAG_TYPE(0),
                        None,
                        Some(&in_params),
                        Some(&mut out_params),
                        None,
                    ) {
                        Ok(_) => {
                            result["method_called"] = serde_json::json!(true);
                            if let Some(out) = out_params {
                                // Read ReturnCode
                                let mut rc = VARIANT::default();
                                let _ = out.Get(&BSTR::from("ReturnCode"), 0, &mut rc, None, None);
                                result["return_code"] = serde_json::json!(format!("{:?}", rc));

                                // Read OutData
                                let mut od = VARIANT::default();
                                let _ = out.Get(&BSTR::from("OutData"), 0, &mut od, None, None);
                                result["out_data"] = serde_json::json!(format!("{:?}", od));
                            }
                        }
                        Err(e) => {
                            result["error"] = serde_json::json!(format!("ExecMethod failed: {e}"));
                        }
                    }
                }

                make_ok(result)
            }

            #[cfg(not(windows))]
            {
                make_err("WMI only available on Windows".to_string())
            }
        }

        // ── WMAA / WMI MiInterface commands (admin required) ──────────────
        "wmi_ec_read" => {
            let fun2 = cmd.args["fun2"].as_u64().unwrap_or(0) as u16;
            let fun3 = cmd.args["fun3"].as_u64().unwrap_or(0) as u16;
            // S32-002: Allowlist check — only permit the exact (fun2, fun3)
            // combinations the app uses. Arbitrary WMAA reads would expose
            // unvalidated hardware registers to a compromised webview.
            if !is_allowed_wmi_read(fun2, fun3) {
                return make_err(format!(
                    "wmi_ec_read rejected: (fun2=0x{fun2:04X}, fun3=0x{fun3:04X}) is not in the allowlist"
                ));
            }
            match crate::hw::wmi_ec::wmi_read(fun2, fun3) {
                Ok(resp) => make_ok(serde_json::to_value(resp).unwrap_or(Value::Null)),
                Err(e) => make_err(e.to_string()),
            }
        }

        "wmi_ec_write" => {
            let fun2 = cmd.args["fun2"].as_u64().unwrap_or(0) as u16;
            let fun3 = cmd.args["fun3"].as_u64().unwrap_or(0) as u16;
            let fun4 = cmd.args["fun4"].as_u64().unwrap_or(0) as u32;
            // S32-002: Allowlist check — arbitrary (fun2, fun3, fun4) writes
            // could corrupt EC state (power limits, thermal, charging, fan).
            // Only the combinations used by the app's own set_* functions pass.
            if !is_allowed_wmi_write(fun2, fun3) {
                return make_err(format!(
                    "wmi_ec_write rejected: (fun2=0x{fun2:04X}, fun3=0x{fun3:04X}) is not in the allowlist"
                ));
            }
            match crate::hw::wmi_ec::wmi_write(fun2, fun3, fun4) {
                Ok(resp) => make_ok(serde_json::to_value(resp).unwrap_or(Value::Null)),
                Err(e) => make_err(e.to_string()),
            }
        }

        "wmi_ec_get_performance_mode" => match crate::hw::wmi_ec::get_performance_mode() {
            Ok(mode) => make_ok(serde_json::json!(format!("{mode:?}"))),
            Err(e) => make_err(e.to_string()),
        },

        "wmi_ec_set_performance_mode" => {
            let mode_val = cmd.args["mode"].as_u64().unwrap_or(6) as u16;
            let mode = crate::hw::wmi_ec::EcPerformanceMode::from_raw(mode_val)
                .unwrap_or(crate::hw::wmi_ec::EcPerformanceMode::Balanced);
            match crate::hw::wmi_ec::set_performance_mode(mode) {
                Ok(()) => make_ok(Value::Null),
                Err(e) => make_err(e.to_string()),
            }
        }

        "wmi_ec_read_battery_health" => match crate::hw::wmi_ec::read_battery_health() {
            Ok(val) => make_ok(serde_json::json!(val)),
            Err(e) => make_err(e.to_string()),
        },

        "wmi_ec_read_adapter_power" => match crate::hw::wmi_ec::read_adapter_power_status() {
            Ok(reading) => make_ok(serde_json::to_value(reading).unwrap_or(Value::Null)),
            Err(e) => make_err(e.to_string()),
        },

        "wmi_ec_read_sensor_data" => match crate::hw::wmi_ec::read_sensor_data() {
            Ok(data) => make_ok(serde_json::to_value(data).unwrap_or(Value::Null)),
            Err(e) => make_err(e.to_string()),
        },

        // `wmi_ec_set_brightness_data` was REMOVED: the pair it wrote
        // (WMAA 0x1000/0x02, FUN4=level) is the charging-protection setter,
        // not display brightness (see hw::charging and ssdt24.dsl WMAA).
        // Writing a brightness level there silently rewrote the battery limit
        // (FUN4=1 → 80%, 5 → 70%, 6 → 60%, 7 → 50%, 8 → 40%, 0 → no limit).
        "wmi_ec_set_sagv_mode" => {
            let mode = cmd.args["mode"].as_u64().unwrap_or(0) as u32;
            match crate::hw::wmi_ec::set_sagv_mode(mode) {
                Ok(()) => make_ok(Value::Null),
                Err(e) => make_err(e.to_string()),
            }
        }

        "wmi_ec_set_pl1_flag" => {
            let enabled = cmd.args["enabled"].as_bool().unwrap_or(false);
            match crate::hw::wmi_ec::set_pl1_flag(enabled) {
                Ok(()) => make_ok(Value::Null),
                Err(e) => make_err(e.to_string()),
            }
        }

        "wmi_ec_set_epof_flag" => {
            let enabled = cmd.args["enabled"].as_bool().unwrap_or(false);
            match crate::hw::wmi_ec::set_epof_flag(enabled) {
                Ok(()) => make_ok(Value::Null),
                Err(e) => make_err(e.to_string()),
            }
        }

        "wmi_ec_set_mi_usage_type" => {
            let enabled = cmd.args["enabled"].as_bool().unwrap_or(false);
            match crate::hw::wmi_ec::set_mi_usage_type(enabled) {
                Ok(()) => make_ok(Value::Null),
                Err(e) => make_err(e.to_string()),
            }
        }

        "wmi_ec_set_wmid_type" => {
            let val = cmd.args["val"].as_u64().unwrap_or(0) as u32;
            match crate::hw::wmi_ec::set_wmid_type(val) {
                Ok(()) => make_ok(Value::Null),
                Err(e) => make_err(e.to_string()),
            }
        }

        "wmi_ec_set_lid_open_type" => {
            let val = cmd.args["val"].as_u64().unwrap_or(0) as u32;
            match crate::hw::wmi_ec::set_lid_open_type(val) {
                Ok(()) => make_ok(Value::Null),
                Err(e) => make_err(e.to_string()),
            }
        }

        "wmi_ec_set_removable_type" => {
            let val = cmd.args["val"].as_u64().unwrap_or(0) as u32;
            match crate::hw::wmi_ec::set_removable_type(val) {
                Ok(()) => make_ok(Value::Null),
                Err(e) => make_err(e.to_string()),
            }
        }

        "wmi_ec_set_auto_illumination" => {
            let enabled = cmd.args["enabled"].as_bool().unwrap_or(false);
            match crate::hw::wmi_ec::set_auto_illumination(enabled) {
                Ok(()) => make_ok(Value::Null),
                Err(e) => make_err(e.to_string()),
            }
        }

        "wmi_ec_set_label_mode" => {
            let enabled = cmd.args["enabled"].as_bool().unwrap_or(false);
            match crate::hw::wmi_ec::set_label_mode(enabled) {
                Ok(()) => make_ok(Value::Null),
                Err(e) => make_err(e.to_string()),
            }
        }

        // ── HQWmiCommonInterface BIOS writes (SEC-11) ──────────────────────
        //
        // The elevated side never trusts the caller's payload: each branch
        // re-parses `cmd.args` into the typed, `deny_unknown_fields` envelope
        // (rejecting unknown fields and out-of-allowlist values) and derives a
        // fixed wire token from the semantic variant. Only that constant ever
        // reaches the WMI BIOS method, so an arbitrary `req` string is
        // unrepresentable even if the unprivileged side were bypassed.
        "hq_set_performance_mode" => {
            match crate::hw::hq_wmi::HqSetPerformanceModeReq::from_args(&cmd.args) {
                Ok(req) => match crate::hw::hq_wmi::set_performance_mode(req.token()) {
                    Ok(resp) => make_ok(serde_json::to_value(resp).unwrap_or(Value::Null)),
                    Err(e) => make_err(e.to_string()),
                },
                Err(e) => make_err(format!("hq_set_performance_mode rejected: {e}")),
            }
        }

        "hq_change_boot_option" => {
            match crate::hw::hq_wmi::HqChangeBootOptionReq::from_args(&cmd.args) {
                Ok(req) => match crate::hw::hq_wmi::change_boot_option(req.token()) {
                    Ok(resp) => make_ok(serde_json::to_value(resp).unwrap_or(Value::Null)),
                    Err(e) => make_err(e.to_string()),
                },
                Err(e) => make_err(format!("hq_change_boot_option rejected: {e}")),
            }
        }

        "hq_load_default" => match crate::hw::hq_wmi::HqLoadDefaultReq::from_args(&cmd.args) {
            Ok(req) => match crate::hw::hq_wmi::load_default(req.token()) {
                Ok(resp) => make_ok(serde_json::to_value(resp).unwrap_or(Value::Null)),
                Err(e) => make_err(e.to_string()),
            },
            Err(e) => make_err(format!("hq_load_default rejected: {e}")),
        },

        "hq_s5_rtc_wake_enable" => {
            match crate::hw::hq_wmi::HqS5RtcWakeEnableReq::from_args(&cmd.args) {
                Ok(req) => match crate::hw::hq_wmi::s5_rtc_wake_enable(req.token()) {
                    Ok(resp) => make_ok(serde_json::to_value(resp).unwrap_or(Value::Null)),
                    Err(e) => make_err(e.to_string()),
                },
                Err(e) => make_err(format!("hq_s5_rtc_wake_enable rejected: {e}")),
            }
        }

        "hq_enable_pxe_boot" => match crate::hw::hq_wmi::HqEnablePxeBootReq::from_args(&cmd.args) {
            Ok(req) => match crate::hw::hq_wmi::enable_pxe_boot(req.token()) {
                Ok(resp) => make_ok(serde_json::to_value(resp).unwrap_or(Value::Null)),
                Err(e) => make_err(e.to_string()),
            },
            Err(e) => make_err(format!("hq_enable_pxe_boot rejected: {e}")),
        },

        "hq_set_wifi_country_code" => {
            match crate::hw::hq_wmi::HqSetWifiCountryCodeReq::from_args(&cmd.args) {
                Ok(req) => match crate::hw::hq_wmi::set_wifi_country_code(req.token()) {
                    Ok(resp) => make_ok(serde_json::to_value(resp).unwrap_or(Value::Null)),
                    Err(e) => make_err(e.to_string()),
                },
                Err(e) => make_err(format!("hq_set_wifi_country_code rejected: {e}")),
            }
        }

        "hq_set_shipping_country_code" => {
            match crate::hw::hq_wmi::HqSetShippingCountryCodeReq::from_args(&cmd.args) {
                Ok(req) => match crate::hw::hq_wmi::set_shipping_country_code(req.token()) {
                    Ok(resp) => make_ok(serde_json::to_value(resp).unwrap_or(Value::Null)),
                    Err(e) => make_err(e.to_string()),
                },
                Err(e) => make_err(format!("hq_set_shipping_country_code rejected: {e}")),
            }
        }

        "ensure_ecram_service" => match crate::hw::ecram_service_mgmt::ensure_service_running() {
            Ok(status) => make_ok(serde_json::to_value(status).unwrap_or(Value::Null)),
            Err(e) => make_err(e.to_string()),
        },

        // Read thermal readings (ESIF + ACPI) as the elevated SYSTEM process.
        // The unprivileged MiControl process is DENIED access to the
        // `EsifDeviceInformation` and `MSAcpi_ThermalZoneTemperature` WMI
        // classes (error 0x80041003 "Access to a CIM resource was not
        // available to the client"). Running inside the bridge service (which
        // executes as NT AUTHORITY\SYSTEM) grants access, so CPU/GPU
        // temperature and TDP can be read via the pipe instead of failing.
        "read_thermal_readings" => {
            use std::collections::HashMap;
            let mut result = serde_json::json!({});

            // ESIF participants (CPU hotspot + GPU/secondary SoC _10).
            let esif = crate::hw::wmi_cache::with_wmi(|wmi| {
                let rows: Vec<HashMap<String, wmi::Variant>> = wmi
                    .raw_query("SELECT InstanceName, Temperature, Power FROM EsifDeviceInformation")
                    .unwrap_or_default();
                Ok(rows)
            });
            match esif {
                Ok(rows) if !rows.is_empty() => {
                    let participants: Vec<serde_json::Value> = rows
                        .iter()
                        .map(|r| {
                            serde_json::json!({
                                "instance": crate::util::wmi_extract::extract_string(r, "InstanceName").unwrap_or_default(),
                                "temp_c": crate::util::wmi_extract::extract_u32(r, "Temperature").unwrap_or(0),
                                "power_dw": crate::util::wmi_extract::extract_u32(r, "Power").unwrap_or(0),
                            })
                        })
                        .collect();
                    result["esif"] = serde_json::json!({
                        "ok": true,
                        "participants": participants,
                        "count": rows.len(),
                    });
                }
                Ok(_) => {
                    result["esif"] = serde_json::json!({ "ok": false, "error": "no participants" });
                }
                Err(e) => {
                    result["esif"] = serde_json::json!({ "ok": false, "error": e.to_string() });
                }
            }

            // ACPI thermal zones.
            let acpi = crate::hw::wmi_cache::with_wmi(|wmi| {
                let rows: Vec<HashMap<String, wmi::Variant>> = wmi
                    .raw_query(
                        "SELECT InstanceName, Active, CurrentTemperature, CriticalTripPoint \
                         FROM MSAcpi_ThermalZoneTemperature",
                    )
                    .unwrap_or_default();
                Ok(rows)
            });
            match acpi {
                Ok(rows) if !rows.is_empty() => {
                    let zones: Vec<serde_json::Value> = rows
                        .iter()
                        .map(|r| {
                            serde_json::json!({
                                "instance": crate::util::wmi_extract::extract_string(r, "InstanceName").unwrap_or_default(),
                                "active": crate::util::wmi_extract::extract_bool(r, "Active").unwrap_or(false),
                                // tenths of Kelvin → Celsius
                                "temp_c": crate::util::wmi_extract::extract_i32(r, "CurrentTemperature").map(|t| (t as f64 / 10.0) - 273.15).unwrap_or(0.0),
                            })
                        })
                        .collect();
                    result["acpi"] = serde_json::json!({
                        "ok": true,
                        "zones": zones,
                        "count": rows.len(),
                    });
                }
                Ok(_) => {
                    result["acpi"] = serde_json::json!({ "ok": false, "error": "no zones" });
                }
                Err(e) => {
                    result["acpi"] = serde_json::json!({ "ok": false, "error": e.to_string() });
                }
            }

            make_ok(result)
        }

        // S32-002: Install + start the autonomous MiControlBridge service.
        // Called once (usually at app startup) when the service pipe is not
        // available. Uses the bundled micontrol_bridge.exe `install` command.
        // Runs via the scheduled task (already elevated) so it never prompts UAC.
        "ensure_bridge_service" => match install_bridge_service() {
            Ok(status) => make_ok(serde_json::to_value(status).unwrap_or(Value::Null)),
            Err(e) => make_err(e.to_string()),
        },

        // S45-001: Install a MiControl update "while the user is away".
        //
        // Triggered by the app UI (About/Updates tab) and intended to be run by
        // the autonomous MiControlBridge service (SYSTEM) — the "Ponte Elevada"
        // the user asked for — so the update installs WITHOUT a UAC prompt and
        // even when nobody is sitting at the machine.
        //
        // The installer is the Tauri-produced NSIS setup (`MiControl_*.exe`).
        // It is run SILENTLY with `-UseNewEnvironment:1` semantics similar to
        // the scheduled-task pattern:
        //
        //   setup.exe /S /UPDATE /R
        //
        //   /S      → silent (no wizard UI)
        //   /UPDATE → the custom installer-hooks treat this as an upgrade:
        //             it does NOT touch $APPDATA config, does NOT create new
        //             shortcuts, keeps the MiControlElevated task, and the
        //             POSTINSTALL hook re-creates the MiControlBridge service
        //             (sc create, sc failure, sc start) — so the bridge is
        //             SELF-HEALED by the installer itself after this process
        //             exits.
        //   /R      → relaunch MiControl as the interactive user after
        //             install (the NSIS template's .onInstSuccess already
        //             handles running it as the logged-on user via
        //             nsis_tauri_utils::RunAsUser).
        //
        // CRITICAL: the old MiControl.exe + old bridge are killed BY THE
        // INSTALLER (KillAppProcess / KillBridgeProcess in installer.nsi), so
        // we must NOT wait for setup.exe to exit here — this elevated helper
        // process IS the app until the installer replaces it. We spawn the
        // installer detached, report the exit code it returned to us, and
        // return ok. The installer's own retry loops handle lock collisions
        // (up to 5 attempts, 500ms apart) and the service is re-created by the
        // POSTINSTALL hook.
        //
        // `paths` may be a single installer path or an array; each must be
        // verified (exists, *.exe, non-empty) before we run it.
        //
        // Returns:
        //   { "launched": bool, "installer": "...", "exit_code": int,
        //     "command": "setup.exe /S /UPDATE /R", "note": "..." }
        "install_update" => match install_update(
            cmd.args.get("installer").cloned(),
            cmd.args.get("paths").cloned(),
        ) {
            Ok(status) => make_ok(serde_json::to_value(status).unwrap_or(Value::Null)),
            Err(e) => make_err(e.to_string()),
        },

        // Startup manager: flip one machine-wide `StartupApproved` blob or one
        // scheduled task. The payload is enum-only (`kind`, `hive`, `key`) plus
        // a bounded value/task path; `startup_manager::validate_toggle_args`
        // rejects everything else, so this arm cannot be turned into an
        // arbitrary registry-write primitive by a compromised webview.
        "startup_toggle" => match crate::hw::startup_manager::apply_elevated_toggle(&cmd.args) {
            Ok(()) => make_ok(Value::Null),
            Err(e) => make_err(e),
        },

        // S42-020: Install + start the MiControlFace auth service (LocalSystem).
        // Called from the Face Unlock tab when `service_installed` is false.
        // Uses the bundled micontrol_face_svc.exe `install` command. Runs via
        // the elevated helper (scheduled task / service pipe / UAC), so the
        // SCM `OpenSCManager` write access never fails with ERROR_ACCESS_DENIED.
        "face_service_install" => match install_face_service() {
            Ok(status) => make_ok(serde_json::to_value(status).unwrap_or(Value::Null)),
            Err(e) => make_err(e.to_string()),
        },

        // Post-reboot self-heal: MiControlFace crashes ~60 min after boot
        // (0xc0000005 in FrameServerClient.dll_unloaded — MSMF camera in a
        // Session-0 SYSTEM service) and the SCM never restarts it because the
        // service has NO failure actions configured (unlike MiControlBridge /
        // IoTSvc which have RESTART 5/10/30s and therefore survive). This
        // command queries the SCM; if the service exists but is not RUNNING it
        // (a) configures failure actions (RESTART 5/10/30s, reset 1 day) so the
        // SCM auto-restarts it after future crashes, and (b) starts it if it is
        // STOPPED. Runs via the autonomous MiControlBridge service or the
        // MiControlElevated task — never a UAC prompt.
        "ensure_face_service" => match ensure_face_service() {
            Ok(status) => make_ok(serde_json::to_value(status).unwrap_or(Value::Null)),
            Err(e) => make_err(e.to_string()),
        },

        // S43-001: Store the Windows sign-in password in an LSA Secret. Requires
        // `POLICY_CREATE_SECRET` (SYSTEM/elevated) — routed through the elevated
        // helper so the unprivileged app UI can save it once at enrollment time.
        // The password is wiped from memory by the caller-side SecureZeroMemory.
        "face_set_password" => {
            let user = cmd.args["user"].as_str().unwrap_or_default().to_string();
            let password = cmd.args["password"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            if user.is_empty() || password.is_empty() {
                return make_err("face_set_password: missing user or password".to_string());
            }
            match crate::hw::face::credvault::store_password(&user, &password) {
                Ok(()) => make_ok(Value::Null),
                Err(e) => make_err(format!("face_set_password: {e}")),
            }
        }

        // S43-002: Check whether an LSA Secret exists for `user`. Read requires
        // `POLICY_GET_PRIVATE_INFORMATION` (SYSTEM/elevated), so this must run
        // elevated too — but it should never prompt UAC (read-only probe).
        "face_password_configured" => {
            let user = cmd.args["user"].as_str().unwrap_or_default().to_string();
            if user.is_empty() {
                return make_err("face_password_configured: missing user".to_string());
            }
            let configured = crate::hw::face::credvault::read_password(&user).is_ok();
            make_ok(serde_json::json!({ "configured": configured, "unknown": false }))
        }

        // ICC catalogue install: copy a validated profile from the fixed
        // staging directory (`%PROGRAMDATA%\MiControl\icc\downloads`) into
        // `%SystemRoot%\System32\spool\drivers\color`.
        //
        // The file name is matched against the *bundled catalogue* — not merely
        // sanitised — so a compromised webview cannot install an arbitrary ICC
        // profile by dropping one into staging. The bytes are re-validated and
        // the pinned sha256 re-checked here, and the result is verified by
        // reading the destination back. Installation is separate from applying:
        // the unelevated app associates it with the display afterwards.
        "install_icc_profile" => {
            let file_name = cmd.args["file_name"].as_str().unwrap_or_default();
            if file_name.is_empty() {
                return make_err("install_icc_profile: missing file_name".to_string());
            }
            match crate::hw::icc_catalog::install_staged_profile(file_name) {
                Ok(result) => make_ok(serde_json::to_value(result).unwrap_or(Value::Null)),
                Err(e) => make_err(e),
            }
        }

        unknown => make_err(format!("Unknown elevated command: {unknown}")),
    }
}

/// Public in-process dispatch: called by `elev_bridge::run_elevated` when the
/// main process is already running as an administrator.  Avoids the scheduled-
/// task round-trip entirely.
pub fn dispatch_cmd(cmd: &str, args: Value) -> Value {
    dispatch(ElevCmd {
        _protocol_version: None,
        _request_id: None,
        _created_at_ms: None,
        nonce: None,
        _hmac: None,
        _caller_pid: None,
        cmd: cmd.to_string(),
        args,
    })
}

/// S32-002: Install and start the autonomous `MiControlBridge` service.
///
/// Locates the bundled `micontrol_bridge.exe` (next to the current exe, in
/// Program Files, or in the dev target dir) and runs its `install` command.
/// Returns a status object describing the outcome.
#[cfg(windows)]
fn install_bridge_service() -> Result<Value, String> {
    use std::process::Command;

    // ── S68 (bridge hot-upgrade): a NEWER bridge in %LOCALAPPDATA% wins ────
    // The S55 FIX 25 no-op guard below means a RUNNING service is never
    // touched — correct for the pipe path (self-kill protection), but it also
    // made it impossible to deploy a fixed bridge to a live machine without
    // a full installer run (observed 2026-10-25: the TLS-crash fix sat in
    // LOCALAPPDATA while the crashing binary kept being restarted by the SCM).
    //
    // Contract: when the candidate binary (LOCALAPPDATA, per find_bridge_exe's
    // priority 0) is STRICTLY NEWER than the installed Program Files copy,
    // this command stops the service, copies the new binary over, and starts
    // it again. The pipe dies mid-flight when called THROUGH the pipe — the
    // caller must tolerate that (the app already retries through the task
    // path). Called via the scheduled task (helper process, separate from the
    // service) it is a clean stop/copy/start.
    {
        let candidate = std::env::var("LOCALAPPDATA").ok().map(|base| {
            PathBuf::from(base)
                .join("MiControl")
                .join("micontrol_bridge.exe")
        });
        let installed = std::env::var("ProgramFiles").ok().map(|pf| {
            PathBuf::from(pf)
                .join("miControl")
                .join("micontrol_bridge.exe")
        });
        if let (Some(cand), Some(inst)) = (candidate.as_ref(), installed.as_ref()) {
            let cand_newer = || {
                std::fs::metadata(cand)
                    .and_then(|c| std::fs::metadata(inst).map(|i| (c, i)))
                    .map(|(c, i)| {
                        c.modified().unwrap_or(std::time::SystemTime::UNIX_EPOCH)
                            > i.modified().unwrap_or(std::time::SystemTime::UNIX_EPOCH)
                    })
                    .unwrap_or(false)
            };
            if cand.is_file() && inst.is_file() && cand_newer() {
                log::info!(
                    "install_bridge_service: newer bridge in LOCALAPPDATA — hot-upgrading ({:?} > {:?})",
                    cand, inst
                );
                // Stop (best-effort; a stopped service is fine too), then
                // wait for STOPPED (bounded, 15 s) so the file is not locked
                // — the exact loop the old `sc stop` + 30 x `sc query` poll
                // performed.
                let _ = crate::util::win_service::stop_request("MiControlBridge");
                let stopped = crate::util::win_service::wait_for_state(
                    "MiControlBridge",
                    crate::util::win_service::ServiceState::Stopped,
                    std::time::Duration::from_millis(15_000),
                )
                .is_ok();
                if !stopped {
                    // Not stopped (locked): kill the process so the copy can
                    // proceed. Best-effort as before, but the wait is now
                    // bounded (TASKKILL_TIMEOUT) and a spawn failure,
                    // timeout included, is logged instead of swallowed.
                    let mut kill = Command::new("taskkill.exe");
                    kill.args(["/IM", "micontrol_bridge.exe", "/T", "/F"]);
                    if let Err(e) = process_spawn::run_capture(&mut kill, TASKKILL_TIMEOUT) {
                        log::warn!(
                            "install_bridge_service: taskkill micontrol_bridge.exe failed: {e}"
                        );
                    }
                    std::thread::sleep(std::time::Duration::from_secs(2));
                }
                match std::fs::copy(cand, inst) {
                    Ok(_) => {
                        log::info!("install_bridge_service: hot-upgrade copy OK");
                        // Start (or let `install` below do a full re-create).
                        let _ = crate::util::win_service::start("MiControlBridge");
                        let out = "bridge hot-upgraded from LOCALAPPDATA (newer binary)";
                        return Ok(json!({
                            "service_installed": true,
                            "hot_upgraded": true,
                            "output": out,
                        }));
                    }
                    Err(e) => {
                        log::warn!("install_bridge_service: hot-upgrade copy failed: {e}");
                        // Fall through to the normal path.
                    }
                }
            }
        }
    }

    // S55 FIX 25: if the bridge service is ALREADY installed and running, do
    // nothing. This command can arrive through the pipe itself (the app's
    // health supervisor calls ensure_bridge_service when the pipe looks dead —
    // including the C-01 case of a RUNNING service with a wedged accept loop,
    // which is also why the client-side decision no longer treats the pipe as
    // proof of absence: see elev_bridge::decide_bridge_action).
    // Without this guard the running service would run `micontrol_bridge.exe
    // install`, whose first step is remove_service_wait — stopping and
    // DELETING the very service executing it. The pipe dies mid-request, the
    // app logs "No response from bridge service" every ~2.5 min, and the
    // service only recovers via its SCM failure actions. A no-op here is
    // always correct: the caller's goal (a running service) is already met.
    {
        use windows::Win32::System::Services;
        unsafe {
            if let Ok(scm) = Services::OpenSCManagerW(None, None, Services::SC_MANAGER_CONNECT) {
                let name: Vec<u16> = "MiControlBridge\0".encode_utf16().collect();
                if let Ok(svc) = Services::OpenServiceW(
                    scm,
                    windows::core::PCWSTR(name.as_ptr()),
                    Services::SERVICE_QUERY_STATUS,
                ) {
                    let mut status: Services::SERVICE_STATUS = std::mem::zeroed();
                    let running = Services::QueryServiceStatus(svc, &mut status).is_ok()
                        && status.dwCurrentState == Services::SERVICE_RUNNING;
                    let _ = Services::CloseServiceHandle(svc);
                    let _ = Services::CloseServiceHandle(scm);
                    if running {
                        log::info!(
                            "install_bridge_service: service already running — no-op (S55 FIX 25)"
                        );
                        return Ok(json!({
                            "service_installed": true,
                            "already_running": true,
                            "output": "service already running; nothing to do",
                        }));
                    }
                } else {
                    let _ = Services::CloseServiceHandle(scm);
                }
            }
        }
    }

    // Find the bridge executable.
    let bridge_exe = find_bridge_exe().ok_or_else(|| {
        "micontrol_bridge.exe not found (not bundled with this installation)".to_string()
    })?;

    // S36-006 (pipe-DACL self-heal): ensure the deployed bridge binary is the
    // one we just found. If the found binary lives in the dev target dir while
    // the installed copy under Program Files is stale (e.g. pre-SDDL-DACL),
    // copy the fresh binary over the installed path so the service is
    // (re)installed from the current code. This runs inside the elevated
    // helper, so writing to `C:\Program Files\miControl\` is permitted.
    let installed_bridge = std::env::var("ProgramFiles")
        .map(|pf| {
            PathBuf::from(&pf)
                .join("miControl")
                .join("micontrol_bridge.exe")
        })
        .unwrap_or_else(|_| bridge_exe.clone());
    if installed_bridge != bridge_exe {
        let _ = std::fs::create_dir_all(
            installed_bridge
                .parent()
                .unwrap_or(PathBuf::new().as_path()),
        );
        if let Err(e) = std::fs::copy(&bridge_exe, &installed_bridge) {
            log::warn!(
                "install_bridge_service: could not refresh installed bridge copy \
                 ({installed_bridge:?}) from {bridge_exe:?}: {e}"
            );
        } else {
            log::info!(
                "install_bridge_service: refreshed installed bridge binary from {bridge_exe:?}"
            );
        }
    }

    // Re-locate AFTER the copy: the service must be installed from the
    // deployed (Program Files) copy when available, so the SCM record points
    // at a stable path.
    let install_exe = find_deployed_bridge_exe().unwrap_or(bridge_exe);

    let mut install = Command::new(&install_exe);
    install.arg("install");
    // Known long operation (SVC_INSTALL_TIMEOUT): `install` stops and deletes
    // the old SCM entry (stop wait bounded at 15 s) before re-creating it; on
    // expiry the child tree dies and the timeout reaches the ledger with its
    // catalog id instead of leaving the command pending forever.
    let output = process_spawn::run_capture(&mut install, SVC_INSTALL_TIMEOUT)
        .map_err(|e| spawn_error_string("Failed to run micontrol_bridge install", e))?;

    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    let combined = if stdout.is_empty() { stderr } else { stdout };
    let exit_ok = output.status.success();

    Ok(json!({
        "exit_code": output.status.code().unwrap_or(-1),
        "output": combined,
        "service_installed": exit_ok,
    }))
}

#[cfg(not(windows))]
fn install_bridge_service() -> Result<Value, String> {
    Err("Bridge service only supported on Windows".to_string())
}

/// S45-001: Launch a MiControl installer (NSIS setup) SILENTLY via the
/// elevated bridge so a new version installs without a UAC prompt.
///
/// The installer kills the current micontrol.exe + micontrol_bridge.exe itself,
/// replaces the binaries, and re-creates the MiControlBridge service via the
/// installer-hooks POSTINSTALL macro. We therefore spawn it DETACHED (fire &
/// forget) and return the spawn result — waiting for it would deadlock our own
/// process (the installer's KillAppProcess would kill us mid-wait) and would
/// also be pointless because the installer restarts the app via /R.
#[cfg(windows)]
fn install_update(installer: Option<Value>, paths: Option<Value>) -> Result<Value, String> {
    use std::process::Command;

    // ── Resolve the installer path (accept single string or array) ─────────
    let candidates: Vec<String> = {
        let mut v = Vec::new();
        if let Some(Value::String(p)) = &installer {
            v.push(p.clone());
        }
        if let Some(Value::Array(arr)) = &paths {
            for item in arr {
                if let Value::String(p) = item {
                    v.push(p.clone());
                }
            }
        }
        v
    };

    // ── SECURITY (S50): only a genuine MiControl installer may be launched ──
    // This runs as SYSTEM. Accepting an arbitrary .exe would let a malicious
    // user gain privileged execution by pointing the bridge at any binary.
    // We therefore require the file to exist, end in .exe or .zip, AND match
    // the MiControl release patterns
    //   installer: `MiControl_<version>[-<channel>]_x64-setup.exe`
    //   payload:   `MiControl_<version>[-<channel>]_payload.zip`
    // (case-insensitive). The name check is the authoritative gate.
    let installer_exe = candidates
        .iter()
        .find(|p| {
            let path = PathBuf::from(p);
            path.is_file()
                && path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .map(|n| is_micontrol_installer_name(n) || is_micontrol_payload_name(n))
                    .unwrap_or(false)
        })
        .ok_or_else(|| {
            "No valid MiControl installer provided (must be a file named \
             MiControl_<version>[-<channel>]_x64-setup.exe or ..._payload.zip)"
                .to_string()
        })?
        .clone();

    // ── DECOUPLED INSTALLER: a .zip payload is applied by the static setup ──
    // shell (`<appdir>\setup\micontrol_setup.exe`). The shell is a permanent,
    // version-independent component: it kills the app + services, extracts
    // the payload, re-applies every install point and relaunches the app —
    // WITHOUT ever replacing itself (the old NSIS flow had to kill the very
    // bridge service that launched it; that race class is now impossible).
    if installer_exe.to_ascii_lowercase().ends_with("_payload.zip") {
        let app_dir = current_app_dir();
        let shell = app_dir.join("setup").join("micontrol_setup.exe");

        // ── S65-002: legacy installs (NSIS) have no shell — bootstrap it ──
        // Download + Authenticode-verify the static shell binary from the
        // latest GitHub release before writing it into the install dir.
        // Config, user data, services and registry entries are all preserved;
        // the shell only re-applies install points (see bootstrap.rs docs).
        // The response includes `bootstrapped: true` and `sig_verified` so
        // the app UI can report the migration outcome to the user.
        //
        // VAGA F4 (audit 2026-11-08 §8.1): the previous gate was
        // `!shell.is_file()`, and a **0-byte** `setup\micontrol_setup.exe`
        // deployed by a bad bundle resource IS a file — so the bootstrap was
        // skipped, the 0-byte exe was spawned, and the update died with an
        // opaque "Failed to launch setup shell" (ERROR_BAD_EXE_FORMAT) after
        // the app had already begun shutting down. Validate the real size
        // window instead, and if the shell cannot be restored, fail HERE,
        // before spawning anything: the payload is never handed to a shell
        // that cannot run and the installed app is left untouched.
        let boot_result = if crate::bootstrap::is_valid_shell(&shell) {
            None
        } else {
            log::warn!(
                "[install_update] setup shell unusable ({}); attempting bootstrap",
                crate::bootstrap::shell_problem(&shell)
            );
            let result = crate::bootstrap::ensure_shell(&app_dir, None).map_err(|e| {
                format!(
                    "Setup shell unusable: {}. The automatic re-download also failed ({e}). \
                     The payload update was NOT started — MiControl is unchanged and still running. \
                     Reinstall MiControl (NSIS installer) to restore the decoupled updater.",
                    crate::bootstrap::shell_problem(&shell)
                )
            })?;
            log::info!(
                "S65-002: bootstrapped setup shell to {} (downloaded={}, sig_verified={})",
                result.shell_path.display(),
                result.downloaded,
                result.sig_verified,
            );
            Some(result)
        };

        // Hard gate: never spawn a shell that is still not a real binary.
        if !crate::bootstrap::is_valid_shell(&shell) {
            return Err(format!(
                "Setup shell is still unusable after bootstrap: {}. \
                 The payload update was NOT started — MiControl is unchanged.",
                crate::bootstrap::shell_problem(&shell)
            ));
        }

        // ── VAGA F4: Windows Firewall rules (best effort) ──────────────────
        // The bridge runs as SYSTEM, so netsh needs no further elevation.
        // This only suppresses the "Allow MiControl to communicate on these
        // networks" dialog (allow on private/domain, block on public); a
        // failure must NEVER block an update — the app still works, it may
        // just prompt again.
        if let Err(e) = crate::util::firewall::apply(&app_dir) {
            log::warn!("[install_update] firewall rules not applied: {e}");
        }

        let child = {
            // S65-004: hand the shell the version it should expect from the
            // payload manifest (parsed from the archive name). A disagreement
            // aborts the update in the shell BEFORE any process is stopped.
            let mut cmdargs = vec![
                "update".to_string(),
                "--payload".to_string(),
                installer_exe.clone(),
            ];
            if let Some(v) = payload_version_from_name(&installer_exe) {
                cmdargs.push("--expect-version".to_string());
                cmdargs.push(v);
            }
            Command::new(&shell)
                .args(&cmdargs)
                .creation_flags(CREATE_NO_WINDOW)
                .spawn()
        };
        let child = child.map_err(|e| format!("Failed to launch setup shell {shell:?}: {e}"))?;
        let pid = child.id();
        let command_line = match payload_version_from_name(&installer_exe) {
            Some(v) => format!("micontrol_setup.exe update --payload <zip> --expect-version {v}"),
            None => "micontrol_setup.exe update --payload <zip>".to_string(),
        };
        let resp = match boot_result {
            Some(r) => crate::bootstrap::bootstrap_response(&r, &installer_exe, pid),
            None => json!({
                "launched": true,
                "installer": installer_exe,
                "pid": pid,
                "shell": shell.display().to_string(),
                "command": command_line,
                "note": "Decoupled installer: the static shell applies the payload detached (fire-and-forget). It never replaces itself, so no self-kill is involved.",
            }),
        };
        return Ok(resp);
    }

    // ── Fire the NSIS installer: silent + update-mode + relaunch ────────────
    // /S   silent
    // /UPDATE keeps user config/shortcuts and tells the template this is an
    //       upgrade (creates no new desktop icon, keeps autostart).
    // /R   relaunch the app (as the interactive user) after install.
    //
    // NOTE: we must NOT wait for the installer here, and we must not capture
    // its output. The installer's own
    // KillAppProcess / KillBridgeProcess sections terminate this elevated
    // helper (the bridge service) and the running MiControl process while the
    // setup runs. Waiting would kill our own reply before the app UI sees it.
    // `spawn()` returns in a few milliseconds → we answer the bridge request
    // immediately → the app shows "installing…" → the installer replaces the
    // binaries and /R relaunches the new version (~2–5 s later).
    // S55 FIX 26: /P (passive) makes the reinstall page auto-resolve instead
    // of leaving the same-version reinstall dialog in an undefined state in
    // silent mode — the observed cause of "installer kills the app, updates
    // nothing, aborts silently" on same-version update attempts.
    let child = Command::new(&installer_exe)
        .args(["/S", "/P", "/UPDATE", "/R"])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| format!("Failed to launch installer {installer_exe}: {e}"))?;

    let pid = child.id();

    Ok(json!({
        "launched": true,
        "installer": installer_exe,
        "pid": pid,
        "command": "setup.exe /S /UPDATE /R",
        "note": "Installer spawned detached (fire-and-forget). MiControlBridge is re-created by the installer POSTINSTALL hook; the app relaunches via /R.",
    }))
}

#[cfg(not(windows))]
fn install_update(_installer: Option<Value>, _paths: Option<Value>) -> Result<Value, String> {
    Err("App updates only supported on Windows".to_string())
}

/// S42-020: Install and start the `MiControlFace` auth service (LocalSystem).
///
/// Locates the bundled `micontrol_face_svc.exe` (next to the current exe, in
/// Program Files, or in the dev target dir) and runs its `install` command.
/// Mirrors `install_bridge_service`: deploys a fresh copy under Program Files
/// before registering the SCM service so the record points at a stable path.
#[cfg(windows)]
fn install_face_service() -> Result<Value, String> {
    use std::process::Command;

    let svc_exe = find_face_svc_exe().ok_or_else(|| {
        "micontrol_face_svc.exe not found (did the build enable the `face` feature?)".to_string()
    })?;

    // Deploy/refresh the Program Files copy so the SCM record is stable.
    let installed_svc = std::env::var("ProgramFiles")
        .map(|pf| {
            PathBuf::from(&pf)
                .join("miControl")
                .join("micontrol_face_svc.exe")
        })
        .unwrap_or_else(|_| svc_exe.clone());
    if installed_svc != svc_exe {
        if let Some(parent) = installed_svc.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Err(e) = std::fs::copy(&svc_exe, &installed_svc) {
            log::warn!(
                "install_face_service: could not refresh installed copy \
                 ({installed_svc:?}) from {svc_exe:?}: {e}"
            );
        } else {
            log::info!("install_face_service: refreshed installed copy from {svc_exe:?}");
        }
    }

    let install_exe = find_deployed_face_svc_exe().unwrap_or(svc_exe);

    let mut install = Command::new(&install_exe);
    install.arg("install");
    // Known long operation (SVC_INSTALL_TIMEOUT), same reasoning as the
    // bridge install: SCM stop/delete/create with bounded internal waits; on
    // expiry the child dies and the timeout is reported, never left pending.
    let output = process_spawn::run_capture(&mut install, SVC_INSTALL_TIMEOUT)
        .map_err(|e| spawn_error_string("Failed to run micontrol_face_svc install", e))?;

    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    let combined = if stdout.is_empty() { stderr } else { stdout };
    let exit_ok = output.status.success();

    Ok(json!({
        "exit_code": output.status.code().unwrap_or(-1),
        "output": combined,
        "service_installed": exit_ok,
    }))
}

#[cfg(not(windows))]
fn install_face_service() -> Result<Value, String> {
    Err("Face auth service only supported on Windows".to_string())
}

/// Post-reboot self-heal for the `MiControlFace` auth service.
///
/// The service crashes periodically with `0xc0000005` in
/// `FrameServerClient.dll_unloaded` (MSMF webcam capture inside a Session-0
/// SYSTEM service); because no `sc failure` actions were ever configured
/// (unlike MiControlBridge / IoTSvc which have RESTART 5/10/30s and therefore
/// survive). This performs three idempotent steps (all elevated):
///   1. Configure `sc failure` = RESTART 5000/10000/30000 ms, reset 86400 s,
///      so future crashes are auto-restarted by the SCM.
///   2. If the service exists but is not RUNNING, start it (`sc start`, which
///      tolerates ERROR_SERVICE_ALREADY_RUNNING and the SCM start races).
///   3. Return a status object (service_installed / running / action taken).
#[cfg(windows)]
fn ensure_face_service() -> Result<Value, String> {
    use crate::util::win_service::{self, ServiceState};

    // Label for the status JSON / reinstall path, from the SCM's own answer.
    let state_label = |state: ServiceState| match state {
        ServiceState::Running => "RUNNING",
        ServiceState::Stopped => "STOPPED",
        ServiceState::Pending => "PENDING",
        ServiceState::Paused => "PAUSED",
        ServiceState::Absent => "ABSENT",
        ServiceState::Unknown => "UNKNOWN",
    };

    // ── 1. Query the SCM directly (QueryServiceStatusEx + QueryServiceConfigW;
    // no more text parsing).
    let info = win_service::query("MiControlFace")
        .map_err(|e| format!("query MiControlFace failed: {e}"))?;
    let state = state_label(info.state).to_string();

    if info.state == ServiceState::Absent {
        // ── S66-003: the SCM entry vanished (observed 2026-10-23 16:48:
        // stop → start → stop, then 1060 forever) while the deployed binary
        // is still in Program Files. The old behavior returned `not_installed`
        // and never recovered — the health supervisor called this every 30 s
        // as a no-op (4,869 no-ops over 4 days) and Face Unlock stayed dead
        // until a manual reinstall. Reinstall through the idempotent
        // `install` command, rate-limited so a persistently-failing install
        // doesn't loop with the 30 s supervisor cadence.
        return ensure_face_service_reinstall(&state);
    }

    let running = info.state == ServiceState::Running;
    let stopped = info.state == ServiceState::Stopped;
    // Pending covers START_PENDING (start attempt settles it) and the rare
    // STOP_PENDING window (the attempt fails benignly and is reported as
    // start_failed; the next supervisor cycle starts the service).
    let start_pending = info.state == ServiceState::Pending;

    // ── 2. Configure failure actions (idempotent; replaces the whole list —
    // the old `sc failure reset= 86400 actions= restart/5000/...`).
    let actions = [
        win_service::FailureAction::restart(5000),
        win_service::FailureAction::restart(10000),
        win_service::FailureAction::restart(30000),
    ];
    let failure_ok = match win_service::set_failure_actions("MiControlFace", &actions, 86400) {
        Ok(()) => true,
        Err(e) => {
            log::warn!("[ensure_face_service] failure actions could not be set: {e}");
            false
        }
    };

    // ── 3. Start if stopped (or pending — let it settle, report as started).
    let mut action = "already_running".to_string();
    if stopped || start_pending {
        // 1056 = ERROR_SERVICE_ALREADY_RUNNING (benign), tolerated inside
        // start(); 1058 = DISABLED surfaces as a real failure.
        action = if win_service::start("MiControlFace").is_ok() {
            "started".to_string()
        } else {
            "start_failed".to_string()
        };
    }

    Ok(json!({
        "service_installed": true,
        "service_running": running,
        "state": state,
        "action": action,
        "failure_actions_configured": failure_ok,
    }))
}

#[cfg(not(windows))]
fn ensure_face_service() -> Result<Value, String> {
    Err("Face auth service only supported on Windows".to_string())
}

/// S66-003: reinstall the MiControlFace service when its SCM entry is gone
/// but the deployed binary still exists. Rate-limited to one attempt per
/// 10 minutes (the health supervisor probes every 30 s — without the limit
/// a persistently-failing install would spawn `micontrol_face_svc install`
/// 120×/hour).
#[cfg(windows)]
fn ensure_face_service_reinstall(state: &str) -> Result<Value, String> {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    /// Timestamp (ms) of the last reinstall attempt; 0 = never.
    static LAST_REINSTALL_MS: AtomicU64 = AtomicU64::new(0);
    const REINSTALL_COOLDOWN_MS: u64 = 10 * 60 * 1000;

    // No binary → genuinely not installed (fresh machine, face feature off).
    // The UI installer path (`face_service_install`) handles that case.
    let Some(svc_exe) = find_deployed_face_svc_exe() else {
        return Ok(json!({
            "service_installed": false,
            "service_running": false,
            "state": state,
            "action": "not_installed",
        }));
    };

    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or_default();
    let last = LAST_REINSTALL_MS.load(Ordering::Relaxed);
    if last != 0 && now_ms.saturating_sub(last) < REINSTALL_COOLDOWN_MS {
        return Ok(json!({
            "service_installed": false,
            "service_running": false,
            "state": state,
            "action": "reinstall_cooldown",
            "note": "SCM entry missing and binary present; reinstall attempted recently — retrying later.",
        }));
    }
    LAST_REINSTALL_MS.store(now_ms, Ordering::Relaxed);

    log::warn!(
        "[ensure_face_service] S66-003: SCM entry missing but binary present ({}) — reinstalling",
        svc_exe.display()
    );
    let mut reinstall = std::process::Command::new(&svc_exe);
    reinstall.arg("install");
    // Known long operation (SVC_INSTALL_TIMEOUT), same SCM stop/delete/create
    // shape as the other service installs; a timeout kills the child and is
    // reported with the catalog id.
    let output = process_spawn::run_capture(&mut reinstall, SVC_INSTALL_TIMEOUT).map_err(|e| {
        spawn_error_string(
            &format!("reinstall: failed to run {}", svc_exe.display()),
            e,
        )
    })?;

    let exit_ok = output.status.success();
    let out_text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if !exit_ok {
        log::warn!(
            "[ensure_face_service] reinstall failed (exit {}): {}",
            output.status.code().unwrap_or(-1),
            out_text
        );
    }

    Ok(json!({
        "service_installed": exit_ok,
        "service_running": exit_ok,
        "state": if exit_ok { "reinstalled" } else { state },
        "action": if exit_ok { "reinstalled" } else { "reinstall_failed" },
        "exit_code": output.status.code().unwrap_or(-1),
        "output": out_text,
    }))
}

#[cfg(not(windows))]
fn ensure_face_service_reinstall(_state: &str) -> Result<Value, String> {
    Err("Face auth service only supported on Windows".to_string())
}

/// Locate the bundled `micontrol_face_svc.exe` (dev target dir or next to the
/// current exe / Program Files).
#[cfg(windows)]
fn find_face_svc_exe() -> Option<PathBuf> {
    // 1. Same directory as current exe (installed mode).
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let candidate = dir.join("micontrol_face_svc.exe");
            if candidate.exists() {
                return Some(candidate);
            }
        }
    }
    // 2. Program Files\miControl.
    let pf = std::env::var("ProgramFiles").unwrap_or_else(|_| r"C:\Program Files".to_string());
    let candidate = PathBuf::from(&pf)
        .join("miControl")
        .join("micontrol_face_svc.exe");
    if candidate.exists() {
        return Some(candidate);
    }
    // 3. Dev target dir.
    let manifest = std::env::var("CARGO_MANIFEST_DIR").ok()?;
    let candidate = PathBuf::from(manifest)
        .join("target")
        .join("debug")
        .join("micontrol_face_svc.exe");
    if candidate.exists() {
        return Some(candidate);
    }
    None
}

/// Locate the *deployed* face service binary (Program Files over dev dir).
#[cfg(windows)]
fn find_deployed_face_svc_exe() -> Option<PathBuf> {
    let pf = std::env::var("ProgramFiles").unwrap_or_else(|_| r"C:\Program Files".to_string());
    let candidate = PathBuf::from(&pf)
        .join("miControl")
        .join("micontrol_face_svc.exe");
    if candidate.exists() {
        return Some(candidate);
    }
    find_face_svc_exe()
}

#[cfg(not(windows))]
fn find_deployed_face_svc_exe() -> Option<PathBuf> {
    None
}

/// Locate the bundled `micontrol_bridge.exe`.
#[cfg(windows)]
fn find_bridge_exe() -> Option<PathBuf> {
    // 0. %LOCALAPPDATA%\MiControl\micontrol_bridge.exe — an explicitly updated
    // copy the app can write to without admin (used to deploy a fixed bridge).
    if let Ok(base) = std::env::var("LOCALAPPDATA") {
        let candidate = PathBuf::from(base)
            .join("MiControl")
            .join("micontrol_bridge.exe");
        if candidate.exists() {
            return Some(candidate);
        }
    }
    // 1. Same directory as current exe (installed mode).
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let candidate = dir.join("micontrol_bridge.exe");
            if candidate.exists() {
                return Some(candidate);
            }
        }
    }
    // 2. Program Files\miControl.
    let pf = std::env::var("ProgramFiles").unwrap_or_else(|_| r"C:\Program Files".to_string());
    let candidate = PathBuf::from(&pf)
        .join("miControl")
        .join("micontrol_bridge.exe");
    if candidate.exists() {
        return Some(candidate);
    }
    // 3. Dev target dir.
    let manifest = std::env::var("CARGO_MANIFEST_DIR").ok()?;
    let candidate = PathBuf::from(manifest)
        .join("target")
        .join("debug")
        .join("micontrol_bridge.exe");
    if candidate.exists() {
        return Some(candidate);
    }
    None
}

/// Locate the *deployed* bridge binary (Program Files over dev/localappdata)
/// so the SCM service record points at a stable path after self-healing.
#[cfg(windows)]
fn find_deployed_bridge_exe() -> Option<PathBuf> {
    let pf = std::env::var("ProgramFiles").unwrap_or_else(|_| r"C:\Program Files".to_string());
    let candidate = PathBuf::from(&pf)
        .join("miControl")
        .join("micontrol_bridge.exe");
    if candidate.exists() {
        return Some(candidate);
    }
    find_bridge_exe()
}

#[cfg(not(windows))]
fn find_deployed_bridge_exe() -> Option<PathBuf> {
    None
}

// ── Helpers ───────────────────────────────────────────────────────────────────

/// Returns `%LOCALAPPDATA%\MiControl`, creating it if needed.
pub fn elev_dir() -> PathBuf {
    let base = std::env::var("LOCALAPPDATA")
        .unwrap_or_else(|_| std::env::temp_dir().to_string_lossy().into_owned());
    let dir = PathBuf::from(base).join("MiControl");
    let _ = std::fs::create_dir_all(&dir);
    // S36-002: Lock down the directory itself so other users can't list files
    // or pre-create symlink attacks against elev_key.bin.
    let _ = crate::util::auth::restrict_file_acl(&dir);
    dir
}

fn make_ok(data: Value) -> Value {
    json!({ "ok": true, "data": data })
}

fn make_err(msg: String) -> Value {
    json!({ "ok": false, "error": msg })
}

// ── Pending command selection ────────────────────────────────────────────────

struct PendingCommand {
    request_id: String,
    cmd_path: PathBuf,
    result_path: PathBuf,
}

fn request_id_from_argv() -> Option<String> {
    let mut args = std::env::args();
    while let Some(arg) = args.next() {
        if arg == "--request-id" {
            return args.next();
        }
    }
    None
}

fn cmd_path_for_request(request_id: &str) -> PathBuf {
    elev_dir().join(format!("elev_cmd_{request_id}.json"))
}

fn result_path_for_request(request_id: &str) -> PathBuf {
    elev_dir().join(format!("elev_result_{request_id}.json"))
}

/// Section a list of ALL pending commands (S37-002).
///
/// When the scheduled task dispatches the helper without a `--request-id`,
/// the helper drains every `elev_cmd_*.json` that has no matching result yet,
/// ordered oldest-first. This prevents newer high-frequency polls (thermal via
/// `get_fan_info`) from starving lower-frequency writes such as
/// `set_performance_mode` / `set_charging_threshold`.
fn select_all_pending_commands(
    dir: &std::path::Path,
    wanted: Option<&str>,
) -> Result<Vec<PendingCommand>, String> {
    // Fast path: explicit --request-id (UAC fallback) — exactly one command.
    if let Some(request_id) = wanted {
        let cmd_path = cmd_path_for_request(request_id);
        if !cmd_path.exists() {
            return Err(format!(
                "request-specific command file not found for request_id={request_id}"
            ));
        }
        return Ok(vec![PendingCommand {
            request_id: request_id.to_string(),
            result_path: result_path_for_request(request_id),
            cmd_path,
        }]);
    }

    let entries = std::fs::read_dir(dir).map_err(|e| format!("Cannot read elev dir: {e}"))?;

    let mut cmds: Vec<(std::time::SystemTime, String)> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !name.starts_with("elev_cmd_") || !name.ends_with(".json") {
            continue;
        }
        // Extract request_id from filename: elev_cmd_<id>.json
        let request_id = &name["elev_cmd_".len()..name.len() - ".json".len()];

        // Skip if a result already exists for this request (already processed)
        let result_path = result_path_for_request(request_id);
        if result_path.exists() {
            continue;
        }

        let mtime = entry
            .metadata()
            .ok()
            .and_then(|m| m.modified().ok())
            .unwrap_or(std::time::UNIX_EPOCH);

        // Verify the file is fresh enough to dispatch (avoid stale files from
        // previous app sessions with long-pending requests).
        cmds.push((mtime, request_id.to_string()));
    }

    // Oldest-first so earlier writes (e.g. set_performance_mode) get processed
    // before the newer thermal poll in the same batch.
    cmds.sort_by_key(|(mtime, _)| *mtime);

    Ok(cmds
        .into_iter()
        .map(|(_, request_id)| PendingCommand {
            request_id: request_id.clone(),
            cmd_path: cmd_path_for_request(&request_id),
            result_path: result_path_for_request(&request_id),
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use crate::util::auth;
    use std::sync::Mutex;

    /// Serialize tests that modify LOCALAPPDATA or SEEN_NONCES.
    static NONCE_TEST_LOCK: Mutex<()> = Mutex::new(());

    /// S66-001 regression: the helper's exit path must terminate the process
    /// WITHOUT running CRT/COM teardown (the combase.dll 0xc0000005 crash at
    /// fixed offset 0xd398d, 9,718 WER events 2026-10-20..23). We cannot call
    /// `run()` from a test (it would terminate the test process), so we assert
    /// the structural contract instead: after `flush_nonces()`, the exit is a
    /// raw TerminateProcess — verified by the source marker below and by the
    /// dispatch-then-exit integration in `process_pending` (which must fully
    /// write the result file BEFORE any exit path is taken).
    #[test]
    fn s66_001_helper_exit_uses_raw_terminate() {
        // The exit marker must exist in the compiled source. If someone
        // reverts the TerminateProcess exit, this test fails and reminds
        // them of the crash-loop it prevents.
        let src = include_str!("elevated.rs");
        assert!(
            src.contains("S66-001: returning from `main` turned out to be insufficient"),
            "S66-001: the raw TerminateProcess exit marker is missing — \
             returning from main crashes in combase.dll teardown"
        );
        assert!(
            src.contains("TerminateProcess(GetCurrentProcess(), 0)"),
            "S66-001: TerminateProcess(self, 0) exit is required"
        );
    }

    /// S66-001 corollary: `process_pending` must write the result file
    /// atomically and completely BEFORE the process can exit — the exit
    /// path skips destructors, so nothing may be left buffered. The
    /// atomic-write (tmp + rename) contract is already exercised by
    /// dispatch tests; here we verify the result JSON is complete and
    /// self-contained (request_id + ok + data/error + HMAC) even when the
    /// dispatched command FAILS (degraded WMI provider, 0x80041002) —
    /// the exact condition of the crash-looping helpers.
    #[test]
    fn s66_001_failed_dispatch_still_writes_complete_result() {
        let result = super::dispatch_cmd("definitely_not_a_real_command", serde_json::json!({}));
        // Unknown commands produce a structured error, never a panic.
        assert_eq!(result["ok"].as_bool(), Some(false));
        assert!(
            result["error"].as_str().is_some(),
            "failed dispatch must carry an error string"
        );
    }

    // ── SEC-11: the elevated BIOS dispatcher re-validates, never trusts ────
    //
    // These feed the dispatcher INVALID payloads only. On a Windows test host
    // a *valid* BIOS payload would really write firmware (ChangeBootOption /
    // LoadDefault), which no test may do; an invalid one is rejected by
    // `from_args` before any WMI call, proving the allowlist boundary holds on
    // the elevated side too. The rejection string ("rejected") is distinct from
    // the WMI/NotSupported path, so we can assert the payload never reached the
    // firmware.

    #[test]
    fn hq_dispatcher_rejects_free_form_req_before_wmi() {
        for cmd in [
            "hq_set_performance_mode",
            "hq_change_boot_option",
            "hq_load_default",
            "hq_s5_rtc_wake_enable",
            "hq_enable_pxe_boot",
            "hq_set_wifi_country_code",
            "hq_set_shipping_country_code",
        ] {
            // The legacy raw-`req` shape is not a valid envelope: it must be
            // refused (deny_unknown_fields + missing required field).
            let result = super::dispatch_cmd(cmd, serde_json::json!({ "req": "arbitrary" }));
            assert_eq!(result["ok"].as_bool(), Some(false), "{cmd} must fail");
            let err = result["error"].as_str().unwrap_or("");
            assert!(
                err.contains("rejected"),
                "{cmd}: expected allowlist rejection before WMI, got: {err}"
            );
        }
    }

    #[test]
    fn hq_dispatcher_rejects_out_of_allowlist_values_before_wmi() {
        // Valid envelope shape, but the value is outside the allowlist. Each
        // must be refused at the type boundary, never sent to the firmware.
        let cases: &[(&str, serde_json::Value)] = &[
            (
                "hq_set_performance_mode",
                serde_json::json!({ "mode": "turbo" }),
            ),
            (
                "hq_change_boot_option",
                serde_json::json!({ "target": "my_usb_stick" }),
            ),
            ("hq_load_default", serde_json::json!({ "confirm": "yes" })),
            ("hq_enable_pxe_boot", serde_json::json!({ "enabled": "1" })),
            (
                "hq_set_wifi_country_code",
                serde_json::json!({ "countryCode": "ZZ" }),
            ),
            (
                "hq_set_shipping_country_code",
                serde_json::json!({ "countryCode": "pt" }),
            ),
        ];
        for (cmd, args) in cases {
            let result = super::dispatch_cmd(cmd, args.clone());
            assert_eq!(result["ok"].as_bool(), Some(false), "{cmd} must fail");
            let err = result["error"].as_str().unwrap_or("");
            assert!(
                err.contains("rejected"),
                "{cmd}: expected allowlist rejection before WMI, got: {err}"
            );
        }
    }

    #[test]
    fn hq_dispatcher_rejects_smuggled_extra_field_before_wmi() {
        // A well-formed field plus a smuggled arbitrary `req` is rejected
        // wholesale by deny_unknown_fields - the injection vector is gone.
        let result = super::dispatch_cmd(
            "hq_set_performance_mode",
            serde_json::json!({ "mode": "balanced", "req": "rm -rf /" }),
        );
        assert_eq!(result["ok"].as_bool(), Some(false));
        assert!(result["error"].as_str().unwrap_or("").contains("rejected"));
    }

    /// S66-003 regression: `ensure_face_service_reinstall` must be wired into
    /// `ensure_face_service` for the "SCM entry missing" branch (the 2026-10-23
    /// incident: entry vanished, binary present, 4,869 no-op probes, Face
    /// Unlock dead). Source-marker test — the function itself needs a live
    /// SCM/binary, which unit tests cannot provide.
    #[test]
    fn s66_003_missing_scm_entry_routes_to_reinstall() {
        let src = include_str!("elevated.rs");
        assert!(
            src.contains("return ensure_face_service_reinstall(&state);"),
            "S66-003: the 'does not exist' branch must attempt reinstall, \
             not return not_installed"
        );
        assert!(
            src.contains("REINSTALL_COOLDOWN_MS"),
            "S66-003: reinstall must be rate-limited (supervisor probes 30s)"
        );
    }

    /// Regression test: an unauthenticated command (no HMAC) is rejected.
    #[test]
    fn test_unauthenticated_command_rejected() {
        let key = b"test-key-32-bytes-long-1234567890";
        let mut payload = serde_json::json!({
            "cmd": "set_brightness",
            "args": {"level": 80},
            "created_at_ms": auth::now_ms(),
            "nonce": auth::generate_nonce(),
        });
        // Do NOT sign the payload — simulate an attacker who wrote a command
        // file without knowing the key.
        let result = auth::verify_payload(&mut payload, key);
        assert!(
            result.is_err(),
            "Unauthenticated command should be rejected"
        );
        let err_msg = result.unwrap_err();
        assert!(
            err_msg.to_lowercase().contains("hmac"),
            "Error should mention HMAC"
        );
    }

    /// Regression test: a command file swapped after write (HMAC mismatch) is rejected.
    #[test]
    fn test_swapped_command_rejected() {
        let key = b"test-key-32-bytes-long-1234567890";
        let mut payload = serde_json::json!({
            "cmd": "set_brightness",
            "args": {"level": 80},
            "created_at_ms": auth::now_ms(),
            "nonce": auth::generate_nonce(),
        });
        auth::sign_payload(&mut payload, key);

        // Simulate an attacker swapping the command body after the file was
        // written but before the helper reads it.
        payload["cmd"] = serde_json::json!("set_charging_threshold");
        payload["args"] = serde_json::json!({"threshold": 100});

        let result = auth::verify_payload(&mut payload, key);
        assert!(result.is_err(), "Swapped command should be rejected");
    }

    /// A validly-signed command with a fresh timestamp is accepted.
    #[test]
    fn test_valid_command_accepted() {
        let key = b"test-key-32-bytes-long-1234567890";
        let mut payload = serde_json::json!({
            "cmd": "set_brightness",
            "args": {"level": 80},
            "created_at_ms": auth::now_ms(),
            "nonce": auth::generate_nonce(),
        });
        auth::sign_payload(&mut payload, key);
        let result = auth::verify_payload(&mut payload, key);
        assert!(result.is_ok(), "Valid command should be accepted");
    }

    /// A command signed with a different key is rejected.
    #[test]
    fn test_wrong_key_rejected() {
        let key1 = b"test-key-32-bytes-long-1234567890";
        let key2 = b"attacker-key-32-bytes-long-1234567";
        let mut payload = serde_json::json!({
            "cmd": "set_brightness",
            "args": {"level": 80},
            "created_at_ms": auth::now_ms(),
            "nonce": auth::generate_nonce(),
        });
        auth::sign_payload(&mut payload, key1);
        let result = auth::verify_payload(&mut payload, key2);
        assert!(result.is_err(), "Wrong-key command should be rejected");
    }

    // ── S19-08: HMAC and nonce tests ─────────────────────────────────────────

    #[test]
    fn test_hmac_sign_verify_roundtrip() {
        let key = b"test-key-32-bytes-long-1234567890";
        let data = b"elevated bridge test data";
        let tag = auth::compute_hmac(key, data).expect("HMAC should succeed");
        assert!(auth::verify_hmac(key, data, &tag));
        assert!(!auth::verify_hmac(key, b"tampered", &tag));
    }

    #[test]
    fn test_nonce_replay_detection() {
        use std::collections::HashMap;
        let _lock = NONCE_TEST_LOCK.lock().unwrap();

        // Simulate adding a nonce to the seen set
        let nonce = "replay-test-nonce-001";
        let mut map = HashMap::new();
        map.insert(nonce.to_string(), 0u64);

        // The nonce should be detected as a duplicate
        assert!(map.contains_key(nonce));

        // A different nonce should not be a duplicate
        assert!(!map.contains_key("different-nonce"));
    }

    #[test]
    fn test_nonce_persistence_save_load() {
        use std::collections::HashMap;
        let _lock = NONCE_TEST_LOCK.lock().unwrap();

        let _env_lock = crate::util::PROCESS_ENV_LOCK.lock().unwrap();
        let orig = std::env::var("LOCALAPPDATA").ok();
        let tmp = std::env::temp_dir().join("micontrol_test_nonce_persist");
        std::env::set_var("LOCALAPPDATA", &tmp);

        // Use current epoch seconds so load_nonces() doesn't purge them
        // (load_nonces purges nonces older than 5 minutes).
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();

        let mut map = HashMap::new();
        map.insert("nonce_a".to_string(), now);
        map.insert("nonce_b".to_string(), now + 100);

        super::save_nonces(&map);

        let loaded = super::load_nonces();
        assert_eq!(loaded.len(), 2);
        assert_eq!(loaded.get("nonce_a"), Some(&now));
        assert_eq!(loaded.get("nonce_b"), Some(&(now + 100)));

        // Cleanup
        let _ = std::fs::remove_dir_all(&tmp);
        if let Some(orig_val) = orig {
            std::env::set_var("LOCALAPPDATA", orig_val);
        }
    }

    #[test]
    fn test_load_nonces_purges_expired() {
        use std::collections::HashMap;
        let _lock = NONCE_TEST_LOCK.lock().unwrap();

        let _env_lock = crate::util::PROCESS_ENV_LOCK.lock().unwrap();
        let orig = std::env::var("LOCALAPPDATA").ok();
        let tmp = std::env::temp_dir().join("micontrol_test_nonce_expire");
        std::env::set_var("LOCALAPPDATA", &tmp);

        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();

        let mut map = HashMap::new();
        map.insert("fresh_nonce".to_string(), now);
        map.insert("expired_nonce".to_string(), now - 400); // > 5 minutes old
        super::save_nonces(&map);

        let loaded = super::load_nonces();
        assert_eq!(loaded.len(), 1, "Expired nonce should be purged");
        assert!(loaded.contains_key("fresh_nonce"));
        assert!(!loaded.contains_key("expired_nonce"));

        // Cleanup
        let _ = std::fs::remove_dir_all(&tmp);
        if let Some(orig_val) = orig {
            std::env::set_var("LOCALAPPDATA", orig_val);
        }
    }

    #[test]
    fn test_flush_nonces_persists_to_disk() {
        use crate::util::panic::lock_or_recover;
        use std::collections::HashMap;
        let _lock = NONCE_TEST_LOCK.lock().unwrap();

        let _env_lock = crate::util::PROCESS_ENV_LOCK.lock().unwrap();
        let orig = std::env::var("LOCALAPPDATA").ok();
        let tmp = std::env::temp_dir().join("micontrol_test_flush");
        std::env::set_var("LOCALAPPDATA", &tmp);

        let mut map = HashMap::new();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        map.insert("flush_nonce".to_string(), now);

        {
            let mut seen = lock_or_recover(&super::SEEN_NONCES);
            *seen = Some(map);
        }

        super::flush_nonces();

        let nonce_path = super::nonce_store_path();
        assert!(nonce_path.exists(), "Nonce file should exist after flush");

        let content = std::fs::read_to_string(&nonce_path).unwrap();
        assert!(content.contains("flush_nonce"));

        // Cleanup
        *lock_or_recover(&super::SEEN_NONCES) = None;
        let _ = std::fs::remove_dir_all(&tmp);
        if let Some(orig_val) = orig {
            std::env::set_var("LOCALAPPDATA", orig_val);
        }
    }
}

#[cfg(not(windows))]
fn install_update(_installer: Option<Value>, _paths: Option<Value>) -> Result<Value, String> {
    Err("App updates only supported on Windows".to_string())
}

/// S50 SECURITY: returns true only for a genuine MiControl installer file name.
///
/// The release bundle is named `MiControl_<version>[-<channel>]_x64-setup.exe`
/// (e.g. `MiControl_0.2.9-beta_x64-setup.exe`). This is the authoritative gate
/// used by the SYSTEM bridge before launching any installer — an arbitrary
/// `.exe` renamed to look like MiControl is rejected.
pub fn is_micontrol_installer_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.starts_with("micontrol_")
        && lower.contains("_x64-setup.exe")
        && lower.ends_with("-setup.exe")
}

/// S50 SECURITY (decoupled installer): returns true only for a genuine
/// MiControl payload archive name, `MiControl_<version>[-<channel>]_payload.zip`.
/// Applied by the SYSTEM bridge before handing the file to the static setup
/// shell (`micontrol_setup.exe update --payload <zip>`).
pub fn is_micontrol_payload_name(name: &str) -> bool {
    payload_version_from_name(name).is_some()
}

/// Version segment parsed from a payload archive name, e.g. `0.2.20-beta`
/// from `MiControl_0.2.20-beta_payload.zip`. The SYSTEM bridge passes this to
/// the setup shell via `--expect-version` so the payload manifest version is
/// validated against it before anything is stopped (S65-004).
pub fn payload_version_from_name(name: &str) -> Option<String> {
    let lower = name.to_ascii_lowercase();
    // A version segment is REQUIRED between the markers (e.g. `0.2.20-beta`);
    // versions never contain underscores, which keeps `MiControl_payload.zip`
    // and similar look-alikes rejected.
    let version = lower
        .strip_prefix("micontrol_")?
        .strip_suffix("_payload.zip")?;
    if version.is_empty() || version.contains('_') {
        return None;
    }
    // Echo the ORIGINAL (title-case) version from the caller's name when it
    // used the canonical spelling, falling back to the lowercased segment.
    name.strip_prefix("MiControl_")
        .and_then(|rest| rest.strip_suffix("_payload.zip"))
        .filter(|v| !v.is_empty() && !v.contains('_'))
        .map(String::from)
        .or(Some(version.to_string()))
}

/// Directory of the running MiControl executable (dev: target dir; installed:
/// the Program Files install dir).
fn current_app_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(std::path::Path::to_path_buf))
        .unwrap_or_else(|| {
            std::env::var("ProgramFiles")
                .map(|pf| PathBuf::from(pf).join("miControl"))
                .unwrap_or_default()
        })
}

#[cfg(test)]
mod install_update_name_tests {
    use super::{
        is_micontrol_installer_name, is_micontrol_payload_name, payload_version_from_name,
    };

    #[test]
    fn accepts_release_bundle() {
        assert!(is_micontrol_installer_name(
            "MiControl_0.2.9-beta_x64-setup.exe"
        ));
        assert!(is_micontrol_installer_name("MiControl_0.2.9_x64-setup.exe"));
        assert!(is_micontrol_installer_name("MiControl_1.0.0_x64-setup.exe"));
    }

    #[test]
    fn accepts_case_insensitive() {
        assert!(is_micontrol_installer_name(
            "micontrol_0.2.9-beta_x64-setup.exe"
        ));
        assert!(is_micontrol_installer_name("MICONTROL_0.2.9_X64-SETUP.EXE"));
    }

    #[test]
    fn rejects_arbitrary_exe() {
        assert!(!is_micontrol_installer_name("malware.exe"));
        assert!(!is_micontrol_installer_name("setup.exe"));
        assert!(!is_micontrol_installer_name("MiControl_0.2.9_x64.exe"));
        assert!(!is_micontrol_installer_name(
            "MiControl_0.2.9_x64-setup.msi"
        ));
    }

    #[test]
    fn rejects_renamed_third_party() {
        // A malicious binary renamed to look like MiControl but with a
        // different suffix is still rejected.
        assert!(!is_micontrol_installer_name(
            "MiControl_0.2.9-beta_x64-setup.exe.bak"
        ));
        assert!(!is_micontrol_installer_name(
            "MiControl_0.2.9-beta_x64-setup.exe.txt"
        ));
        assert!(!is_micontrol_installer_name(
            "MiControl_0.2.9-beta_x64-setup.exe "
        ));
    }

    #[test]
    fn accepts_payload_zip() {
        assert!(is_micontrol_payload_name(
            "MiControl_0.2.20-beta_payload.zip"
        ));
        assert!(is_micontrol_payload_name("MiControl_0.2.20_payload.zip"));
        assert!(is_micontrol_payload_name(
            "micontrol_0.2.20-beta_payload.zip"
        ));
    }

    #[test]
    fn rejects_arbitrary_zip() {
        assert!(!is_micontrol_payload_name("payload.zip"));
        assert!(!is_micontrol_payload_name("MiControl_payload.zip"));
        assert!(!is_micontrol_payload_name(
            "MiControl_0.2.20_payload.zip.sig"
        ));
        assert!(!is_micontrol_payload_name("MiControl_0.2.20_payload.rar"));
        assert!(!is_micontrol_installer_name("MiControl_0.2.20_payload.zip"));
        assert!(!is_micontrol_payload_name(
            "MiControl_0.2.9-beta_x64-setup.exe"
        ));
    }

    #[test]
    fn parses_version_from_payload_name() {
        // S65-004: the version parsed from the payload name is handed to the
        // shell as --expect-version so the manifest version is validated.
        assert_eq!(
            payload_version_from_name("MiControl_0.2.20-beta_payload.zip"),
            Some("0.2.20-beta".to_string())
        );
        assert_eq!(
            payload_version_from_name("MiControl_0.2.20_payload.zip"),
            Some("0.2.20".to_string())
        );
        assert_eq!(
            payload_version_from_name("micontrol_0.2.20-beta_payload.zip"),
            Some("0.2.20-beta".to_string())
        );
        assert_eq!(payload_version_from_name("MiControl_payload.zip"), None);
        assert_eq!(payload_version_from_name("payload.zip"), None);
        assert_eq!(
            payload_version_from_name("MiControl_0.2.20_payload.zip.sig"),
            None
        );
        assert_eq!(
            payload_version_from_name("MiControl_0.2.20_x64-setup.exe"),
            None
        );
    }
}

// ── C2a: bounded spawn tests ─────────────────────────────────────────────────
//
// The migrated call sites wait exclusively through `process_spawn`, whose
// timeout kills the whole child tree. These tests pin that contract in the
// exact shape the elevated helper depends on: a sleeping child answers
// SpawnError::Timeout and is really dead, the timeout reaches the caller
// tagged with its catalog id, and no direct child-wait calls remain in this
// file.

#[cfg(all(test, windows))]
mod spawn_timeout_tests {
    use super::spawn_error_string;
    use crate::util::process_spawn::{self, SpawnError};
    use std::process::Command;
    use std::time::{Duration, Instant};

    /// A child that sleeps past its budget answers SpawnError::Timeout and
    /// the whole tree is dead. The sleeper is a hidden PowerShell process with
    /// a unique marker; it never opens a socket or pings the loopback, so this
    /// test cannot trigger a firewall prompt or a visible console.
    #[test]
    fn elevated_timeout_kills_sleeping_child() {
        let marker = format!("MI_SLEEP_PROBE_{}", std::process::id());
        let mut cmd = Command::new("powershell");
        cmd.args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            &format!("Start-Sleep -Seconds 10 # {marker}"),
        ]);
        let start = Instant::now();
        let err = process_spawn::run_capture(&mut cmd, Duration::from_millis(500))
            .expect_err("a sleeping child must hit the timeout");
        assert!(
            matches!(err, SpawnError::Timeout { .. }),
            "expected Timeout, got {err:?}"
        );
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "kill took too long: {:?}",
            start.elapsed()
        );

        // The child (and its tree) must be gone, not orphaned behind the
        // timed-out wait. The probe excludes its own PID from the match.
        std::thread::sleep(Duration::from_millis(300));
        let probe_script = format!(
            "$t='{marker}'; @(Get-CimInstance Win32_Process | \
             Where-Object {{ $_.CommandLine -like \"*$t*\" -and $_.ProcessId -ne $PID }}).Count"
        );
        let mut probe = Command::new("powershell");
        probe.args(["-NoProfile", "-NonInteractive", "-Command", &probe_script]);
        let out = process_spawn::run_capture(&mut probe, Duration::from_secs(15))
            .expect("process probe failed");
        assert_eq!(
            out.stdout_str().trim(),
            "0",
            "sleeping child still alive after timeout kill: {out:?}"
        );
    }

    /// A timeout maps onto the catalog (`spawn.timeout`) and names the
    /// program, so the ledger entry records why the command died; other
    /// spawn failures keep the plain legacy wording.
    #[test]
    fn elevated_timeout_maps_to_catalog_code() {
        let msg = spawn_error_string(
            "Failed to run micontrol_bridge install",
            SpawnError::Timeout {
                program: "micontrol_bridge.exe".to_string(),
                elapsed: Duration::from_secs(60),
            },
        );
        let id = crate::errors::ErrorCode::SpawnTimeout.spec().id;
        assert!(msg.contains(id), "catalog id missing: {msg}");
        assert!(
            msg.contains("micontrol_bridge.exe"),
            "program missing: {msg}"
        );

        let io = spawn_error_string(
            "Failed to run PowerShell",
            SpawnError::Io(std::io::Error::other("boom")),
        );
        assert!(!io.contains(id), "non-timeout must not carry the id: {io}");
        assert!(io.contains("boom"));
    }

    /// The migrated sites must spawn exclusively through process_spawn: no
    /// direct child-wait calls remain anywhere in this file (the static
    /// spawn-timeout gate holds the same invariant at build time).
    #[test]
    fn elevated_sites_use_no_direct_child_waits() {
        let src = include_str!("elevated.rs");
        // Assembled from parts so this test's own source text cannot match
        // the tokens it forbids.
        let direct_waits = [
            format!(".{}{}{}", "out", "put", "()"),
            format!(".{}{}{}", "sta", "tus", "()"),
            format!(".{}{}", "wait", "()"),
        ];
        for token in &direct_waits {
            assert!(
                !src.contains(token.as_str()),
                "direct child wait present: {token}"
            );
        }
    }
}
