/**
 * Hardware-related type definitions.
 *
 * These types match the Rust structs in `src-tauri/src/hw/` and are used
 * across the frontend. Extracted from `src/hooks/useHardware.ts` (S28-003).
 */

export type PerformanceMode =
  | 'silence'
  | 'balance'
  | 'turbo'
  | 'smart'
  | 'long_battery'
  | 'decepticon'
  | 'smart_acceleration'
  | 'overdrive'
  | 'overdrive_high'
  | 'overdrive_max'
  | 'smart_adaptive';

export interface PerformanceResult {
  success: boolean;
  partial: boolean;
  reason: string | null;
  method: string;
  mode: PerformanceMode;
}

export interface SystemInfo {
  cpu_name: string;
  cpu_cores: number;
  cpu_threads: number;
  cpu_usage: number;
  gpu_name: string;
  gpu_usage: number;
  vram_used_mb: number;
  ram_total_gb: number;
  ram_used_gb: number;
  os_version: string;
}

export interface ProcessInfo {
  name: string;
  pid: number;
  cpu_percent: number;
  memory_mb: number;
}

/** Per-process entry returned by the global task-manager command. */
export interface ProcessTaskInfo {
  name: string;
  pid: number;
  cpu_percent: number;
  memory_mb: number;
  gpu_percent: number;
  npu_percent: number;
  thread_count: number;
}

/** Network interface throughput sample (bytes/sec, up+down combined). */
export interface NetworkInterfaceSample {
  name: string;
  bytes_per_sec: number;
}

export interface BatteryInfo {
  level: number;
  is_charging: boolean;
  is_plugged: boolean;
  health_percent: number;
  cycle_count: number;
  designed_capacity_mwh: number;
  full_capacity_mwh: number;
  manufacturer: string;
  device_name: string;
  serial_number: string;
  chemistry: string;
  temperature_celsius: number | null;
  time_remaining_minutes: number | null;
  /** Estimated minutes until fully charged. Null when not charging. */
  time_to_full_minutes: number | null;
  /** Positive = charge rate in mW; negative = discharge rate in mW; 0 = unknown */
  charge_rate_mw: number;
  /** Current battery voltage in millivolts. 0 = unavailable. */
  voltage_mv: number;
  /** AC adapter input power in milliwatts. Null when not plugged in or when the
   * ECRAM register offset for this laptop has not yet been confirmed. */
  ac_input_power_mw: number | null;
  /** Age of the backend snapshot at response time; absent on legacy/mocks. */
  age_ms?: number;
  /** Whether the backend snapshot exceeded its freshness window. */
  stale?: boolean;
  /** Latest backend WMI refresh failure while this cached snapshot is served. */
  last_error?: string | null;
}

export interface AiBrightnessConfig {
  enabled: boolean;
  min_brightness: number; // 5-80
  max_brightness: number; // 20-100
  sensitivity: number; // 10-200
  smoothing: number; // 0-90
  /** "curve" (fixed formula) or "smart" (learned user-preference curve). */
  mode: 'curve' | 'smart';
}

/** Advanced-color (HDR) state of one connected display. */
export interface HdrDisplayState {
  /** GDI device name, e.g. `\\.\DISPLAY1`. */
  device: string;
  /** Monitor friendly name when Windows exposes one. */
  label: string;
  /** `advancedColorSupported` , the display can do HDR / wide colour gamut. */
  supported: boolean;
  /** `advancedColorEnabled` , HDR is currently on for this display. */
  enabled: boolean;
}

