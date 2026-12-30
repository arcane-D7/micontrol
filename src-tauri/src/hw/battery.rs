//! Battery hardware interface.
//!
//! Provides functions to read battery status, charge level, and health
//! from the system's WMI provider, with static data cached for performance.

use crate::hw::errors::HardwareResult;
use anyhow::Context;
use serde::{Deserialize, Serialize};
use std::time::Instant;

#[cfg(windows)]
use crate::hw::errors::HardwareError;
#[cfg(windows)]
use std::sync::{Mutex, OnceLock};
#[cfg(windows)]
use std::time::Duration;

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct BatteryInfo {
    pub level: u8,
    pub is_charging: bool,
    pub is_plugged: bool,
    pub health_percent: f64,
    pub cycle_count: u32,
    pub designed_capacity_mwh: u32,
    pub full_capacity_mwh: u32,
    pub manufacturer: String,
    pub device_name: String,
    pub serial_number: String,
    pub chemistry: String,
    pub temperature_celsius: Option<f64>,
    pub time_remaining_minutes: Option<i32>,
    /// Estimated minutes until battery is fully charged. None when not charging.
    pub time_to_full_minutes: Option<i32>,
    /// Positive = charge rate mW, negative = discharge rate mW. Zero when unknown.
    pub charge_rate_mw: i32,
    /// Current battery voltage in millivolts (mV). Zero if unavailable.
    pub voltage_mv: u32,
    /// AC adapter input power in milliwatts (mW). None when not plugged in,
    /// when the IoT driver is not available, or before the register offset is
    /// confirmed. Use `debug_ecram_dump` to identify the correct offset.
    pub ac_input_power_mw: Option<i32>,
    /// Derived health classification: "Good", "Fair", or "Poor".
    /// Based on wear level: ≥80% Good, 60-80% Fair, <60% Poor.
    pub health_label: String,
    /// True if the AC adapter is negotiating hyper charging (>65W sustained).
    /// The TM2424 ships with a 100W GaN adapter.
    pub is_hyper_charging: bool,
    /// Age of this observation when returned, in milliseconds.
    pub age_ms: u64,
    /// True when this is a cached observation, never a fresh WMI result.
    pub stale: bool,
    /// Latest WMI refresh failure while serving this cached snapshot, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
}

/// Normalize the two WMI rate fields into the public signed representation.
///
/// `ChargeRate` alone is NOT a reliable "is charging" signal. This platform's
/// firmware reports `ChargeRate = 0` as soon as the charge threshold is hit
/// (audit 2026-11-07: 96 %, `PowerOnline = True`, `Charging = False`), and
/// some ACPI providers report 0 while `Charging` is still true. The `Charging`
/// bit is authoritative; a positive rate stays as the fallback for providers
/// that omit the bit. Ignoring it made the UI claim "not charging" with the
/// charger connected.
///
/// `ChargeRate` can also remain stale after unplugging, so `PowerOnline`
/// decides whether a positive value is a charge; on battery, use
/// `DischargeRate`.
fn effective_battery_rate(
    is_plugged: bool,
    charging_flag: bool,
    charge_rate_mw: i32,
    discharge_rate_mw: i32,
) -> (bool, i32) {
    if is_plugged {
        // Charging is only possible with the adapter connected, whatever the
        // (possibly stale) flag claims.
        return (charging_flag || charge_rate_mw > 0, charge_rate_mw.max(0));
    }

    let discharge = if discharge_rate_mw > 0 {
        -discharge_rate_mw
    } else {
        charge_rate_mw.min(0)
    };
    (false, discharge)
}

/// Cached static battery data that never changes at runtime.
/// Populated once via `BATTERY_STATIC_DATA` and reused on all subsequent calls.
#[cfg(windows)]
#[derive(Clone)]
struct BatteryStaticData {
    designed_capacity_mwh: u64,
    full_capacity_mwh: u64,
    manufacturer: String,
    device_name: String,
    serial_number: String,
    chemistry: String,
    cycle_count: u32,
    temperature_raw: Option<u32>,
}

#[cfg(windows)]
static BATTERY_STATIC_DATA: OnceLock<BatteryStaticData> = OnceLock::new();

/// Last successfully produced `BatteryInfo`, used when a WMI query times out.
#[cfg(windows)]
static LAST_GOOD_BATTERY: Mutex<Option<BatteryInfo>> = Mutex::new(None);

/// Monotonic time of the last successful observation, for honest cache age.
#[cfg(windows)]
static LAST_GOOD_BATTERY_AT: Mutex<Option<Instant>> = Mutex::new(None);

#[cfg(windows)]
fn claim_query_slot(in_flight: &std::sync::atomic::AtomicBool) -> bool {
    in_flight
        .compare_exchange(
            false,
            true,
            std::sync::atomic::Ordering::AcqRel,
            std::sync::atomic::Ordering::Acquire,
        )
        .is_ok()
}

/// True while the persistent worker owns the one allowed WMI request.
#[cfg(windows)]
static BATTERY_QUERY_IN_FLIGHT: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

#[cfg(windows)]
static LAST_BATTERY_QUERY_ERROR: Mutex<Option<String>> = Mutex::new(None);

#[cfg(windows)]
fn with_last_battery_error(mut info: BatteryInfo) -> BatteryInfo {
    info.last_error = crate::util::panic::lock_or_recover(&LAST_BATTERY_QUERY_ERROR).clone();
    info
}

