//! IoT event listener: turns hardware power/EC events into native OSD
//! notifications and optional user actions.
//!
//! This module is fully **isolated**: it only reads state from existing
//! hardware modules (`battery`, `osd`, `iotservice`) and never modifies
//! their internals. It synthesizes events from two sources:
//!
//!   1. **AC/DC + battery deltas** (via `hw::battery::get_battery_info`, which
//!      already has its own WMI cache and timeouts , we never block long).
//!   2. **Sleep/resume** (via a hook into `hw::power_listener`).
//!
//! Event → OSD mapping:
//!   - AC plug-in    → "Charger connected" OSD (+ optional action)
//!   - AC unplug     → "On battery" OSD (+ optional action)
//!   - Charging      → charging OSD (icon)
//!   - Battery low   → low-battery warning OSD
//!   - Resume        → "Resumed from sleep" info OSD
//!
//! Configuration (per-user, no elevation):
//! `HKCU\SOFTWARE\MiControl\IotEvents`:
//!   - `Enabled`         DWORD (default 1) , master switch for the OSD notifications
//!   - `RulesEnabled`    DWORD (default 1) , master switch for the auto perf-mode
//!     rules (`scenario_rules`); independent of `Enabled` so silencing the OSDs
//!     does not disable the rules and vice versa
//!   - `NotifyAcDc`      DWORD (default 1) , OSD on AC/DC change
//!   - `NotifyCharging`  DWORD (default 0) , OSD when charging state changes
//!   - `NotifyLowBattery`DWORD (default 1) , OSD at low battery threshold
//!   - `LowBatteryPct`   DWORD (default 20)
//!   - `OnAcMode`        SZ  (optional) , perf mode applied when AC plugs in
//!     (empty = do not change)
//!   - `OnBatteryMode`   SZ  (optional) , perf mode applied on battery
//!
//! All registry reads use the shared `util::registry` helpers; all OSD calls
//! are thread-safe. No hardware state is written by this module , applying a
//! perf-mode on AC/DC is delegated to `hw::scenario_rules` (MIOT-02), which
//! this module invokes via a trait-like callback when configured.

#![cfg(windows)]

use std::sync::OnceLock;
use std::sync::RwLock;
use std::time::Duration;

use crate::state::PerformanceMode;

// ── Configuration ─────────────────────────────────────────────────────────────

/// Registry key for IoT-event notification config.
pub(crate) const CONFIG_KEY: &str = r"SOFTWARE\MiControl\IotEvents";

#[derive(Debug, Clone)]
pub struct IotEventsConfig {
    pub enabled: bool,
    /// Master switch for the auto perf-mode rules (`scenario_rules`).
    ///
    /// Deliberately **separate** from [`Self::enabled`]: `Enabled=0` silences
    /// the OSD notifications, and the Power Profiles toggle must not take the
    /// notifications down with it (the old shape reused `Enabled`, so the two
    /// features could not be switched independently).
    pub rules_enabled: bool,
    pub notify_ac_dc: bool,
    pub notify_charging: bool,
    pub notify_low_battery: bool,
    pub low_battery_pct: u8,
    pub on_ac_mode: Option<PerformanceMode>,
    pub on_battery_mode: Option<PerformanceMode>,
}

impl Default for IotEventsConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            rules_enabled: true,
            notify_ac_dc: true,
            notify_charging: false,
            notify_low_battery: true,
            low_battery_pct: 20,
            on_ac_mode: None,
            on_battery_mode: None,
        }
    }
}

impl IotEventsConfig {
    /// Read config from the registry, with defaults on any failure.
    pub fn load() -> Self {
        use crate::util::registry::RegKeyGuard;
        use windows::Win32::System::Registry::HKEY_CURRENT_USER;

        let mut cfg = Self::default();
        let Ok(Some(key)) = RegKeyGuard::open_read(HKEY_CURRENT_USER, CONFIG_KEY) else {
            return cfg;
        };

        let d = |name: &str, def: u32| key.read_u32(name).ok().flatten().unwrap_or(def);
        let s = |name: &str| {
            key.read_string(name)
                .ok()
                .flatten()
                .filter(|v| !v.is_empty())
        };

        cfg.enabled = d("Enabled", 1) != 0;
        cfg.rules_enabled = d("RulesEnabled", 1) != 0;
        cfg.notify_ac_dc = d("NotifyAcDc", 1) != 0;
        cfg.notify_charging = d("NotifyCharging", 0) != 0;
        cfg.notify_low_battery = d("NotifyLowBattery", 1) != 0;
        cfg.low_battery_pct = (d("LowBatteryPct", 20) % 101) as u8;

        cfg.on_ac_mode = s("OnAcMode").and_then(|v| parse_mode(&v));
        cfg.on_battery_mode = s("OnBatteryMode").and_then(|v| parse_mode(&v));
        cfg
    }