export interface DisplayInfo {
  brightness: number;
  hdr_enabled: boolean;
  /** At least one connected display reports HDR support; the toggle is disabled otherwise. */
  hdr_supported?: boolean;
  /** Per-display HDR state, so "HDR enabled" can say which monitor it means. */
  hdr_displays?: HdrDisplayState[];
  refresh_rate_hz: number;
  /** All Hz values supported at the current resolution. */
  available_refresh_rates: number[];
  /** True when current Hz is the max , Windows 11 DRR activates automatically. */
  dynamic_refresh_rate_capable: boolean;
  /** Intel PSR2 DRRS , driver-level automatic 60↔120 Hz switching. */
  adaptive_refresh_rate: boolean;
  /**
   * The DRRS value was written during this boot: the registry holds the new
   * intent but the driver only loads it on restart. There is no API to observe
   * the switching, so this is the only honest state.
   */
  adaptive_refresh_rate_pending_reboot?: boolean;
  ai_brightness: boolean;
  ai_brightness_config: AiBrightnessConfig;
  /** Current ambient illuminance from the light sensor (lux). Null when unavailable. */
  ambient_lux: number | null;
  /** Sensor diagnosis + persisted last-fresh reading (absent on older payloads). */
  ambient_sensor?: {
    state: 'available' | 'no_sensor' | 'frozen_report' | 'unknown';
    last_fresh_ms: number | null;
  };
  /**
   * Which backend actually writes brightness (P10). `wmi-fallback` means the
   * Intel driver loaded ControlLib.dll but exposed no IGCL device, so hardware
   * brightness control is unavailable and WMI is used instead.
   */
  brightness_source?: 'igcl' | 'wmi-fallback' | 'unknown';
}

export interface FanInfo {
  mode: 'auto' | 'fixed' | 'off';
  /**
   * Measured fan RPM. `null` when the platform exposes no RPM sensor , which is
   * the normal state here (`Win32_Fan.DesiredSpeed` is empty and every EC RAM
   * read is denied). Deliberately not `0`: "0 RPM" means the fan is stopped.
   */
  speed_rpm: number | null;
  /**
   * Measured fan speed as a percentage, derived from `speed_rpm`. `null` when
   * there is no RPM reading , the stored value is a request, not a measurement,
   * and must never be drawn as a gauge.
   */
  speed_percent: number | null;
  /** Last requested percentage (registry). Drives the slider, not the gauge. */
  requested_speed_percent: number;
  /** GPU temperature in Celsius. Null when no sensor is available. */
  gpu_temp_celsius: number | null;
  /** CPU temperature in Celsius. Null when no sensor is available. */
  cpu_temp_celsius: number | null;
  /**
   * Ambient/chassis temperature (ACPI `TZ00`). This is the only reading that
   * zone is allowed to contribute , it is never used as the CPU temperature.
   */
  ambient_temp_celsius: number | null;
  /** System package power from RAPL (\\Power Meter(_Total)\\Power). Null for ~1.5 s after launch. */
  tdp_watts: number | null;
  /** Which source produced `cpu_temp_celsius`. */
  temp_source: 'esif' | 'acpi' | 'ecram' | 'unavailable';
  /**
   * The EC's **active** performance mode, read back from the firmware. This is
   * the machine's real mode , never confuse it with `mode`, which is the stored
   * preference. `null` when the elevated read failed.
   *
   * Only five values can be named: the ACPI read path collapses every other EC
   * mode to `unreported` (raw 0), which does NOT mean "silence".
   */
  ec_active?: EcActiveMode | null;
  /** Raw mode byte behind `ec_active`. `0` = "not nameable through this channel". */
  ec_active_raw?: number | null;
  /**
   * OS-reported lid state when the reading was taken.
   *
   * `false` means the lid is closed, and on this platform the EC then runs its
   * own clamshell fan table: the fan ramps within ~1 s of the lid closing while
   * CPU/GPU power and temperatures stay flat, and no software path can write
   * fan duty, so the fan may not follow `mode`. `null`/`undefined` = the
   * platform did not report the lid switch (not "closed").
   */
  lid_open?: boolean | null;
}

/**
 * Modes the firmware's WMAA read can name. Anything else arrives as
 * `unreported` with `ec_active_raw === 0`.
 */
export type EcActiveMode =
  'turbo' | 'decepticon' | 'overdrive' | 'smart_adaptive' | 'smart' | 'unreported';