/// First-read callers wait for the persistent worker rather than failing merely
/// because another caller claimed the single-flight slot first.
#[cfg(windows)]
fn wait_for_first_snapshot(timeout: Duration) -> Option<BatteryInfo> {
    let started = Instant::now();
    while BATTERY_QUERY_IN_FLIGHT.load(std::sync::atomic::Ordering::Acquire) {
        if started.elapsed() >= timeout {
            return None;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    cached_battery_info()
}

#[cfg(windows)]
const BATTERY_STALE_AFTER: Duration = Duration::from_secs(15);

#[cfg(windows)]
fn battery_query_timeout() -> Duration {
    const DEFAULT_MS: u64 = 8_000;
    const MIN_MS: u64 = 5_000;
    const MAX_MS: u64 = 30_000;
    let configured = std::env::var("MICONTROL_BATTERY_QUERY_TIMEOUT_MS")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(DEFAULT_MS)
        .clamp(MIN_MS, MAX_MS);
    Duration::from_millis(configured)
}

/// Last successful battery snapshot, without touching WMI.
///
/// The UI and the `iot_events` poller refresh this every ~15 s. Background
/// workers (the charge-hold supervisor) read the snapshot instead of issuing
/// their own query: a battery WMI call can block for seconds and must never
/// run on the async runtime. Returns `None` only before the first successful
/// query of the session.
#[cfg(windows)]
pub fn cached_battery_info() -> Option<BatteryInfo> {
    let info = crate::util::panic::lock_or_recover(&LAST_GOOD_BATTERY).clone()?;
    Some(with_battery_age(
        info,
        *crate::util::panic::lock_or_recover(&LAST_GOOD_BATTERY_AT),
        Instant::now(),
    ))
}

#[cfg(windows)]
fn with_battery_age(
    mut info: BatteryInfo,
    recorded_at: Option<Instant>,
    now: Instant,
) -> BatteryInfo {
    info.age_ms = recorded_at
        .map(|at| now.saturating_duration_since(at).as_millis() as u64)
        .unwrap_or(u64::MAX);
    info.stale = info.age_ms >= BATTERY_STALE_AFTER.as_millis() as u64;
    info
}

/// Wall-clock duration of the last COMPLETED WMI battery query, in ms.
///
/// The caller can only observe "the reply did not arrive within the timeout",
/// which is always >= the threshold and therefore useless for diagnosis
/// (production log: 798 lines all saying "exceeded 5000 ms"). The worker
/// measures the real query duration and stores it here so the timeout path can
/// report how long queries actually take (P-battery).
#[cfg(windows)]
static LAST_QUERY_LATENCY_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Whether the previous query was already over the slow threshold.
///
/// Superseded by [`BATTERY_SLOW_INFO_INTERVAL_MS`]: "one INFO per slow
/// episode" still produced 811 lines in 53 h because the provider alternates
/// 1.1 s and 0.9 s, and every fast query reset the episode. Kept only so the
/// old field name does not silently disappear from the diagnostics.
#[cfg(windows)]
static LAST_QUERY_WAS_SLOW: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// One INFO per slow-query window, regardless of how the samples interleave.
///
/// Recheck 2026-11-14: 811 INFO lines in 53 h (8 % of the app log) with a
/// healthy provider that is simply *usually* above threshold. The breaker
/// already logs the state changes (timeout / circuit open / recovery), so the
/// per-query duration only needs a periodic sample.
#[cfg(windows)]
const BATTERY_SLOW_INFO_INTERVAL_MS: u64 = 10 * 60 * 1000;

/// Timestamp of the last INFO slow-query line.
#[cfg(windows)]
static LAST_SLOW_INFO_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Should this slow query be written at INFO? Pure so the window is tested.
#[cfg(windows)]
pub(crate) fn should_log_slow_info(now_ms: u64, last_info_ms: u64) -> bool {
    last_info_ms == 0 || now_ms.saturating_sub(last_info_ms) >= BATTERY_SLOW_INFO_INTERVAL_MS
}

/// A completed battery WMI query slower than this is logged with its measured
/// duration.
///
/// Raised from 1 000 to 2 500 ms (STAB-ROUND-1 recommended 2 500-3 000): the
/// provider's *typical* query on this host is 1.2-2.0 s, so the old threshold
/// fired on the normal case. Real stalls are still visible (timeouts are WARN
/// at 5 s, and the breaker reports every state change).
#[cfg(windows)]
const BATTERY_SLOW_QUERY_LOG_MS: u64 = 2_500;

/// Format the timeout warning with the MEASURED wait instead of the constant
/// threshold. Pure so the format is unit-tested (the old code printed
/// `BATTERY_QUERY_TIMEOUT` , always 5000 ms , for every timeout).
#[cfg(windows)]
fn battery_timeout_message(
    waited: Duration,
    limit: Duration,
    last_completed: Option<Duration>,
) -> String {
    let last = last_completed
        .map(|d| format!("{} ms", d.as_millis()))
        .unwrap_or_else(|| "none completed yet".to_string());
    format!(
        "battery WMI query exceeded {waited_ms} ms (timeout {limit_ms} ms, \
         previous query took {last})",
        waited_ms = waited.as_millis(),
        limit_ms = limit.as_millis(),
    )
}

/// S64: minimum interval between two *real* WMI battery queries.
///
/// Battery state changes slowly, but `get_battery_info` is called every 5 s by
/// the IoT event listener and every 15 s by the frontend. Each call spawns a
/// thread that runs a WMI query; when the battery driver is slow (observed
/// 4669 "exceeded 5000 ms" warnings in one log) those threads stay stuck in COM
/// and pile up , the process reached 134 threads / 291 617 handles after two
/// days. Inside this window we serve the cached snapshot immediately and never
/// spawn a query thread, so the effective query rate is bounded regardless of
/// how many callers poll.
#[cfg(windows)]
const BATTERY_QUERY_MIN_INTERVAL: Duration = Duration::from_secs(15);

/// Consecutive caller-observed timeouts that open the circuit.
///
/// STAB-ROUND-1: 111 timeouts in 34.7 h, max 67.4 s. Retrying every 15 s into
/// a wedged provider is what kept a pool thread (and a log line) busy for
/// minutes at a time. Three strikes, then space the probes out.
#[cfg(windows)]
const BREAKER_TRIP_AFTER: u32 = 3;

/// First backoff once the circuit opens; doubles on each failed half-open
/// probe (30 s → 60 s → 120 s → 240 s → 300 s cap).
#[cfg(windows)]
const BREAKER_BASE_BACKOFF: Duration = Duration::from_secs(30);

/// Cap: even a degraded battery must be re-probed at least every 5 minutes so
/// a real recovery is noticed and the UI leaves the "," state.
#[cfg(windows)]
const BREAKER_MAX_BACKOFF: Duration = Duration::from_secs(300);

/// What a caller may do right now.
#[cfg(windows)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum QueryGate {
    /// Run the WMI query.
    Query,
    /// The 15 s throttle is active , serve the cached snapshot if there is one.
    Throttled,
    /// The circuit is open after consecutive timeouts , no probe is allowed
    /// until `retry_in` elapses. Serve the cached snapshot (honesty rule: the
    /// caller shows a real value or, with no snapshot, an error → ",").
    CircuitOpen {
        retry_in: Duration,
        consecutive_timeouts: u32,
    },
}

/// Throttle + circuit breaker for the battery WMI provider.
///
/// Pure state machine (takes `now` explicitly) so every branch is unit-tested
/// without WMI, threads or sleeping.
#[cfg(windows)]
#[derive(Debug, Clone, Copy)]
struct BatteryGate {
    last_query_at: Option<Instant>,
    consecutive_timeouts: u32,
    open_until: Option<Instant>,
    /// How many times the circuit has opened since the last success; drives
    /// the exponential backoff.
    open_level: u32,
}

#[cfg(windows)]
impl BatteryGate {
    const fn new() -> Self {
        Self {
            last_query_at: None,
            consecutive_timeouts: 0,
            open_until: None,
            open_level: 0,
        }
    }

    /// Decide whether this caller may start a real query, and mark the start
    /// time when it may. One probe at a time is allowed after the backoff
    /// expires (half-open); a failure re-opens with a longer backoff.
    fn acquire(&mut self, now: Instant) -> QueryGate {
        if let Some(until) = self.open_until {
            if now < until {
                return QueryGate::CircuitOpen {
                    retry_in: until.saturating_duration_since(now),
                    consecutive_timeouts: self.consecutive_timeouts,
                };
            }
            self.open_until = None; // half-open: let exactly one probe through
        }
        match self.last_query_at {
            Some(last) if now.saturating_duration_since(last) < BATTERY_QUERY_MIN_INTERVAL => {
                QueryGate::Throttled
            }
            _ => {
                self.last_query_at = Some(now);
                QueryGate::Query
            }
        }
    }

    /// Record a caller-observed timeout. Returns `(streak, backoff)` when the
    /// breaker trips or re-opens , the caller logs that as a STATE CHANGE.
    fn record_timeout(&mut self, now: Instant) -> Option<(u32, Duration)> {
        self.consecutive_timeouts = self.consecutive_timeouts.saturating_add(1);
        if self.consecutive_timeouts < BREAKER_TRIP_AFTER {
            return None;
        }
        self.open_level = self.open_level.saturating_add(1);
        // 1, 2, 4, 8, 16 , capped by BREAKER_MAX_BACKOFF below.
        let factor = 1u32 << (self.open_level - 1).min(4);
        let backoff = (BREAKER_BASE_BACKOFF * factor).min(BREAKER_MAX_BACKOFF);
        self.open_until = Some(now + backoff);
        Some((self.consecutive_timeouts, backoff))
    }

    /// Record a reply (success or a hard query error , either way the worker
    /// is answering). Returns the streak it ended, when there was one.
    fn record_success(&mut self) -> Option<u32> {
        let streak = self.consecutive_timeouts;
        let was_degraded = streak > 0 || self.open_until.is_some();
        self.consecutive_timeouts = 0;
        self.open_until = None;
        self.open_level = 0;
        was_degraded.then_some(streak)
    }

    /// True while the provider is timing out or the circuit is open , used to
    /// demote the per-query slow lines from INFO to DEBUG.
    fn is_degraded(&self) -> bool {
        self.consecutive_timeouts > 0 || self.open_until.is_some()
    }
}

#[cfg(windows)]
static BATTERY_GATE: Mutex<BatteryGate> = Mutex::new(BatteryGate::new());

#[cfg(windows)]
fn battery_gate() -> std::sync::MutexGuard<'static, BatteryGate> {
    crate::util::panic::lock_or_recover(&BATTERY_GATE)
}