    pub fn save(&self) -> crate::hw::errors::HardwareResult<()> {
        use crate::util::registry::RegKeyGuard;
        use windows::Win32::System::Registry::HKEY_CURRENT_USER;

        let key = RegKeyGuard::create_write(HKEY_CURRENT_USER, CONFIG_KEY)?;
        key.write_u32("Enabled", self.enabled as u32)?;
        key.write_u32("RulesEnabled", self.rules_enabled as u32)?;
        key.write_u32("NotifyAcDc", self.notify_ac_dc as u32)?;
        key.write_u32("NotifyCharging", self.notify_charging as u32)?;
        key.write_u32("NotifyLowBattery", self.notify_low_battery as u32)?;
        key.write_u32("LowBatteryPct", self.low_battery_pct as u32)?;
        key.write_string(
            "OnAcMode",
            &self
                .on_ac_mode
                .map(|m| format!("{m:?}"))
                .unwrap_or_default(),
        )?;
        key.write_string(
            "OnBatteryMode",
            &self
                .on_battery_mode
                .map(|m| format!("{m:?}"))
                .unwrap_or_default(),
        )?;
        Ok(())
    }

    /// Create `HKCU\SOFTWARE\MiControl\IotEvents` with defaults when it is
    /// missing.
    ///
    /// The audit found the key absent on this machine, which is why every rule
    /// read fell back to `on_ac_mode = None` and `scenario_rules` never had
    /// anything to apply. Returns `Ok(true)` when the key was created, `Ok(false)`
    /// when it already existed. User scope: no elevation involved.
    pub fn ensure_key() -> crate::hw::errors::HardwareResult<bool> {
        use crate::util::registry::RegKeyGuard;
        use windows::Win32::System::Registry::HKEY_CURRENT_USER;

        if matches!(
            RegKeyGuard::open_read(HKEY_CURRENT_USER, CONFIG_KEY),
            Ok(Some(_))
        ) {
            return Ok(false);
        }
        Self::default().save()?;
        log::info!("[iot_events] created config key HKCU\\{CONFIG_KEY} with defaults");
        Ok(true)
    }
}

fn parse_mode(s: &str) -> Option<PerformanceMode> {
    match s.to_ascii_lowercase().trim() {
        "silence" | "quiet" => Some(PerformanceMode::Silence),
        "balance" | "balanced" => Some(PerformanceMode::Balance),
        "turbo" | "performance" => Some(PerformanceMode::Turbo),
        "decepticon" | "beast" => Some(PerformanceMode::Decepticon),
        "smart" => Some(PerformanceMode::Smart),
        "longbattery" | "long_battery" => Some(PerformanceMode::LongBattery),
        "smartacceleration" | "smart_acceleration" => Some(PerformanceMode::SmartAcceleration),
        "overdrive" => Some(PerformanceMode::Overdrive),
        "overdrivehigh" | "overdrive_high" => Some(PerformanceMode::OverdriveHigh),
        "overdrivemax" | "overdrive_max" => Some(PerformanceMode::OverdriveMax),
        "smartadaptive" | "smart_adaptive" => Some(PerformanceMode::SmartAdaptive),
        _ => None,
    }
}

// ── Listener state ────────────────────────────────────────────────────────────

struct ListenerState {
    running: std::sync::atomic::AtomicBool,
    last_ac: RwLock<Option<bool>>,
    last_charging: RwLock<Option<bool>>,
    last_level: RwLock<Option<u8>>,
    /// S48-002: last adapter power seen while charging (mW). Used to detect
    /// "slow charger" (sustained input below the slow-charger threshold).
    last_adapter_mw: RwLock<Option<i32>>,
}