/**
 * What `set_fan_mode` actually did. `applied` does not mean the fan speed
 * changed , `rpm_control` says whether RPM were really pinned, and `warning`
 * carries the honest caveat to show next to the result.
 */
export interface FanModeResult {
  applied: boolean;
  /** `registry+ec_profile`, `registry+ec_profile+igcl` or `registry`. */
  method: string;
  /** True only when an IGCL fan handle was programmed with a fixed speed. */
  rpm_control: boolean;
  warning: string | null;
  /** EC mode register read back before the write (`null` = read failed). */
  ec_mode_before?: number | null;
  /** EC mode register read back after the write. */
  ec_mode_after?: number | null;
  /** The write was proven to latch the EC register. */
  ec_verified?: boolean;
}

export interface AiPerfLogEntry {
  /** ISO-8601 timestamp */
  ts: string;
  /** "smart" | "smart_acceleration" */
  mode: string;
  cpu_temp: number;
  gpu_temp: number;
  tdp_watts: number | null;
  cpu_pct: number;
  gpu_pct: number;
  note?: string | null;
}

export interface TouchpadInfo {
  sensitivity: 'low' | 'medium' | 'high' | 'very_high';
  haptics_enabled: boolean;
  haptics_intensity: 'low' | 'medium' | 'high';
  gesture_screenshot: boolean;
  trackpad_repress: boolean;
  edge_slide: boolean;
}

export interface BiosInfo {
  version: string;
  release_date: string;
  manufacturer: string;
  serial_number: string;
}

export interface HardwareObservation<T> {
  value: T | null;
  source: string;
  timestamp: string | null;
  stale: boolean;
}

export interface MeHealthEvent {
  provider: string;
  id: number;
  level: string;
  timestamp: string;
  message: string;
}

export interface MeServiceState {
  name: string;
  state: HardwareObservation<string>;
}

export interface MeHealth {
  fw_version: HardwareObservation<string>;
  health_state: HardwareObservation<string>;
  manageability_mode: HardwareObservation<string>;
  user_segment_type: HardwareObservation<string>;
  events: HardwareObservation<MeHealthEvent[]>;
  services: MeServiceState[];
}

export interface BiosHardwareInfo {
  version: HardwareObservation<string>;
  release_date: HardwareObservation<string>;
  cpuid: HardwareObservation<string>;
  cpuid_signature: HardwareObservation<string>;
  microcode_revision: HardwareObservation<string>;
  microcode_revision_raw: HardwareObservation<string>;
}

export interface EcLogDiagnostics {
  status: 'unavailable' | 'available' | 'stale';
  source: string;
  timestamp: number | null;
  reason: string | null;
}

export interface XiaomiDriverInfo {
  published_name: string;
  original_name: string;
  provider: string;
  version_string: string;
  class_name: string;
  signer: string;
}

export interface UpdateStatus {
  bios: BiosInfo;
  xiaomi_drivers: XiaomiDriverInfo[];
  last_xpm_scan: string | null;
  xpm_driver_cache: Record<string, string>;
  xpm_installed: boolean;
  xpm_version: string | null;
  xpm_path: string | null;
}

// ── Hardware Discovery (Phase 10) ────────────────────────────────────────────

export interface MissingDriver {
  name: string;
  description: string;
  bundled_inf: string | null;
}

/** Derived capability flags , what the hardware can actually do. */
export interface HardwareCapabilities {
  has_vhf_performance: boolean;
  has_touchpad_hid: boolean;
  has_touchscreen: boolean;
  has_stylus: boolean;
  has_igcl: boolean;
  has_iot_charging: boolean;
  has_mi_registry: boolean;
}

export interface HardwareProfile {
  discovered_at: number;
  device_model: string | null;
  vhf_device_path: string | null;
  touchpad_hid_path: string | null;
  touchscreen_hid_path: string | null;
  stylus_hid_path: string | null;
  iot_pipe_path: string | null;
  iot_service_name: string | null;
  igcl_dll_path: string | null;
  mi_registry_present: boolean;
  missing_drivers: MissingDriver[];
  capabilities: HardwareCapabilities;
}