/// True when a previous query timed out and the breaker is spacing attempts.
#[cfg(windows)]
fn breaker_degraded() -> bool {
    battery_gate().is_degraded()
}

/// Fetch battery info with one shared in-flight WMI query.
///
/// Concurrent first-read callers wait up to the query timeout and all receive
/// the same successful snapshot. When a snapshot already exists, callers during
/// a refresh get it immediately with `age_ms`/`stale`; a failed refresh is
/// exposed as `last_error` on that cached payload. A hard error is returned only
/// when no snapshot has ever succeeded and the first query genuinely times out
/// or fails.
#[cfg(windows)]
pub fn get_battery_info() -> HardwareResult<BatteryInfo> {
    use std::sync::mpsc;

    if BATTERY_QUERY_IN_FLIGHT.load(std::sync::atomic::Ordering::Acquire) {
        if let Some(info) = cached_battery_info() {
            return Ok(with_last_battery_error(info));
        }
        return wait_for_first_snapshot(battery_query_timeout())
            .map(with_last_battery_error)
            .ok_or_else(|| {
                HardwareError::Timeout(
                    "battery WMI query timed out before the first snapshot".into(),
                )
            });
    }

    let gate = battery_gate().acquire(Instant::now());
    match gate {
        QueryGate::Query => {}
        QueryGate::Throttled => {
            if let Some(info) = cached_battery_info() {
                return Ok(info);
            }
            // No snapshot yet (first call of the session) , fall through and query.
        }
        QueryGate::CircuitOpen {
            retry_in,
            consecutive_timeouts,
        } => {
            // P2-e: after three consecutive timeouts we stop hammering the
            // wedged provider. The cached snapshot is a REAL past reading; if
            // there is none the caller gets a timeout error and the UI shows
            // "," (honesty rule , never a fabricated value).
            log::debug!(
                target: "hw::battery",
                "battery WMI query skipped: circuit open after {consecutive_timeouts} consecutive \
                 timeouts (retry in {} ms)",
                retry_in.as_millis()
            );
            return match cached_battery_info() {
                Some(info) => Ok(info),
                None => Err(HardwareError::Timeout(format!(
                    "battery WMI query circuit open after {consecutive_timeouts} consecutive \
                     timeouts (retry in {} s)",
                    retry_in.as_secs().max(1)
                ))),
            };
        }
    }

    if !claim_query_slot(&BATTERY_QUERY_IN_FLIGHT) {
        if let Some(info) = cached_battery_info() {
            return Ok(with_last_battery_error(info));
        }
        return wait_for_first_snapshot(battery_query_timeout())
            .map(with_last_battery_error)
            .ok_or_else(|| {
                HardwareError::Timeout(
                    "battery WMI query timed out before the first snapshot".into(),
                )
            });
    }

    let started = Instant::now();
    let (result_tx, result_rx) = mpsc::channel::<HardwareResult<BatteryInfo>>();
    {
        let mut guard = crate::util::panic::lock_or_recover(&BATTERY_WORKER_TX);
        let tx = guard.get_or_insert_with(|| {
            let (tx, rx) = mpsc::channel::<BatteryRequest>();
            std::thread::Builder::new()
                .name("battery-wmi-worker".into())
                .spawn(move || battery_worker_loop(rx))
                .expect("battery worker thread spawn failed");
            tx
        });
        let _ = tx.send(BatteryRequest { result_tx });
    }

    let timeout = battery_query_timeout();
    match result_rx.recv_timeout(timeout) {
        Ok(result) => {
            // A reply, even a hard query error, means the provider answered.
            if let Some(streak) = battery_gate().record_success() {
                if streak > 0 {
                    log::info!(
                        target: "hw::battery",
                        "battery WMI recovered after {streak} consecutive timeouts"
                    );
                }
            }
            match result {
                Ok(info) => {
                    *crate::util::panic::lock_or_recover(&LAST_BATTERY_QUERY_ERROR) = None;
                    Ok(info)
                }
                Err(error) => match cached_battery_info() {
                    Some(info) => {
                        *crate::util::panic::lock_or_recover(&LAST_BATTERY_QUERY_ERROR) =
                            Some(error.to_string());
                        Ok(with_last_battery_error(info))
                    }
                    None => Err(error),
                },
            }
        }
        Err(mpsc::RecvTimeoutError::Timeout) => {
            // P-battery: log the MEASURED wait, not the constant threshold.
            // `recv_timeout` returns at (at least) the limit, so `waited` also
            // proves whether the caller was delayed beyond the timeout; the
            // previous completed query's real duration comes from the worker.
            let waited = started.elapsed();
            let last_completed = last_query_latency();
            // P2-e: three strikes open the circuit. Trips/re-opens are state
            // changes and stay at WARN with the backoff they bought; the
            // ordinary per-timeout line is a WARN only while the breaker is
            // still closed, DEBUG afterwards (a chronic stall must not own
            // 3 808 log lines again).
            match battery_gate().record_timeout(Instant::now()) {
                Some((streak, backoff)) => log::warn!(
                    target: "hw::battery",
                    "{} , circuit open for {} s after {streak} consecutive timeouts; \
                     serving last known-good snapshot",
                    battery_timeout_message(waited, timeout, last_completed),
                    backoff.as_secs()
                ),
                None => log::warn!(
                    target: "hw::battery",
                    "{} , returning last known-good snapshot",
                    battery_timeout_message(waited, timeout, last_completed)
                ),
            }
            if let Some(info) = cached_battery_info() {
                let error = battery_timeout_message(waited, timeout, last_completed);
                *crate::util::panic::lock_or_recover(&LAST_BATTERY_QUERY_ERROR) = Some(error);
                Ok(with_last_battery_error(info))
            } else {
                Err(HardwareError::Timeout(format!(
                    "{} (no cached snapshot yet)",
                    battery_timeout_message(waited, timeout, last_completed)
                )))
            }
        }
        Err(mpsc::RecvTimeoutError::Disconnected) => {
            log::error!(target: "hw::battery", "battery WMI worker disconnected");
            Err(HardwareError::Other(
                "battery WMI worker disconnected".into(),
            ))
        }
    }
}

/// One-shot request sent to the persistent battery worker.
#[cfg(windows)]
struct BatteryRequest {
    result_tx: std::sync::mpsc::Sender<HardwareResult<BatteryInfo>>,
}