static STATE: OnceLock<ListenerState> = OnceLock::new();

fn state() -> &'static ListenerState {
    STATE.get_or_init(|| ListenerState {
        running: std::sync::atomic::AtomicBool::new(false),
        last_ac: RwLock::new(None),
        last_charging: RwLock::new(None),
        last_level: RwLock::new(None),
        last_adapter_mw: RwLock::new(None),
    })
}

// ── Public API ───────────────────────────────────────────────────────────────

/// A hook invoked when an event callback should run (e.g., perf-mode
/// application). Registered by the app at setup after scenario rules exist.
type EventHook = Box<dyn Fn(&str) + Send + Sync>;
static EVENT_HOOK: OnceLock<RwLock<Option<EventHook>>> = OnceLock::new();

/// Register a hook that receives event identifiers like `"ac_on"`, `"ac_off"`.
/// Used to let MIOT-02's scenario rules react without coupling this module
/// to `scenario_rules`.
pub fn set_event_hook(hook: impl Fn(&str) + Send + Sync + 'static) {
    let slot = EVENT_HOOK.get_or_init(|| RwLock::new(None));
    if let Ok(mut g) = slot.write() {
        *g = Some(Box::new(hook));
    }
}

/// Start the background IoT event listener. Safe to call multiple times
/// (idempotent). Spawns a tokio task that samples battery state periodically
/// and emits OSD/hook events on detected transitions.
pub fn start_iot_event_listener() {
    if state()
        .running
        .swap(true, std::sync::atomic::Ordering::SeqCst)
    {
        return;
    }

    // Audit 2026-11-07: `[iot_events]` had ZERO lines in 72 h of logs, which
    // made it impossible to tell a quiet listener from a dead one. One line per
    // app start fixes that without adding per-tick noise.
    log::info!("[iot_events] listener started (5 s tick)");

    tauri::async_runtime::spawn(async {
        let mut interval = tokio::time::interval(Duration::from_secs(5));
        // First tick fires immediately; the listener self-baselines.
        loop {
            interval.tick().await;
            poll_and_apply().await;
        }
    });
}

/// Manually trigger a scan now (used by sleep-resume hook and tests).
///
/// Fire-and-forget: the scan needs a battery read, which must not run on the
/// caller's thread (P1-b).
pub fn scan_now() {
    tauri::async_runtime::spawn(poll_and_apply());
}

/// Time budget for one listener battery read.
///
/// The query has its own 5 s internal timeout; the listener runs every 5 s
/// and a skipped tick is cheap, so it caps the wait lower than that.
const BATTERY_POLL_TIMEOUT: Duration = Duration::from_secs(3);

/// A slow/failed poll is worth a WARN, but a chronic WMI stall would flood the
/// log (3 808 lines in 34.7 h in STAB-ROUND-1) , one WARN per 5 min, DEBUG
/// otherwise. State transitions still log at INFO.
const POLL_WARN_MIN_INTERVAL: Duration = Duration::from_secs(300);

static LAST_POLL_WARN: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);

fn log_poll_problem(msg: &str) {
    let mut guard = crate::util::panic::lock_or_recover(&LAST_POLL_WARN);
    let due = (*guard)
        .map(|at| at.elapsed() >= POLL_WARN_MIN_INTERVAL)
        .unwrap_or(true);
    if due {
        *guard = Some(std::time::Instant::now());
        log::warn!("{msg}");
    } else {
        log::debug!("{msg}");
    }
}