export type IotRegionName = 'ERAM' | 'SMA2' | 'IOT_STATUS' | 'IOT_SENSORS';

/**
 * Why an ECRAM region is unreadable , mirrors `RegionBlockKind` in
 * `src-tauri/src/hw/errors.rs`.
 *
 * `driver_blocked` is this platform's EXPECTED state (the IoT driver refuses
 * ERAM/SMA2 by address with 0x80070005 even for SYSTEM) and must render as a
 * calm "," with a hint. `service_unavailable`/`unknown` are real faults and
 * keep the error banner.
 */
export type EramBlockKind = 'driver_blocked' | 'service_unavailable' | 'unknown';

export interface EramMap {
  misc0: number;
  misc1: number;
  control_flags_1b: number;
  ai_limit_enabled: boolean;
  long_battery_limit_enabled: boolean;
  cpu_temp_c: number;
  fan_rpm: number;
  fan2_rpm: number;
  cpu_power_w: number;
  smart_mode_type: number;
  smart_mode_data: number;
  smart_mode_profile: string | null;
  qfan_mode: number;
  perf_profile: number;
  tdp_w: number;
  ac_flags: number;
  ac_connected: boolean;
  ac_adapter_w: number;
  battery_current_ma: number;
  battery_capacity_mah: number;
  battery_voltage_mv: number;
  charge_threshold_pct: number;
  battery_temp_c: number;
  display_brightness_level: number;
  keyboard_backlight_level: number;
  raw_hex: string;
  /**
   * Legacy optional flag (older backends signal via `raw_hex === 'UNAVAILABLE'`).
   * Prefer `available` when present (newer backends always send it).
   */
  ecram_available?: boolean;
  /** False when ERAM could not be read (driver blocks 0xFE0B0300). The
   *  numeric fields above are placeholders, not measurements. */
  available: boolean;
  /** Regions the driver refused (e.g. ["ERAM", "SMA2"]). */
  blocked_regions: string[];
  /** Driver/pipe error explaining why the map is unavailable. */
  blocked_reason: string | null;
  /** Classified cause of the block , `driver_blocked` is expected (calm ","),
   *  anything else is a real fault (error banner). */
  blocked_kind?: EramBlockKind | null;
  /** True when `perf_profile` was read via WMI instead of ERAM (real value
   *  even while `available` is false). */
  perf_profile_from_wmi?: boolean;
}

export interface AudioVolumeResult {
  success: boolean;
  volume: number;
  muted: boolean;
}

// ── IoTService IPC types ───────────────────────────────────────────────────

/** IoT device bind status (whether a Xiaomi account is linked). */
export interface BindStatusInfo {
  bound: boolean;
  uid: number | null;
}

/** WiFi connection status from the IoT device. */
export interface WiFiStatusInfo {
  wifi_status: number;
  ssid: string | null;
}

/** A provisioned WiFi network item on the IoT device. */
export interface WiFiItemInfo {
  ssid: string;
  connected: boolean;
  enabled: boolean;
}

/**
 * Composite IoT device info returned by `get_iot_device_info`.
 *
 * Each field is independently queried; `null` means the query failed or the
 * pipe was unavailable.
 */
export interface IotDeviceInfo {
  pipe_available: boolean;
  status?: 'available' | 'degraded' | 'unavailable';
  source?: string;
  timestamp?: number;
  stale?: boolean;
  reason?: string | null;
  model: string | null;
  fw_version: string | null;
  bind_status: BindStatusInfo | null;
  device_id: number | null;
  device_status: string | null;
  wifi_status: WiFiStatusInfo | null;
  wifi_network_count: number | null;
}

/**
 * Consolidated WiFi list returned by `get_iot_wifi_list`.
 *
 * Combines connection status, count, and all provisioned networks in one call.
 */
export interface IotWifiList {
  status: WiFiStatusInfo | null;
  count: number;
  networks: WiFiItemInfo[];
}