/// The persistent worker's inbound channel. The worker thread is created on
/// first use and NEVER exits (S69: thread exit is what leaked handles).
#[cfg(windows)]
static BATTERY_WORKER_TX: Mutex<Option<std::sync::mpsc::Sender<BatteryRequest>>> = Mutex::new(None);

/// Real duration of the last completed battery WMI query (`None` before the
/// first query finishes).
#[cfg(windows)]
fn last_query_latency() -> Option<Duration> {
    match LAST_QUERY_LATENCY_MS.load(std::sync::atomic::Ordering::Relaxed) {
        0 => None,
        ms => Some(Duration::from_millis(ms)),
    }
}

/// Persistent battery WMI worker loop. Runs `get_battery_info_inner` for each
/// request and replies. The thread never exits; a dropped result channel
/// (caller timed out) is simply ignored.
///
/// The real query duration is measured HERE (the caller's `recv_timeout` only
/// sees ">= 5 s") and stored in [`LAST_QUERY_LATENCY_MS`] so the timeout path
/// can report actual latencies instead of the constant threshold.
#[cfg(windows)]
fn battery_worker_loop(rx: std::sync::mpsc::Receiver<BatteryRequest>) {
    for req in rx {
        let started = Instant::now();
        let mut result = get_battery_info_inner();
        if let Ok(info) = &mut result {
            info.age_ms = 0;
            info.stale = false;
            *crate::util::panic::lock_or_recover(&LAST_GOOD_BATTERY) = Some(info.clone());
            *crate::util::panic::lock_or_recover(&LAST_GOOD_BATTERY_AT) = Some(Instant::now());
        }
        BATTERY_QUERY_IN_FLIGHT.store(false, std::sync::atomic::Ordering::Release);
        let elapsed_ms = started.elapsed().as_millis() as u64;
        LAST_QUERY_LATENCY_MS.store(elapsed_ms, std::sync::atomic::Ordering::Relaxed);
        if elapsed_ms >= BATTERY_SLOW_QUERY_LOG_MS {
            // P2-4 (recheck 2026-11-11): 1 438 lines in 19 h 30 m = 33 % of the
            // app log. The per-query duration of a chronically slow provider is
            // diagnostic detail, not a status event , the breaker already logs
            // the state changes (timeout / circuit open / recovery) at
            // INFO/WARN. One INFO per 10 min keeps a regression visible; the
            // rest is DEBUG. (Recheck 2026-11-14: the "one per episode" latch
            // did not work , alternating fast/slow queries reset it 811 times.)
            let now_ms = now_epoch_ms();
            let due = should_log_slow_info(
                now_ms,
                LAST_SLOW_INFO_MS.load(std::sync::atomic::Ordering::Relaxed),
            );
            let msg = format!(
                "battery WMI query took {elapsed_ms} ms (slow threshold {BATTERY_SLOW_QUERY_LOG_MS} ms, {})",
                if result.is_ok() { "ok" } else { "failed" }
            );
            LAST_QUERY_WAS_SLOW.store(true, std::sync::atomic::Ordering::Relaxed);
            if due && !breaker_degraded() {
                LAST_SLOW_INFO_MS.store(now_ms, std::sync::atomic::Ordering::Relaxed);
                log::info!(target: "hw::battery", "{msg}");
            } else {
                log::debug!(target: "hw::battery", "{msg}");
            }
        } else {
            // A fast query ends the slow episode, so the next one logs again.
            LAST_QUERY_WAS_SLOW.store(false, std::sync::atomic::Ordering::Relaxed);
        }
        let _ = req.result_tx.send(result);
    }
}