/// Read the battery and apply the transition rules.
///
/// P1-b (STAB-ROUND-1): `tick()` used to call `hw::battery::get_battery_info()`
/// , a blocking WMI call that can take 40+ s , directly inside the Tokio task,
/// holding a runtime worker. It now runs on the dedicated fixed pool (which is
/// itself waited on asynchronously), so a stalled query cannot starve the
/// runtime. Transitions are applied only when a reading actually arrives; a
/// skipped tick leaves the previous state untouched (no synthetic event).
async fn poll_and_apply() {
    let cfg = IotEventsConfig::load();
    if !cfg.enabled {
        return;
    }

    let ac_now = system_is_plugged();
    if let Some(plugged) = ac_now {
        apply_ac_transition(&cfg, plugged, None, None);
    }
    let mut info = match crate::util::fixed_pool::run_blocking_timeout(
        BATTERY_POLL_TIMEOUT,
        crate::hw::battery::get_battery_info,
    )
    .await
    {
        Ok(Ok(info)) => info,
        Ok(Err(e)) => {
            log::debug!("[iot_events] battery poll failed (skipping battery fields): {e}");
            return;
        }
        Err(e) => {
            log_poll_problem(&format!(
                "[iot_events] battery poll exceeded {} ms (skipping battery fields): {e}",
                BATTERY_POLL_TIMEOUT.as_millis()
            ));
            return;
        }
    };
    info.is_plugged = ac_now.unwrap_or(info.is_plugged);

    apply_battery_snapshot(&cfg, &info);
}

fn system_is_plugged() -> Option<bool> {
    use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    unsafe {
        let mut status = std::mem::zeroed::<SYSTEM_POWER_STATUS>();
        if GetSystemPowerStatus(&mut status).is_ok() {
            match status.ACLineStatus {
                0 => Some(false),
                1 => Some(true),
                _ => None,
            }
        } else {
            None
        }
    }
}

fn ac_transition_needed(last: Option<bool>, current: bool) -> bool {
    last.is_some_and(|previous| previous != current)
}

fn record_ac_state(last: &mut Option<bool>, current: bool) -> bool {
    let changed = ac_transition_needed(*last, current);
    *last = Some(current);
    changed
}

fn apply_ac_transition(
    cfg: &IotEventsConfig,
    ac_now: bool,
    source: Option<&str>,
    received: Option<std::time::Instant>,
) -> bool {
    let mut last_ac = state().last_ac.write().unwrap();
    let changed = record_ac_state(&mut last_ac, ac_now);
    if changed {
        let source_label = source.map_or(String::new(), |value| format!(" (source={value})"));
        log::info!("[iot_events] AC transition: plugged={ac_now}{source_label}");
        if cfg.notify_ac_dc {
            show_power_notification(if ac_now {
                "power_ac_on"
            } else {
                "power_ac_off"
            });
            if let Some(received) = received {
                log::info!(
                    target: "hw::power_listener",
                    "[ac] banner shown in {} ms after the power notification",
                    received.elapsed().as_millis()
                );
            }
        }
        let reason = if ac_now { "ac_on" } else { "ac_off" };
        fire_hook(reason);
        if ac_now {
            tauri::async_runtime::spawn(async {
                crate::hw::charging::reconcile_charge_limit_with("ac_plug", true).await;
            });
        }
        crate::hw::performance::spawn_reapply_saved_mode(reason);
    }
    *last_ac = Some(ac_now);
    changed
}

/// Apply an OS AC/DC notification without waiting for the battery WMI query.
pub fn apply_ac_source(plugged: bool, received: std::time::Instant) {
    let cfg = IotEventsConfig::load();
    if cfg.enabled {
        apply_ac_transition(&cfg, plugged, Some("notification"), Some(received));
    }
}