/** Power event types monitored by IoTService. */
export type PowerEventType =
  | 'ac_dc_source_change'
  | 'battery_percentage_change'
  | 'monitor_power_change'
  | 'power_saving_change'
  | 'power_scheme_change'
  | 'away_mode_change'
  | 'lid_switch_change'
  | 'console_display_change'
  | 'user_presence_change';

/** A power event with optional context fields. */
export interface PowerEvent {
  event_type: PowerEventType;
  ac_online?: boolean;
  battery_percent?: number;
  monitor_on?: boolean;
  battery_saver_on?: boolean;
  power_scheme?: string;
  away_mode?: boolean;
  lid_open?: boolean;
  display_on?: boolean;
  user_present?: boolean;
}

/** Laptop lifecycle status values. */
export type LaptopStatus = 'win_ready' | 'suspending' | 'shutting';

/**
 * Unified IoT event for `iot_notify_event`.
 *
 * Tagged union , the `kind` field determines which variant is present.
 */
export type IotEvent =
  | { kind: 'power'; event: PowerEvent }
  | { kind: 'ec'; event_func: number; event_value: number }
  | { kind: 'laptop_status'; status: LaptopStatus };

// ── WMAA / WMI MiInterface types (elevated bridge) ──────────────────────────
//
// These types match the Rust structs in `src-tauri/src/hw/wmi_ec.rs`.
// All WMAA commands require admin privileges and are dispatched through
// the elevated bridge.

/** Raw WMAA response buffer (30 bytes from WMI output). */
export interface WmaaResponse {
  sger: number;
  futr: number;
  frd0: number;
  frd1: number;
  frd2: number;
  frd3: number;
  raw: number[];
}

/** EC performance mode IDs (FUN3 for FUN2=0x0800 write commands). */
export type EcPerformanceMode =
  'Performance' | 'Balanced' | 'Quiet' | 'SuperQuiet' | 'UltraPerformance' | 'Extreme';

/** Numeric performance mode values for `wmi_ec_set_performance_mode`. */
export const EC_PERF_MODE = {
  Performance: 5,
  Balanced: 6,
  Quiet: 7,
  SuperQuiet: 8,
  UltraPerformance: 9,
  Extreme: 10,
} as const;

/** Sensor data read from the EC via WMI in a single call. */
export interface EcSensorData {
  battery_health: number;
  adapter_power: number;
  mi_usage_type: number;
  wmid_type: number;
  lid_open_type: number;
  removable_type: number;
  current_mode: number;
}

/**
 * Structured AC-adapter-power answer (`wmi_ec_read_adapter_power`).
 *
 * P2 (audit 2026-11-07): machines without the WMAA adapter-power class used to
 * produce a hard error (`WBEM_E_NOT_FOUND`, 115× in 49 h). The command now
 * succeeds with `supported: false`; the UI should hide the wattage field
 * instead of rendering an error.
 */
export interface AdapterPowerReading {
  /** `false` when this hardware does not expose the WMI class. */
  supported: boolean;
  /** Watts when `supported` is true, `null` otherwise. */
  watts: number | null;
  /** Diagnostic reason for `supported: false` (not for end users). */
  reason?: string;
}

// ── HQWmiCommonInterface (BIOS control via WMI) ────────────────────────────
//
// These types mirror the typed, allowlisted envelopes in
// `src-tauri/src/hw/hq_wmi.rs`. The raw `req: string` surface was removed
// (SEC-11): every BIOS command now takes a structured request whose fields are
// enums / validated values, and the backend derives a fixed WMI token from
// them. A caller can no longer pass an arbitrary string to the firmware.

/** BIOS performance profiles accepted by `hq_set_performance_mode`. */
export type HqPerformanceMode = 'performance' | 'balanced' | 'quiet';

/** Boot devices accepted by `hq_change_boot_option`. */
export type HqBootTarget = 'windows_boot_manager' | 'uefi_usb' | 'uefi_network';

/** Explicit confirmation accepted by `hq_load_default`. */
export type HqLoadDefaultConfirm = 'reset_to_defaults';