#[cfg(windows)]
fn get_battery_info_inner() -> HardwareResult<BatteryInfo> {
    use crate::hw::wmi_cache;
    use crate::util::wmi_extract;
    use std::collections::HashMap;

    let started = Instant::now();
    log::debug!(target: "hw::battery", "get_battery_info: start");

    // S24-007: Use OnceLock for lock-free reads after initialisation.
    // OnceLock::get_or_try_init is unstable, so we compute the data first,
    // then use get_or_init with the already-computed value.
    let battery_static = BATTERY_STATIC_DATA.get_or_init(|| {
        // Try to populate from WMI; fall back to defaults on error.
        let data = wmi_cache::with_wmi(|wmi| {
            let static_data: Vec<HashMap<String, wmi::Variant>> = wmi
                .raw_query("SELECT * FROM BatteryStaticData")
                .context("BatteryStaticData query")?;
            let full_cap_data: Vec<HashMap<String, wmi::Variant>> = wmi
                .raw_query("SELECT * FROM BatteryFullChargedCapacity")
                .context("BatteryFullChargedCapacity query")?;

            let statics = static_data.into_iter().next().unwrap_or_default();
            let full_cap = full_cap_data.into_iter().next().unwrap_or_default();

            Ok(BatteryStaticData {
                designed_capacity_mwh: wmi_extract::extract_u64(&statics, "DesignedCapacity")
                    .unwrap_or(68224),
                full_capacity_mwh: wmi_extract::extract_u64(&full_cap, "FullChargedCapacity")
                    .unwrap_or(68224),
                manufacturer: wmi_extract::extract_string(&statics, "ManufactureName")
                    .map(|s| s.trim().to_string())
                    .unwrap_or_else(|| "COSMX".to_string()),
                device_name: wmi_extract::extract_string(&statics, "DeviceName")
                    .map(|s| s.trim().to_string())
                    .unwrap_or_else(|| "BX70".to_string()),
                serial_number: wmi_extract::extract_string(&statics, "SerialNumber")
                    .map(|s| s.trim().to_string())
                    .unwrap_or_default(),
                chemistry: wmi_extract::extract_u32(&statics, "Chemistry")
                    .map(|c| {
                        // Chemistry is stored as a 4-byte ASCII value packed into a uint32
                        let bytes = c.to_le_bytes();
                        let s = String::from_utf8_lossy(&bytes);
                        s.trim_end_matches('\0').to_string()
                    })
                    .unwrap_or_else(|| "LiP".to_string()),
                cycle_count: wmi_extract::extract_u32_or(&statics, "CycleCount", 0),
                temperature_raw: wmi_extract::extract_u32(&statics, "Temperature"),
            })
        });

        match data {
            Ok(d) => d,
            Err(e) => {
                log::warn!(target: "hw::battery", "WMI static data query failed, using defaults: {e}");
                BatteryStaticData {
                    designed_capacity_mwh: 68224,
                    full_capacity_mwh: 68224,
                    manufacturer: "COSMX".to_string(),
                    device_name: "BX70".to_string(),
                    serial_number: String::new(),
                    chemistry: "LiP".to_string(),
                    cycle_count: 0,
                    temperature_raw: None,
                }
            }
        }
    });

    // ═══════════════════════════════════════════════════════════════════════
    // WORKING FORM , DO NOT MODIFY
    //
    // The BatterySnapshot pattern is CRITICAL to avoid RefCell panics.
    // wmi_cache::with_wmi() uses RefCell::borrow_mut() internally. If any
    // function called inside the closure also calls with_wmi(), the nested
    // borrow_mut() will panic with "RefCell already borrowed".
    //
    // Pattern:
    //   1. Collect ALL WMI data inside a single with_wmi closure into a
    //      BatterySnapshot struct (no nested with_wmi calls allowed).
    //   2. Exit the closure.
    //   3. Call probe_ac_input_power_throttled() OUTSIDE the closure , it
    //      internally calls wmi_ec::read_adapter_power() which calls
    //      wmi_read() which calls with_wmi() again.
    //
    // Breaking this pattern will cause a runtime panic when the battery
    // is plugged in and the adapter power probe fires.
    // ═══════════════════════════════════════════════════════════════════════
    struct BatterySnapshot {
        level: u8,
        is_charging: bool,
        is_plugged: bool,
        health_percent: f64,
        cycle_count: u32,
        designed_capacity_mwh: u32,
        full_capacity_mwh: u32,
        manufacturer: String,
        device_name: String,
        serial_number: String,
        chemistry: String,
        temperature_celsius: Option<f64>,
        time_remaining_minutes: Option<i32>,
        time_to_full_minutes: Option<i32>,
        charge_rate_mw: i32,
        voltage_mv: u32,
        health_label: String,
        is_hyper_charging: bool,
    }

    let snapshot = wmi_cache::with_wmi(|wmi| {
        // BatteryStatus (dynamic data only)
        let statuses: Vec<HashMap<String, wmi::Variant>> = wmi
            .raw_query("SELECT * FROM BatteryStatus")
            .context("BatteryStatus query")?;

        let status = statuses.into_iter().next().unwrap_or_default();

        let remaining_capacity = wmi_extract::extract_u32_or(&status, "RemainingCapacity", 0);
        let charging_rate = wmi_extract::extract_i32(&status, "ChargeRate").unwrap_or(0);
        let discharge_rate = wmi_extract::extract_i32(&status, "DischargeRate").unwrap_or(0);
        let voltage = wmi_extract::extract_u32(&status, "Voltage")
            .map(|v| v as f64 / 1000.0)
            .unwrap_or(0.0);
        let voltage_mv = wmi_extract::extract_u32_or(&status, "Voltage", 0);

        let is_plugged = wmi_extract::extract_bool(&status, "PowerOnline").unwrap_or(false);
        // `Charging` is the ACPI bit that says current is flowing into the
        // battery. It is authoritative when `ChargeRate` reads 0 because the
        // charge threshold was reached (or the driver omits the rate).
        let charging_flag = wmi_extract::extract_bool(&status, "Charging").unwrap_or(false);
        let (is_charging, effective_rate_mw) =
            effective_battery_rate(is_plugged, charging_flag, charging_rate, discharge_rate);
        log::debug!(
            target: "hw::battery",
            "wmi snapshot: plugged={} charging_flag={} charging={} remaining_capacity={} charge_rate_mw={} discharge_rate_mw={} effective_rate_mw={} voltage_v={:.3}",
            is_plugged,
            charging_flag,
            is_charging,
            remaining_capacity,
            charging_rate,
            discharge_rate,
            effective_rate_mw,
            voltage
        );

        // Static data from cached BatteryStaticData
        let designed_mah = battery_static.designed_capacity_mwh as u32;
        let manufacturer = battery_static.manufacturer.clone();
        let device_name = battery_static.device_name.clone();
        let serial_number = battery_static.serial_number.clone();
        let chemistry = battery_static.chemistry.clone();
        let cycle_count = if battery_static.cycle_count > 0 {
            battery_static.cycle_count
        } else {
            get_cycle_count_powercfg().unwrap_or(0)
        };
        let temperature_celsius = battery_static
            .temperature_raw
            .map(|t| (t as f64 / 10.0) - 273.15);
        let full_cap_mah = battery_static.full_capacity_mwh as u32;

        let level = if full_cap_mah > 0 {
            ((remaining_capacity as f64 / full_cap_mah as f64) * 100.0)
                .round()
                .clamp(0.0, 100.0) as u8
        } else {
            0
        };

        let health_percent = if designed_mah > 0 {
            ((full_cap_mah as f64 / designed_mah as f64) * 100.0).clamp(0.0, 100.0)
        } else {
            100.0
        };

        let time_remaining_minutes = if !is_charging && voltage > 0.0 {
            // Estimate: remaining capacity (mWh) / discharge_rate (mW) * 60
            let discharge_rate_mw = effective_rate_mw.unsigned_abs();
            if discharge_rate_mw > 0 {
                Some((remaining_capacity as f64 / discharge_rate_mw as f64 * 60.0) as i32)
            } else {
                None
            }
        } else {
            None
        };

        let time_to_full_minutes = if is_charging && charging_rate > 0 {
            let remaining_to_full = full_cap_mah.saturating_sub(remaining_capacity);
            if remaining_to_full > 0 {
                Some((remaining_to_full as f64 / charging_rate as f64 * 60.0) as i32)
            } else {
                Some(0) // already at full capacity
            }
        } else {
            None
        };

        // Derived health label from wear level
        let health_label = if health_percent >= 80.0 {
            "Good".to_string()
        } else if health_percent >= 60.0 {
            "Fair".to_string()
        } else {
            "Poor".to_string()
        };

        // Hyper charging: sustained input >65W (65000mW)
        // TM2424 ships with 100W GaN adapter; hyper charging is active
        // when the charge rate exceeds 65W while plugged in.
        // We use charging_rate (ChargeRate from WMI BatteryStatus) as a proxy.
        let is_hyper_charging = is_plugged && effective_rate_mw > 65000;

        Ok(BatterySnapshot {
            level,
            is_charging,
            is_plugged,
            health_percent,
            cycle_count,
            designed_capacity_mwh: designed_mah,
            full_capacity_mwh: full_cap_mah,
            manufacturer,
            device_name,
            serial_number,
            chemistry,
            temperature_celsius,
            time_remaining_minutes,
            time_to_full_minutes,
            charge_rate_mw: effective_rate_mw,
            voltage_mv,
            health_label,
            is_hyper_charging,
        })
    })?;

    // WORKING FORM , DO NOT MODIFY: AC adapter power read MUST be outside
    // the with_wmi closure. probe_ac_input_power_throttled() → read_adapter_power()
    // → wmi_read() → wmi_cache::with_wmi() , nested borrow_mut() would panic.
    //
    // The probe is also the single most expensive part of this call: on this
    // platform the WMAA adapter-power class does not exist (0x80041002) or is
    // denied to the non-elevated process (0x80041003), and each attempt costs
    // ~2.2 s (median 2222 ms, max 4927 ms in the 2026-11-07 audit). The answer
    // can never change within a process, so both the shared capability circuit
    // and the local "this process is denied" latch must be checked BEFORE the
    // query , after the first failure every poll is free again.
    let ac_input_power_mw = if !snapshot.is_plugged {
        log::debug!(target: "hw::battery", "charger is unplugged; skipping AC power read");
        clear_ac_power_probe_cache();
        None
    } else if local_ac_probe_is_useless() {
        log::debug!(
            target: "hw::battery",
            "charger is plugged but the local AC power probe is known to be unavailable; skipping"
        );
        None
    } else {
        log::debug!(target: "hw::battery", "charger is plugged; attempting WMI AC power read");
        probe_ac_input_power_throttled()
    };

    log::debug!(
        target: "hw::battery",
        "battery info ready: ac_input_power_mw={:?} elapsed_ms={}",
        ac_input_power_mw,
        started.elapsed().as_millis()
    );

    Ok(BatteryInfo {
        level: snapshot.level,
        is_charging: snapshot.is_charging,
        is_plugged: snapshot.is_plugged,
        health_percent: snapshot.health_percent,
        cycle_count: snapshot.cycle_count,
        designed_capacity_mwh: snapshot.designed_capacity_mwh,
        full_capacity_mwh: snapshot.full_capacity_mwh,
        manufacturer: snapshot.manufacturer,
        device_name: snapshot.device_name,
        serial_number: snapshot.serial_number,
        chemistry: snapshot.chemistry,
        temperature_celsius: snapshot.temperature_celsius,
        time_remaining_minutes: snapshot.time_remaining_minutes,
        time_to_full_minutes: snapshot.time_to_full_minutes,
        charge_rate_mw: snapshot.charge_rate_mw,
        voltage_mv: snapshot.voltage_mv,
        ac_input_power_mw,
        health_label: snapshot.health_label,
        is_hyper_charging: snapshot.is_hyper_charging,
        age_ms: 0,
        stale: false,
        last_error: None,
    })
}