fn apply_battery_snapshot(cfg: &IotEventsConfig, info: &crate::hw::battery::BatteryInfo) {
    let ac_now = info.is_plugged;
    let charging_now = info.is_charging;
    let level_now = info.level;
    apply_ac_transition(cfg, ac_now, None, None);

    // , Charging transition ─────────────────────────────────────────────────
    {
        let mut last_charging = state().last_charging.write().unwrap();
        if let Some(prev) = *last_charging {
            if prev != charging_now {
                log::info!("[iot_events] charging transition: charging={charging_now}");
                if cfg.notify_charging {
                    show_power_notification(if charging_now {
                        "power_charging_on"
                    } else {
                        "power_charging_off"
                    });
                }
            }
        }
        *last_charging = Some(charging_now);
    }

    // , Low battery warning ─────────────────────────────────────────────────
    {
        let mut last_level = state().last_level.write().unwrap();
        if let Some(level) = *last_level {
            let was_low = level <= cfg.low_battery_pct;
            let is_low = level_now <= cfg.low_battery_pct;
            if is_low && !was_low && !info.is_charging {
                log::info!("[iot_events] battery low: {level_now}%");
                if cfg.notify_low_battery {
                    show_power_notification("power_battery_low");
                }
                fire_hook("battery_low");
            }
        }
        *last_level = Some(level_now);
    }

    // , Slow charger detection (S48-002) ─────────────────────────────────────
    // While ACTIVELY charging (not merely plugged at 100%), if the adapter
    // input is below SLOW_CHARGER_MW the battery takes many hours to fill.
    // Notify once per plug-in cycle; reset when unplugged or charging ends.
    // The official adapter delivers 100 W; anything under 45 W is "slow"
    // (USB-C PD phone chargers, hub-passed power, degraded cables).
    {
        const SLOW_CHARGER_MW: i32 = 45_000;
        const CONSECUTIVE_TICKS_NEEDED: u32 = 6; // ~30 s at 5 s cadence
        static SLOW_TICKS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let mut last_adapter = state().last_adapter_mw.write().unwrap();

        if !ac_now {
            // Unplugged , reset detection window.
            SLOW_TICKS.store(0, std::sync::atomic::Ordering::Relaxed);
            *last_adapter = None;
        } else {
            let adapter_mw = info.ac_input_power_mw;
            let charging = info.is_charging;
            if let Some(mw) = adapter_mw {
                if charging && mw < SLOW_CHARGER_MW {
                    let ticks = SLOW_TICKS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
                    if ticks == CONSECUTIVE_TICKS_NEEDED {
                        log::info!(
                            "[iot_events] slow charger detected: {} W sustained",
                            mw / 1000
                        );
                        if cfg.notify_charging {
                            show_power_notification("power_slow_charger");
                        }
                        fire_hook("slow_charger");
                    }
                } else {
                    // Healthy charge or full battery , reset the window.
                    SLOW_TICKS.store(0, std::sync::atomic::Ordering::Relaxed);
                }
            } else {
                // No adapter-power reading this tick , keep previous state.
                SLOW_TICKS.store(0, std::sync::atomic::Ordering::Relaxed);
            }
            *last_adapter = adapter_mw;
        }
    }
}

fn fire_hook(ev: &str) {
    if let Some(slot) = EVENT_HOOK.get() {
        if let Ok(g) = slot.read() {
            if let Some(hook) = g.as_ref() {
                hook(ev);
            }
        }
    }
}

/// Mostrar uma notificação nativa através do OSD (seguro entre threads).
fn show_power_notification(kind: &str) {
    if !crate::hw::osd::show_power_osd(kind) {
        return;
    }
    log::info!("[iot_events] notification requested: {kind}");
}

// ── Tests ─────────────────────────────────────────────────────────────────────
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_mode_maps_all_names() {
        assert!(matches!(
            parse_mode("Quiet"),
            Some(PerformanceMode::Silence)
        ));
        assert!(matches!(
            parse_mode("balanced"),
            Some(PerformanceMode::Balance)
        ));
        assert!(matches!(
            parse_mode("LONG_BATTERY"),
            Some(PerformanceMode::LongBattery)
        ));
        assert!(parse_mode("nonsense").is_none());
        assert!(parse_mode("").is_none());
    }

    #[test]
    fn notification_and_wmi_tick_dedupe_but_opposite_transition_fires() {
        let mut last = Some(false);
        assert!(record_ac_state(&mut last, true));
        assert!(!record_ac_state(&mut last, true));
        assert!(record_ac_state(&mut last, false));
    }

    #[test]
    fn default_config_is_safe() {
        let cfg = IotEventsConfig::default();
        assert!(cfg.enabled);
        assert!(cfg.rules_enabled, "rules default on, but with no modes set");
        assert!(cfg.notify_ac_dc);
        assert!(!cfg.notify_charging);
        assert_eq!(cfg.low_battery_pct, 20);
        assert!(cfg.on_ac_mode.is_none());
    }

    #[test]
    fn load_returns_defaults_when_registry_missing() {
        // No registry key exists in test env → defaults must not panic.
        let cfg = IotEventsConfig::load();
        assert!(cfg.enabled);
    }
}