/** ISO 3166-1 alpha-2 country code (uppercase, allowlisted on the backend). */
export type HqCountryCode = string;

export interface HqSetPerformanceModeReq {
  mode: HqPerformanceMode;
}
export interface HqChangeBootOptionReq {
  target: HqBootTarget;
}
export interface HqLoadDefaultReq {
  confirm: HqLoadDefaultConfirm;
}
export interface HqEnablePxeBootReq {
  enabled: boolean;
}
export interface HqS5RtcWakeEnableReq {
  enabled: boolean;
}
export interface HqSetWifiCountryCodeReq {
  countryCode: HqCountryCode;
}
export interface HqSetShippingCountryCodeReq {
  countryCode: HqCountryCode;
}

/** Response from an HQWmiCommonInterface method call. */
export interface HqWmiResponse {
  /** The method that was called. */
  method: string;
  /** The request string sent to the method. */
  req: string;
  /** The return string from the method. */
  ret: string;
  /** Whether the call succeeded. */
  success: boolean;
}

// ── Thermal Zone (ACPI temperature) ────────────────────────────────────────
//
// These types match the Rust structs in `src-tauri/src/hw/thermal.rs`.

/** Thermal zone information from ACPI. */
export interface ThermalZoneInfo {
  /** ACPI instance name (e.g., "ACPI\ThermalZone\TZ00_0"). */
  instance_name: string;
  /** Current temperature in Celsius. */
  current_temp_celsius: number;
  /** Critical trip point in Celsius (system shutdown threshold). */
  critical_trip_celsius: number | null;
  /** Whether this thermal zone is active. */
  active: boolean;
}

// ── Overview snapshot (identity + specs) ───────────────────────────────────
//
// Mirrors `src-tauri/src/hw/overview.rs`. Every optional field is `null` when
// the platform does not expose it , the UI renders "," with a hint and never a
// substituted zero. `null` on `npu` means *no neural accelerator detected*.

export interface OverviewDeviceSpec {
  manufacturer: string;
  model: string;
  family: string | null;
  /** ODM SKU (e.g. `TM2424-77079`). */
  sku: string | null;
  bios_version: string | null;
}

export interface OverviewCpuSpec {
  name: string;
  cores: number;
  threads: number;
  /** Rated clock from SMBIOS , not a live frequency. */
  base_clock_mhz: number | null;
  l3_cache_mb: number | null;
  socket: string | null;
}

export interface OverviewGpuSpec {
  name: string;
  driver_version: string | null;
}

export interface OverviewNpuSpec {
  name: string;
  vendor: string | null;
  driver_version: string | null;
  /** `YYYY-MM-DD`. */
  driver_date: string | null;
  /** `ok` | `error`. */
  status: string;
  device_id: string | null;
}

export interface OverviewMemorySpec {
  total_gb: number;
  module_count: number;
  speed_mt_s: number | null;
  /** SMBIOS label: `DDR5`, `LPDDR5`, … */
  memory_type: string | null;
  manufacturer: string | null;
}

export interface OverviewStorageSpec {
  model: string;
  capacity_gb: number;
  free_gb: number;
  /** `C:` */
  system_drive: string;
  /** `NVMe` | `SATA` | … */
  bus: string | null;
  /** `SSD` | `HDD` | `SCM` */
  media: string | null;
  /** `Healthy` | `Warning` | `Unhealthy` */
  health: string | null;
}

export interface OverviewDisplaySpec {
  width: number;
  height: number;
  refresh_hz: number;
  name: string | null;
}

export interface OverviewOsSpec {
  caption: string;
  build: string;
  arch: string;
  uptime_secs: number;
}

export interface OverviewSnapshot {
  device: OverviewDeviceSpec;
  cpu: OverviewCpuSpec;
  gpu: OverviewGpuSpec;
  npu: OverviewNpuSpec | null;
  memory: OverviewMemorySpec;
  storage: OverviewStorageSpec;
  display: OverviewDisplaySpec;
  os: OverviewOsSpec;
  captured_at_ms: number;
}