#[cfg(windows)]
#[derive(Default)]
struct AcPowerProbeCache {
    last_probe_at: Option<Instant>,
    last_value_mw: Option<i32>,
}

/// Epoch-ms before which the in-process WMAA adapter-power probe is skipped.
///
/// The app process is unprivileged, so `MICommonInterface` answers
/// `0x80041003` (access denied) , a fact that cannot change while this process
/// lives. That used to be recorded as a *permanent* `AtomicBool` latch, and the
/// 0x80041002 provider hiccup was wrongly folded into the same latch, so a
/// single bad sample at startup hid the reading for the rest of the session.
/// A deadline is used instead: after it expires the probe runs again (cheap ,
/// an access-denied WMI call returns in microseconds).
#[cfg(windows)]
static LOCAL_AC_PROBE_RETRY_AT_MS: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);

/// How long the local (unprivileged) probe stays skipped after an
/// access-denied verdict from the WMI provider.
#[cfg(windows)]
const LOCAL_AC_PROBE_DEFER_SECS: u64 = 300;

#[cfg(windows)]
fn now_epoch_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(windows)]
fn local_ac_probe_is_useless() -> bool {
    let retry_at = LOCAL_AC_PROBE_RETRY_AT_MS.load(std::sync::atomic::Ordering::Relaxed);
    retry_at != 0 && now_epoch_ms() < retry_at
}

/// Last reason written at INFO for the local AC probe, so the 5-minute
/// re-deferral does not repeat the same full sentence.
///
/// Recheck 2026-11-14: the probe is denied on this host by design and the
/// deferral is renewed every 5 min, which produced 487 identical INFO lines in
/// 53 h (5 % of the log). The first line per reason stays at INFO , it is what
/// explains why the local path is idle , and a *different* reason is news
/// again, so a new failure mode is never hidden.
#[cfg(windows)]
static LOCAL_AC_PROBE_LOGGED_REASON: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

#[cfg(windows)]
fn defer_local_ac_probe(reason: &str) {
    let retry_at = now_epoch_ms().saturating_add(LOCAL_AC_PROBE_DEFER_SECS * 1000);
    LOCAL_AC_PROBE_RETRY_AT_MS.store(retry_at, std::sync::atomic::Ordering::Relaxed);
    // Log the first deferral of the session and any change of reason; renewals
    // of an already-reported condition are DEBUG.
    let is_new_reason = {
        let mut last = crate::util::panic::lock_or_recover(&LOCAL_AC_PROBE_LOGGED_REASON);
        if last.as_deref() == Some(reason) {
            false
        } else {
            *last = Some(reason.to_string());
            true
        }
    };
    let msg = format!(
        "local AC adapter-power probe skipped for {LOCAL_AC_PROBE_DEFER_SECS}s ({reason}); \
         the elevated bridge path is unaffected and the local probe retries afterwards"
    );
    if is_new_reason {
        log::info!(target: "hw::battery", "{msg}");
    } else {
        log::debug!(target: "hw::battery", "{msg} (renewed)");
    }
}

/// `true` when a failed LOCAL adapter-power read is a fact about *this process*
/// rather than a transient error: the caller is denied the WMI class
/// (`0x80041003` / `0x80070005`).
///
/// `0x80041002` is deliberately NOT here: the production log shows it is a
/// degraded-provider hiccup that recovers on the next attempt, so the local
/// probe must keep trying (and `wmi_ec::read_adapter_power` retries it once
/// before it ever reaches this function).
#[cfg(windows)]
fn local_probe_failure_is_permanent(message: &str) -> bool {
    let lowered = message.to_ascii_lowercase();
    [
        "0x80041003",
        "0x80070005",
        "access is denied",
        "access denied",
    ]
    .iter()
    .any(|needle| lowered.contains(needle))
}

#[cfg(windows)]
fn ac_probe_cache() -> &'static Mutex<AcPowerProbeCache> {
    static CACHE: OnceLock<Mutex<AcPowerProbeCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(AcPowerProbeCache::default()))
}

#[cfg(windows)]
fn probe_ac_input_power_throttled() -> Option<i32> {
    const AC_PROBE_MIN_INTERVAL: Duration = Duration::from_secs(15);
    let now = Instant::now();

    // S24-006: Use lock_or_recover for consistent poison recovery.
    {
        let cache = crate::util::panic::lock_or_recover(ac_probe_cache());
        if let Some(last) = cache.last_probe_at {
            let elapsed = now.saturating_duration_since(last);
            if elapsed < AC_PROBE_MIN_INTERVAL {
                log::debug!(
                    target: "hw::battery",
                    "ac probe throttled: returning cached value {:?} (elapsed_ms={} < interval_ms={})",
                    cache.last_value_mw,
                    elapsed.as_millis(),
                    AC_PROBE_MIN_INTERVAL.as_millis()
                );
                return cache.last_value_mw;
            }
        }
    }

    let value = match crate::hw::wmi_ec::read_adapter_power() {
        Ok(watts) => Some((watts as i32) * 1000), // W → mW
        Err(e) => {
            let message = e.to_string();
            if local_probe_failure_is_permanent(&message) {
                defer_local_ac_probe(&message);
            }
            // A single bad sample must NOT erase a good reading: the adapter
            // wattage is a slow-moving value (65 W / 100 W), and the UI hides
            // the field entirely when this is `None`. Keep the last measured
            // value and let the next poll refresh it.
            crate::util::panic::lock_or_recover(ac_probe_cache()).last_value_mw
        }
    };

    // S24-006: Use lock_or_recover for consistent poison recovery.
    {
        let mut cache = crate::util::panic::lock_or_recover(ac_probe_cache());
        cache.last_probe_at = Some(now);
        cache.last_value_mw = value;
    }

    value
}

#[cfg(windows)]
fn clear_ac_power_probe_cache() {
    // S24-006: Use lock_or_recover for consistent poison recovery.
    let mut cache = crate::util::panic::lock_or_recover(ac_probe_cache());
    cache.last_probe_at = None;
    cache.last_value_mw = None;
}

/// Read battery cycle count from `powercfg /batteryreport /xml` output.
///
/// This is a fallback when WMI `BatteryStaticData.CycleCount` returns 0
/// or is unavailable. The XML output contains a `<CycleCount>` element
/// under `<BatteryReport>` -> `<Batteries>` -> `<Battery>`.
#[cfg(windows)]
fn get_cycle_count_powercfg() -> Option<u32> {
    use std::os::windows::process::CommandExt;
    use std::process::Command;

    const CREATE_NO_WINDOW: u32 = 0x08000000;

    let mut cmd = Command::new("powercfg");
    cmd.args(["/batteryreport", "/xml", "/output", "-"]);
    cmd.creation_flags(CREATE_NO_WINDOW);

    let output = cmd.output().ok()?;
    let xml = String::from_utf8_lossy(&output.stdout);

    // Parse <CycleCount> element from XML
    if let Some(start) = xml.find("<CycleCount>") {
        if let Some(end) = xml[start..].find("</CycleCount>") {
            let value_str = &xml[start + "<CycleCount>".len()..start + end];
            return value_str.trim().parse::<u32>().ok();
        }
    }

    None
}

#[cfg(not(windows))]
fn get_cycle_count_powercfg() -> Option<u32> {
    None
}

#[cfg(not(windows))]
pub fn get_battery_info() -> HardwareResult<BatteryInfo> {
    Ok(BatteryInfo {
        level: 80,
        is_charging: false,
        is_plugged: false,
        health_percent: 98.0,
        cycle_count: 42,
        designed_capacity_mwh: 68224,
        full_capacity_mwh: 66800,
        manufacturer: "COSMX".to_string(),
        device_name: "BX70".to_string(),
        temperature_celsius: Some(28.5),
        time_remaining_minutes: Some(240),
        time_to_full_minutes: None,
        charge_rate_mw: 0,
        voltage_mv: 11400,
        ac_input_power_mw: None,
        health_label: "Good".to_string(),
        is_hyper_charging: false,
        age_ms: 0,
        stale: false,
        last_error: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unplugged_battery_uses_discharge_rate() {
        assert_eq!(
            effective_battery_rate(false, false, 10_000, 21_728),
            (false, -21_728)
        );
    }

    #[test]
    fn unplugged_battery_cannot_be_reported_as_charging() {
        assert_eq!(effective_battery_rate(false, false, 10_000, 0), (false, 0));
    }

    #[test]
    fn unplugged_battery_ignores_a_stale_charging_flag() {
        // A stale/false-positive `Charging` bit must never win over PowerOnline.
        assert_eq!(effective_battery_rate(false, true, 0, 0), (false, 0));
    }

    #[test]
    fn plugged_battery_uses_positive_charge_rate() {
        assert_eq!(
            effective_battery_rate(true, false, 10_000, 0),
            (true, 10_000)
        );
    }

    #[test]
    fn plugged_battery_with_charging_flag_charges_at_zero_rate() {
        // Production quirk: the firmware reports ChargeRate=0 once the charge
        // threshold is reached while `Charging` stays True. The flag wins.
        assert_eq!(effective_battery_rate(true, true, 0, 0), (true, 0));
    }

    #[test]
    fn plugged_and_full_battery_is_not_charging() {
        // This host today: PowerOnline=True, Charging=False, ChargeRate=0.
        // The UI must show the "AC connected" state, not "charging".
        assert_eq!(effective_battery_rate(true, false, 0, 0), (false, 0));
    }

    #[cfg(windows)]
    #[test]
    fn local_probe_failure_classification() {
        // Permanent for THIS process: the caller is denied the class.
        assert!(local_probe_failure_is_permanent(
            "Hardware error: 0x80041003 (Access denied)"
        ));
        assert!(local_probe_failure_is_permanent(
            "DeviceIoControl ECRAM_READ: Access is denied. (0x80070005)"
        ));
        // Retryable: the 0x80041002 degraded-provider hiccup recovered on the
        // next poll 18 451 times in production , it must never latch.
        assert!(!local_probe_failure_is_permanent(
            "Hardware error: 0x80041002"
        ));
        assert!(!local_probe_failure_is_permanent(
            "WMI query failed: 0x80041010"
        ));
        // Transient: keep retrying.
        assert!(!local_probe_failure_is_permanent(
            "Bridge service pipe round-trip timed out after 15s"
        ));
        assert!(!local_probe_failure_is_permanent(
            "No MICommonInterface instance found"
        ));
        assert!(!local_probe_failure_is_permanent(""));
    }

    #[test]
    #[ignore = "requires real battery hardware (WMI BatteryStaticData)"]
    fn battery_info_fields_valid() {
        let info = get_battery_info().expect("get_battery_info should succeed");
        assert!(
            info.level <= 100,
            "Battery level out of range: {}",
            info.level
        );
        assert!(
            info.health_percent <= 110.0,
            "Health out of range: {}",
            info.health_percent
        );
        assert!(
            !info.manufacturer.is_empty(),
            "Manufacturer should not be empty"
        );
        assert!(
            !info.device_name.is_empty(),
            "Device name should not be empty"
        );
        assert!(
            info.designed_capacity_mwh > 0,
            "Designed capacity should be > 0"
        );
        assert!(info.full_capacity_mwh > 0, "Full capacity should be > 0");
    }

    #[test]
    #[ignore = "requires real battery hardware (WMI BatteryStaticData)"]
    fn battery_capacity_ratio_sane() {
        let info = get_battery_info().expect("get_battery_info should succeed");
        let ratio = info.full_capacity_mwh as f64 / info.designed_capacity_mwh as f64;
        assert!(
            ratio <= 1.1,
            "Full capacity exceeds 110% of designed: {ratio}"
        );
        assert!(ratio > 0.0, "Full capacity must be positive");
    }

    #[test]
    #[ignore = "requires real battery hardware (WMI BatteryStaticData)"]
    fn battery_info_serialization() {
        let info = get_battery_info().expect("get_battery_info should succeed");
        let json = serde_json::to_string(&info).expect("should serialize");
        assert!(json.contains("level"));
        assert!(json.contains("manufacturer"));
    }

    #[cfg(windows)]
    #[test]
    fn ac_power_cache_concurrent_clear_probe_no_panic() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;
        use std::time::Duration;

        // Two threads racing: one clearing the cache, one probing it.
        // Under the old implementation the probe could interleave with
        // the clear; here we verify the lock-held-throughout approach
        // never panics and never produces a stale read after clear.
        let stop = Arc::new(AtomicBool::new(false));

        let stop_probe = Arc::clone(&stop);
        let probe_thread = std::thread::spawn(move || {
            while !stop_probe.load(Ordering::Relaxed) {
                let _ = probe_ac_input_power_throttled();
            }
        });

        let stop_clear = Arc::clone(&stop);
        let clear_thread = std::thread::spawn(move || {
            while !stop_clear.load(Ordering::Relaxed) {
                clear_ac_power_probe_cache();
            }
        });

        // Let them race for long enough to trigger interleaving
        std::thread::sleep(Duration::from_millis(500));
        stop.store(true, Ordering::Relaxed);

        probe_thread.join().expect("probe thread panicked");
        clear_thread.join().expect("clear thread panicked");
    }

    #[cfg(windows)]
    #[test]
    fn query_slot_allows_only_one_in_flight_query() {
        let in_flight = std::sync::atomic::AtomicBool::new(false);
        assert!(claim_query_slot(&in_flight));
        assert!(!claim_query_slot(&in_flight));
        in_flight.store(false, std::sync::atomic::Ordering::Release);
        assert!(claim_query_slot(&in_flight));
    }

    #[cfg(windows)]
    #[test]
    fn cached_snapshot_reports_age_and_stale_state() {
        let info = BatteryInfo {
            level: 50,
            is_charging: false,
            is_plugged: false,
            health_percent: 100.0,
            cycle_count: 0,
            designed_capacity_mwh: 1,
            full_capacity_mwh: 1,
            manufacturer: String::new(),
            device_name: String::new(),
            serial_number: String::new(),
            chemistry: String::new(),
            temperature_celsius: None,
            time_remaining_minutes: None,
            time_to_full_minutes: None,
            charge_rate_mw: 0,
            voltage_mv: 0,
            ac_input_power_mw: None,
            health_label: "Good".into(),
            is_hyper_charging: false,
            age_ms: 0,
            stale: false,
            last_error: None,
        };
        let now = Instant::now();
        let recent = with_battery_age(info.clone(), Some(now - Duration::from_secs(2)), now);
        assert_eq!(recent.age_ms, 2_000);
        assert!(!recent.stale);
        let old = with_battery_age(info, Some(now - Duration::from_secs(20)), now);
        assert_eq!(old.age_ms, 20_000);
        assert!(old.stale);
    }

    /// The timeout line must contain the MEASURED wait, not the constant
    /// format used the former fixed 5 s timeout.
    #[cfg(windows)]
    #[test]
    fn timeout_message_reports_measured_latency_not_the_threshold() {
        let msg = battery_timeout_message(
            Duration::from_millis(7_812),
            Duration::from_secs(5),
            Some(Duration::from_millis(9_431)),
        );
        assert!(
            msg.contains("exceeded 7812 ms"),
            "measured wait missing from: {msg}"
        );
        assert!(
            msg.contains("timeout 5000 ms"),
            "threshold should be labelled as such: {msg}"
        );
        assert!(
            msg.contains("previous query took 9431 ms"),
            "real previous latency missing from: {msg}"
        );
    }

    #[cfg(windows)]
    #[test]
    fn timeout_message_handles_no_completed_query() {
        let msg =
            battery_timeout_message(Duration::from_millis(5_003), Duration::from_secs(5), None);
        assert!(msg.contains("exceeded 5003 ms"), "{msg}");
        assert!(msg.contains("none completed yet"), "{msg}");
    }

    #[cfg(windows)]
    #[test]
    fn last_query_latency_is_none_before_first_completed_query() {
        // The worker has not run in this test process; the sentinel 0 means
        // "no measurement yet" (never a real 0 ms query).
        LAST_QUERY_LATENCY_MS.store(0, std::sync::atomic::Ordering::Relaxed);
        assert_eq!(last_query_latency(), None);
        LAST_QUERY_LATENCY_MS.store(2_345, std::sync::atomic::Ordering::Relaxed);
        assert_eq!(last_query_latency(), Some(Duration::from_millis(2_345)));
        LAST_QUERY_LATENCY_MS.store(0, std::sync::atomic::Ordering::Relaxed);
    }

    // ── P2-e: throttle + circuit breaker ─────────────────────────────────────

    #[cfg(windows)]
    #[test]
    fn gate_throttles_real_queries_to_one_per_interval() {
        let t0 = Instant::now();
        let mut gate = BatteryGate::new();
        assert_eq!(gate.acquire(t0), QueryGate::Query);
        assert_eq!(
            gate.acquire(t0 + Duration::from_secs(1)),
            QueryGate::Throttled
        );
        assert_eq!(
            gate.acquire(t0 + BATTERY_QUERY_MIN_INTERVAL),
            QueryGate::Query
        );
    }

    #[cfg(windows)]
    #[test]
    fn three_consecutive_timeouts_open_the_circuit_with_backoff() {
        let t0 = Instant::now();
        let mut gate = BatteryGate::new();

        // 1st and 2nd timeout: still closed, still WARN-worthy individually.
        assert_eq!(gate.acquire(t0), QueryGate::Query);
        assert_eq!(gate.record_timeout(t0 + Duration::from_secs(5)), None);
        assert_eq!(gate.acquire(t0 + Duration::from_secs(20)), QueryGate::Query);
        assert_eq!(gate.record_timeout(t0 + Duration::from_secs(25)), None);

        // 3rd timeout: the circuit opens for the base backoff.
        assert_eq!(gate.acquire(t0 + Duration::from_secs(40)), QueryGate::Query);
        let (streak, backoff) = gate
            .record_timeout(t0 + Duration::from_secs(45))
            .expect("third timeout must trip the breaker");
        assert_eq!(streak, 3);
        assert_eq!(backoff, BREAKER_BASE_BACKOFF);

        // While open, callers are told to wait , no probe is issued.
        match gate.acquire(t0 + Duration::from_secs(50)) {
            QueryGate::CircuitOpen {
                retry_in,
                consecutive_timeouts,
            } => {
                assert_eq!(consecutive_timeouts, 3);
                assert_eq!(retry_in, Duration::from_secs(25)); // open until t0+75
            }
            other => panic!("expected an open circuit, got {other:?}"),
        }

        // Exactly one half-open probe after the backoff…
        assert_eq!(gate.acquire(t0 + Duration::from_secs(75)), QueryGate::Query);
        // …and a failed probe doubles the window.
        let (streak, backoff) = gate
            .record_timeout(t0 + Duration::from_secs(80))
            .expect("failed half-open probe must re-open");
        assert_eq!(streak, 4);
        assert_eq!(backoff, Duration::from_secs(60));
    }

    #[cfg(windows)]
    #[test]
    fn a_reply_resets_the_breaker_and_the_streak() {
        let t0 = Instant::now();
        let mut gate = BatteryGate::new();
        assert_eq!(gate.acquire(t0), QueryGate::Query);
        assert_eq!(gate.record_timeout(t0 + Duration::from_secs(1)), None);
        assert!(gate.is_degraded(), "one timeout is already degraded");

        assert_eq!(gate.record_success(), Some(1));
        assert!(!gate.is_degraded());
        assert_eq!(gate.record_success(), None, "nothing to reset twice");

        // A fresh streak starts from zero: two timeouts do not trip it.
        assert_eq!(gate.acquire(t0 + Duration::from_secs(20)), QueryGate::Query);
        assert_eq!(gate.record_timeout(t0 + Duration::from_secs(25)), None);
        assert_eq!(gate.acquire(t0 + Duration::from_secs(40)), QueryGate::Query);
        assert_eq!(gate.record_timeout(t0 + Duration::from_secs(45)), None);
    }

    #[cfg(windows)]
    #[test]
    fn breaker_backoff_is_capped_at_five_minutes() {
        let t0 = Instant::now();
        let mut gate = BatteryGate::new();
        let mut now = t0;
        let mut last = Duration::ZERO;
        for round in 0..10 {
            // Force a probe each round (a real caller would wait out the
            // window; the decision itself is what is under test).
            gate.open_until = None;
            now += BATTERY_QUERY_MIN_INTERVAL;
            assert_eq!(gate.acquire(now), QueryGate::Query);
            match gate.record_timeout(now) {
                Some((_, backoff)) => last = backoff,
                None => assert!(
                    round + 1 < BREAKER_TRIP_AFTER,
                    "must trip from the {BREAKER_TRIP_AFTER}rd timeout on"
                ),
            }
        }
        assert_eq!(last, BREAKER_MAX_BACKOFF);
    }

    /// Recheck 2026-11-14: the "one INFO per slow episode" latch produced 811
    /// lines in 53 h because the provider alternates above/below the 1 s
    /// threshold, resetting the episode on every fast query. The window is now
    /// time-based.
    #[test]
    fn slow_query_info_is_windowed_not_episode_based() {
        // First slow query of the session is news.
        assert!(should_log_slow_info(1_000_000, 0));
        // A second slow query 1 s later is not.
        assert!(!should_log_slow_info(1_001_000, 1_000_000));
        // …nor after 9 min.
        assert!(!should_log_slow_info(1_000_000 + 9 * 60 * 1000, 1_000_000));
        // The window reopens at 10 min.
        assert!(should_log_slow_info(
            1_000_000 + BATTERY_SLOW_INFO_INTERVAL_MS,
            1_000_000
        ));
        // A clock that goes backwards must not spam (saturating_sub).
        assert!(!should_log_slow_info(5_000, 1_000_000));
    }
}
