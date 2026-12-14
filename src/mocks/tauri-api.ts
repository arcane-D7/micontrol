/**
 * Mock implementation of @tauri-apps/api/core for browser-only dev mode.
 * Activated via `npm run dev:mock` (vite.config.mock.ts aliases this module).
 */

import type {
  AiBrightnessConfig,
  BatteryInfo,
  BiosInfo,
  BiosHardwareInfo,
  MeHealth,
  HardwareCapabilities,
  HardwareObservation,
  HardwareProfile,
  OverviewSnapshot,
  PerformanceMode,
  SystemInfo,
  UpdateStatus,
  XiaomiDriverInfo,
} from '../types/hardware';

// ── Hardware observation scenarios for UI tests and mock mode ────────────────

export type MockObservationState = 'unknown' | 'null' | 'stale' | 'error';

/** Build backend-shaped outcomes without turning missing data into a number. */
export function mockHardwareObservation<T>(
  state: 'unknown' | 'stale',
  source?: string,
): HardwareObservation<T>;
export function mockHardwareObservation(state: 'null', source?: string): null;
export function mockHardwareObservation(state: 'error', source?: string): Error;
export function mockHardwareObservation<T>(
  state: MockObservationState,
  source = 'Mock hardware source',
): HardwareObservation<T> | null | Error {
  if (state === 'error') return new Error('Mock hardware read failed');
  if (state === 'null') return null;
  return {
    value: null,
    source,
    timestamp: '2026-12-12T12:00:00Z',
    stale: state === 'stale',
  };
}

// ── Persisted mock state (simulates registry / IPC) ─────────────────────────

let _performanceMode: PerformanceMode = 'balance';
let _chargingThreshold = 80;
// Mirrors the EC 0xA4 master switch. Without it the mock returned `undefined`
// and the charging card could only ever render its "protection off" branch,
// so the on-path (state line, confirmation) was untestable in mock mode.
let _batteryCare = false;

/** Deterministic process sample so the Task Manager renders in mock mode. */
const MOCK_PROCESSES = [
  {
    name: 'System Idle Process',
    pid: 0,
    cpu_percent: 78.4,
    memory_mb: 0,
    gpu_percent: 0,
    npu_percent: 0,
    thread_count: 8,
  },
  {
    name: 'MiControl.exe',
    pid: 4821,
    cpu_percent: 6.2,
    memory_mb: 184,
    gpu_percent: 1.4,
    npu_percent: 0,
    thread_count: 32,
  },
  {
    name: 'msedge.exe',
    pid: 7314,
    cpu_percent: 4.8,
    memory_mb: 612,
    gpu_percent: 2.1,
    npu_percent: 0,
    thread_count: 41,
  },
  {
    name: 'XiaomiIoTService.exe',
    pid: 2204,
    cpu_percent: 0.7,
    memory_mb: 46,
    gpu_percent: 0,
    npu_percent: 0,
    thread_count: 11,
  },
  {
    name: 'explorer.exe',
    pid: 1180,
    cpu_percent: 0.4,
    memory_mb: 128,
    gpu_percent: 0.2,
    npu_percent: 0,
    thread_count: 58,
  },
];
let _brightness = 72;
let _hdr = false;
let _adaptiveRefreshRate = true;
let _aiBrightness = true;
let _aiBrightnessConfig: AiBrightnessConfig = {
  enabled: true,
  min_brightness: 10,
  max_brightness: 100,
  sensitivity: 100,
  smoothing: 30,
  mode: 'curve',
};
let _fanMode: 'auto' | 'fixed' | 'off' = 'auto';
let _fanSpeedPercent = 0;
let _touchpadSensitivity: 'low' | 'medium' | 'high' = 'high';
let _touchpadHaptics = true;
let _touchpadHapticsIntensity: 'low' | 'medium' | 'high' = 'medium';
let _touchpadGestureScreenshot = false;
let _touchpadRepress = false;
let _touchpadEdgeSlide = false;
let _autostart = false;

/** Deterministic startup-manager rows for `dev:mock` (no Windows APIs). */
const MOCK_STARTUP_ITEMS = [
  {
    id: 'hkcu_run|MiControl',
    name: 'MiControl',
    command: '"C:\\Program Files\\MiControl\\micontrol.exe" --minimized',
    executable: 'C:\\Program Files\\MiControl\\micontrol.exe',
    publisher: 'micontrol',
    version: '0.2.20.0',
    file_exists: true,
    enabled: true,
    source: 'hkcu_run',
    location: 'HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run',
    requires_admin: false,
    link_key: 'c:\\program files\\micontrol\\micontrol.exe',
    linked_count: 2,
    toggleable: true,
    toggle_blocked: null,
    managed_in_settings: false,
    principal: null,
  },
  {
    id: 'hklm_run|MiControl',
    name: 'MiControl',
    command: '"C:\\Program Files\\MiControl\\micontrol.exe" --minimized',
    executable: 'C:\\Program Files\\MiControl\\micontrol.exe',
    publisher: 'micontrol',
    version: '0.2.20.0',
    file_exists: true,
    enabled: true,
    source: 'hklm_run',
    location: 'HKLM\\Software\\Microsoft\\Windows\\CurrentVersion\\Run',
    requires_admin: true,
    link_key: 'c:\\program files\\micontrol\\micontrol.exe',
    linked_count: 2,
    toggleable: true,
    toggle_blocked: null,
    managed_in_settings: false,
    principal: null,
  },
  {
    id: 'hkcu_run|Discord',
    name: 'Discord',
    command: '"C:\\Users\\mafsc\\AppData\\Local\\Discord\\Update.exe" --processStart Discord.exe',
    executable: 'C:\\Users\\mafsc\\AppData\\Local\\Discord\\Update.exe',
    publisher: 'GitHub',
    version: '1.0.9173.0',
    file_exists: true,
    enabled: false,
    source: 'hkcu_run',
    location: 'HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run',
    requires_admin: false,
    link_key: 'c:\\users\\mafsc\\appdata\\local\\discord\\update.exe',
    linked_count: 1,
    toggleable: true,
    toggle_blocked: null,
    managed_in_settings: false,
    principal: null,
  },
  {
    id: 'user_logon_task|\\Demo Old App',
    name: 'Demo Old App',
    command: '"C:\\Program Files\\OldApp\\old.exe" /background',
    executable: 'C:\\Program Files\\OldApp\\old.exe',
    publisher: null,
    version: null,
    file_exists: false,
    enabled: true,
    source: 'user_logon_task',
    location: '\\Demo Old App',
    requires_admin: false,
    link_key: 'c:\\program files\\oldapp\\old.exe',
    linked_count: 1,
    toggleable: true,
    toggle_blocked: null,
    managed_in_settings: false,
    principal: 'mafsc',
  },
];

let _startupItems = MOCK_STARTUP_ITEMS;

// ── Mock data ────────────────────────────────────────────────────────────────

const SYSTEM_INFO: SystemInfo = {
  cpu_name: 'Intel Core Ultra X7 358H',
  cpu_cores: 16,
  cpu_threads: 16,
  cpu_usage: 18.5,
  gpu_name: 'Intel Arc B390 Graphics',
  gpu_usage: 9.2,
  vram_used_mb: 1024,
  ram_total_gb: 32,
  ram_used_gb: 14.6,
  os_version: 'Windows 11 Home 24H2 (26100.3323)',
};

const BATTERY_INFO: BatteryInfo = {
  level: 78,
  is_charging: false,
  is_plugged: true,
  health_percent: 98,
  cycle_count: 42,
  designed_capacity_mwh: 80000,
  full_capacity_mwh: 78400,
  manufacturer: 'Xiaomi',
  device_name: 'X14Pro2024',
  serial_number: 'BATT-X14P-001234',
  chemistry: 'Li-ion',
  temperature_celsius: 32.5,
  time_remaining_minutes: 187,
  time_to_full_minutes: null,
  charge_rate_mw: 0,
  ac_input_power_mw: 65000,
  voltage_mv: 15600,
};

/**
 * Overview snapshot , mirrors the real `get_overview_snapshot` shape so
 * `pnpm dev:mock` exercises the summary the same way production does.
 */
const OVERVIEW_SNAPSHOT: OverviewSnapshot = {
  device: {
    manufacturer: 'XIAOMI',
    model: 'Xiaomi Book Pro 14',
    family: 'Mi Laptop',
    sku: 'TM2424-77079',
    bios_version: 'XMAPT4B0P0A0A',
  },
  cpu: {
    name: 'Intel(R) Core(TM) Ultra X7 358H',
    cores: 16,
    threads: 16,
    base_clock_mhz: 1900,
    l3_cache_mb: 18,
    socket: 'U3E1',
  },
  gpu: { name: 'Intel(R) Arc(TM) B390 GPU', driver_version: '32.0.101.8991' },
  npu: {
    name: 'Intel(R) NPU',
    vendor: 'Intel Corporation',
    driver_version: '32.0.100.4841',
    driver_date: '2026-07-24',
    status: 'ok',
    device_id: 'PCI\\VEN_8086&DEV_B03E',
  },
  memory: {
    total_gb: 32,
    module_count: 8,
    speed_mt_s: 9600,
    memory_type: 'LPDDR5',
    manufacturer: 'SK Hynix',
  },
  storage: {
    model: 'BIWIN CE942V8890M-1TB',
    capacity_gb: 952.98,
    free_gb: 83.7,
    system_drive: 'C:',
    bus: 'NVMe',
    media: 'SSD',
    health: 'Healthy',
  },
  display: { width: 3120, height: 2080, refresh_hz: 120, name: 'Xiaomi HDR Monitor' },
  os: {
    caption: 'Microsoft Windows 11 Pro',
    build: '26200',
    arch: '64-bit',
    uptime_secs: 90_061,
  },
  captured_at_ms: 1_794_182_052_094,
};

const HARDWARE_CAPABILITIES: HardwareCapabilities = {
  has_vhf_performance: true,
  has_touchpad_hid: true,
  has_touchscreen: false,
  has_stylus: false,
  has_igcl: true,
  has_iot_charging: true,
  has_mi_registry: true,
};

const HARDWARE_PROFILE: HardwareProfile = {
  discovered_at: Math.floor(Date.now() / 1000) - 60 * 60 * 2, // Unix seconds (2 h ago)
  device_model: 'Xiaomi Notebook Pro 14 2026',
  vhf_device_path:
    '\\\\?\\HID#{0CC99493-EB87-54F5-BB10-C0D5EA4A4F4C}#5&3e2b1f9c&0&0000#{0CC99493-EB87-54F5-BB10-C0D5EA4A4F4C}',
  touchpad_hid_path:
    '\\\\?\\HID#VID_2575&PID_0204&Col04#7&1a2b3c4d&0&0003#{4d1e55b2-f16f-11cf-88cb-001111000030}',
  touchscreen_hid_path: null,
  stylus_hid_path: null,
  iot_pipe_path: '\\\\.\\pipe\\LOCAL\\IoTService_IPC_Broker',
  iot_service_name: 'IoTSvc',
  igcl_dll_path: 'C:\\Windows\\System32\\ControlLib.dll',
  mi_registry_present: true,
  missing_drivers: [],
  capabilities: HARDWARE_CAPABILITIES,
};

const BIOS_INFO: BiosInfo = {
  version: 'XMACM100P0106',
  release_date: '20240815000000.000000+000',
  manufacturer: 'Xiaomi',
  serial_number: 'XMKB2305A0000BX',
};

const XIAOMI_DRIVERS: XiaomiDriverInfo[] = [
  {
    published_name: 'oem71.inf',
    original_name: 'virtualcontrolhid.inf',
    provider: 'Xiaomi Inc.',
    version_string: '12/12/2023 1.2.0.8',
    class_name: 'HIDClass',
    signer: 'Microsoft Windows Hardware Compatibility Publisher',
  },
  {
    published_name: 'oem169.inf',
    original_name: 'iotdriver.inf',
    provider: 'Xiaomi Inc.',
    version_string: '11/30/2023 2.0.1.12',
    class_name: 'System',
    signer: 'Microsoft Windows Hardware Compatibility Publisher',
  },
];

const UPDATE_STATUS: UpdateStatus = {
  bios: BIOS_INFO,
  xiaomi_drivers: XIAOMI_DRIVERS,
  last_xpm_scan: new Date(Date.now() - 1000 * 60 * 30).toISOString(),
  xpm_driver_cache: {
    VirtualControlHID: '1.2.0.8',
    IoTDriver: '2.0.1.12',
  },
  xpm_installed: true,
  xpm_version: '5.8.0.57',
  xpm_path: 'C:\\Program Files\\MI\\XiaomiPCManager\\5.8.0.57',
};

// ── Simulated sensor drift for the overview ──────────────────────────────────

let _tick = 0;
function drift(base: number, amp: number): number {
  _tick++;
  return base + Math.sin(_tick * 0.2) * amp;
}

// ── invoke mock ──────────────────────────────────────────────────────────────

type InvokeArgs = Record<string, unknown>;

export async function invoke<T>(command: string, args?: InvokeArgs): Promise<T> {
  // Simulate realistic async latency
  await new Promise((r) => setTimeout(r, 30 + Math.random() * 60));

  switch (command) {
    case 'get_build_metadata':
      return {
        version: '0.2.22',
        commit: 'unknown',
        build_time: 'unknown',
        profile: 'mock',
        hash: 'unknown',
      } as T;

    // ── System info ────────────────────────────────────────────────────────
    case 'get_system_info':
      return {
        ...SYSTEM_INFO,
        cpu_usage: Math.round(drift(23, 18) * 10) / 10,
        gpu_usage: Math.round(drift(12, 10) * 10) / 10,
        ram_used_gb: Math.round(drift(8.3, 0.8) * 10) / 10,
      } as T;

    case 'get_me_health': {
      const timestamp = new Date().toISOString();
      const unknown = (source: string) => ({ value: null, source, timestamp, stale: false });
      return {
        fw_version: unknown('WMI root\\Intel_ME\\ME_System.FWVersion'),
        health_state: unknown('WMI root\\Intel_ME\\ME_System.HealthState'),
        manageability_mode: unknown('WMI root\\Intel_ME\\ME_System.ManageabilityMode'),
        user_segment_type: unknown('WMI root\\Intel_ME\\ME_System.UserSegmentType'),
        events: unknown('Windows Event Log: Intel ME and Microsoft-Windows-WHEA-Logger'),
        services: ['MEIx64', 'issei', 'IshHeci', 'intcpmt', 'ipf_cpu'].map((name) => ({
          name,
          state: unknown(`SCM service ${name}`),
        })),
      } as MeHealth as T;
    }

    case 'get_bios_info': {
      const timestamp = new Date().toISOString();
      const unknown = (source: string) => ({ value: null, source, timestamp, stale: false });
      return {
        version: unknown('WMI Win32_BIOS.SMBIOSBIOSVersion'),
        release_date: unknown('WMI Win32_BIOS.ReleaseDate'),
        cpuid: unknown('WMI Win32_Processor.ProcessorId'),
        cpuid_signature: unknown('WMI Win32_Processor.ProcessorId (CPUID signature)'),
        microcode_revision: unknown(
          'Active CPU microcode from registry Update Revision (MSR 0x8B)',
        ),
        microcode_revision_raw: unknown('Registry Update Revision, little-endian bytes'),
      } as BiosHardwareInfo as T;
    }

    case 'read_error_log':
      return '' as T;

    case 'get_overview_snapshot':
      return {
        ...OVERVIEW_SNAPSHOT,
        storage: {
          ...OVERVIEW_SNAPSHOT.storage,
          free_gb: Math.round(drift(83.7, 0.4) * 10) / 10,
        },
      } as T;

    case 'get_os_turbo':
      return {
        enabled: true,
        throttled_processes: 14,
        power_plan: 'Best Performance',
        snapshot_stale: false,
      } as T;

    case 'get_health_status':
      return {
        bridge: { state: 'healthy', consecutive_failures: 0 },
        iot: { state: 'healthy', consecutive_failures: 0 },
        face: { state: 'healthy', consecutive_failures: 0 },
        ambient_sensor: { state: 'healthy', consecutive_failures: 0 },
      } as T;

    // ── Battery ────────────────────────────────────────────────────────────
    case 'get_battery_info':
      return {
        ...BATTERY_INFO,
        level: Math.max(5, Math.min(100, BATTERY_INFO.level)),
      } as T;

    // ── Display ────────────────────────────────────────────────────────────
    case 'get_display_info':
      return {
        brightness: _brightness,
        hdr_enabled: _hdr,
        hdr_supported: true,
        hdr_displays: [
          {
            device: '\\\\.\\DISPLAY1',
            label: 'Xiaomi HDR Monitor',
            supported: true,
            enabled: _hdr,
          },
        ],
        refresh_rate_hz: 120,
        available_refresh_rates: [60, 120],
        dynamic_refresh_rate_capable: true,
        adaptive_refresh_rate: _adaptiveRefreshRate,
        adaptive_refresh_rate_pending_reboot: false,
        ai_brightness: _aiBrightness,
        ai_brightness_config: { ..._aiBrightnessConfig },
        ambient_lux: 342.0,
        ambient_sensor: { state: 'available', last_fresh_ms: Date.now() },
        brightness_source: 'igcl',
      } as T;

    case 'set_brightness':
      _brightness = (args?.level as number) ?? _brightness;
      return undefined as T;

    case 'get_available_refresh_rates':
      return [60, 120] as T;

    case 'set_refresh_rate':
      return undefined as T;

    case 'get_process_list':
      return [
        { name: 'chrome', pid: 1234, cpu_percent: drift(8, 6), memory_mb: 512 },
        { name: 'Code', pid: 2345, cpu_percent: drift(3, 3), memory_mb: 256 },
        { name: 'Tauri', pid: 3456, cpu_percent: drift(1, 1), memory_mb: 128 },
        { name: 'explorer', pid: 456, cpu_percent: drift(0.5, 0.5), memory_mb: 64 },
        { name: 'System', pid: 4, cpu_percent: drift(0.3, 0.3), memory_mb: 32 },
      ] as T;

    case 'set_adaptive_refresh_rate':
      _adaptiveRefreshRate = (args?.enabled as boolean) ?? _adaptiveRefreshRate;
      return undefined as T;

    case 'set_hdr':
      _hdr = (args?.enabled as boolean) ?? _hdr;
      return undefined as T;

    case 'set_ai_brightness':
      _aiBrightness = (args?.enabled as boolean) ?? _aiBrightness;
      _aiBrightnessConfig = { ..._aiBrightnessConfig, enabled: _aiBrightness };
      return undefined as T;

    case 'get_ai_brightness_config':
      return { ..._aiBrightnessConfig } as T;

    case 'set_ai_brightness_config': {
      const cfg = args?.config as AiBrightnessConfig;
      if (cfg) {
        _aiBrightnessConfig = { ...cfg };
        _aiBrightness = cfg.enabled;
      }
      return undefined as T;
    }

    case 'get_smart_brightness_model':
      return {
        model: { schema: 1, bins: {} },
        total_samples: 12,
        mature_buckets: 3,
      } as T;

    case 'reset_smart_brightness_model':
      return undefined as T;

    // ── Fan ────────────────────────────────────────────────────────────────
    case 'get_fan_info':
      return {
        mode: _fanMode,
        // Mock mirrors the real payload: no tachometer in mock mode either, so
        // the UI's "unavailable" branch is what dev/mock runs exercise.
        speed_rpm: null,
        speed_percent: null,
        requested_speed_percent: _fanSpeedPercent,
        gpu_temp_celsius: Math.round(drift(52, 6) * 10) / 10,
        cpu_temp_celsius: Math.round(drift(58, 6) * 10) / 10,
        ambient_temp_celsius: Math.round(drift(27.8, 0.6) * 10) / 10,
        tdp_watts: Math.round(drift(15, 3) * 10) / 10,
        temp_source: 'esif',
      } as T;

    case 'set_fan_mode':
      _fanMode = (args?.mode as 'auto' | 'fixed' | 'off') ?? _fanMode;
      // Mirrors the real Tauri v2 contract: the Rust arg `speed_percent`
      // arrives as `speedPercent`. Reading `speed_percent` here would hide a
      // frontend regression in mock mode.
      _fanSpeedPercent = (args?.speedPercent as number) ?? _fanSpeedPercent;
      return {
        applied: true,
        method: 'registry+ec_profile',
        rpm_control: false,
        warning:
          _fanMode === 'fixed'
            ? `Mock: Fixed speed requested, but this platform exposes no RPM control; the EC fan profile was applied instead.`
            : _fanMode === 'off'
              ? 'Mock: This platform cannot stop the fan; the EC was set to Super Quiet.'
              : null,
      } as T;

    // ── Touchpad ───────────────────────────────────────────────────────────
    case 'get_touchpad_info':
      return {
        sensitivity: _touchpadSensitivity,
        haptics_enabled: _touchpadHaptics,
        haptics_intensity: _touchpadHapticsIntensity,
        gesture_screenshot: _touchpadGestureScreenshot,
        trackpad_repress: _touchpadRepress,
        edge_slide: _touchpadEdgeSlide,
      } as T;

    case 'set_touchpad_sensitivity':
      _touchpadSensitivity =
        (args?.sensitivity as 'low' | 'medium' | 'high') ?? _touchpadSensitivity;
      return undefined as T;

    case 'set_touchpad_haptics':
      _touchpadHaptics = (args?.enabled as boolean) ?? _touchpadHaptics;
      return undefined as T;

    case 'set_touchpad_haptics_intensity':
      _touchpadHapticsIntensity =
        (args?.intensity as 'low' | 'medium' | 'high') ?? _touchpadHapticsIntensity;
      return undefined as T;

    case 'set_touchpad_gesture_screenshot':
      _touchpadGestureScreenshot = (args?.enabled as boolean) ?? _touchpadGestureScreenshot;
      return undefined as T;

    case 'set_touchpad_repress':
      _touchpadRepress = (args?.enabled as boolean) ?? _touchpadRepress;
      return undefined as T;

    case 'set_touchpad_edge_slide':
      _touchpadEdgeSlide = (args?.enabled as boolean) ?? _touchpadEdgeSlide;
      return undefined as T;

    // ── Performance ────────────────────────────────────────────────────────
    case 'get_performance_mode':
      return _performanceMode as T;

    case 'set_performance_mode':
      _performanceMode = (args?.mode as PerformanceMode) ?? _performanceMode;
      return { mode: _performanceMode, hw_value: 1 } as T;

    // ── Charging ───────────────────────────────────────────────────────────
    case 'get_charging_threshold':
      return _chargingThreshold as T;

    case 'set_charging_threshold':
      _chargingThreshold = (args?.threshold as number) ?? _chargingThreshold;
      return undefined as T;

    case 'get_battery_care':
      return _batteryCare as T;

    case 'set_battery_care':
      _batteryCare = (args?.enabled as boolean) ?? _batteryCare;
      return {
        success: true,
        method: 'wmi_wmaa',
        threshold: _batteryCare ? _chargingThreshold : 100,
        hardware_threshold: _batteryCare ? _chargingThreshold : 100,
        detail: null,
      } as unknown as T;

    case 'get_charge_limit_state':
      return {
        requested_threshold: _chargingThreshold,
        hardware_threshold: _chargingThreshold,
        hardware_code: null,
        applied: true,
        source: 'firmware',
        detail: null,
        last_verified_ms: Date.now(),
      } as unknown as T;

    // ── Task manager ───────────────────────────────────────────────────────
    case 'get_task_manager':
      return MOCK_PROCESSES as T;

    case 'kill_process':
      return undefined as T;

    case 'get_network_perf':
      return [{ name: 'Wi-Fi', bytes_per_sec: 182000 }] as T;

    // ── Startup ────────────────────────────────────────────────────────────
    case 'get_autostart':
      return _autostart as T;

    case 'set_autostart':
      _autostart = (args?.enabled as boolean) ?? _autostart;
      return undefined as T;

    // ── Windows startup manager ───────────────────────────────────────────
    case 'get_startup_items':
      return {
        items: _startupItems,
        tasks_available: true,
        task_scan_error: null,
        tasks_skipped: 0,
        cached: false,
      } as T;

    case 'set_startup_item': {
      const id = args?.id as string;
      const enabled = Boolean(args?.enabled);
      _startupItems = _startupItems.map((item) => (item.id === id ? { ...item, enabled } : item));
      return undefined as T;
    }

    // ── Updates ────────────────────────────────────────────────────────────
    case 'get_update_status':
      return UPDATE_STATUS as T;

    case 'trigger_driver_scan':
      return UPDATE_STATUS as T;

    // ── Hardware discovery ─────────────────────────────────────────────────
    case 'get_hardware_profile':
      return HARDWARE_PROFILE as T;

    case 'run_hardware_discovery':
      await new Promise((r) => setTimeout(r, 1200)); // simulate discovery time
      return HARDWARE_PROFILE as T;

    case 'install_driver':
      await new Promise((r) => setTimeout(r, 800));
      return 'Driver installed successfully (mock)' as T;

    // ── Credential store (secrets) ────────────────────────────────────────
    case 'get_secret': {
      const key = args?.key as string;
      // Return 'granted' for telemetry consent so the consent dialog doesn't appear
      if (key === 'telemetry_consent') return 'granted' as T;
      return null as T;
    }

    case 'set_secret':
      return undefined as T;

    case 'delete_secret':
      return undefined as T;

    // ── Tray ───────────────────────────────────────────────────────────────
    case 'open_main_window':
      return undefined as T;

    // ── AI analysis (mock) ─────────────────────────────────────────────────
    case 'analyze_system':
      return 'Mock analysis: System running optimally.' as T;

    case 'test_connection':
      return 'ok' as T;

    // ── Audio ─────────────────────────────────────────────────────────────
    case 'get_audio_volume':
      return { volume: 65, muted: false } as T;

    case 'set_audio_volume':
      return undefined as T;

    case 'set_audio_mute':
      return undefined as T;

    // ── Thermal ────────────────────────────────────────────────────────────
    case 'get_thermal_zones':
      return [{ name: 'THRM0', temperature_celsius: 45.2, critical_temp_celsius: 105 }] as T;

    case 'get_primary_thermal_zone':
      return { name: 'THRM0', temperature_celsius: 45.2, critical_temp_celsius: 105 } as T;

    // ── EC / WMI (mock) ────────────────────────────────────────────────────
    case 'is_elevated':
      return false as T;

    case 'get_ecram_map':
      // Mirrors the real machine: the IoT driver refuses ERAM/SMA2 by address
      // (0x80070005) even for SYSTEM, so the map is honestly unavailable and
      // classified as the EXPECTED driver block (calm ",", no error banner).
      return {
        misc0: 0,
        misc1: 0,
        control_flags_1b: 0,
        ai_limit_enabled: false,
        long_battery_limit_enabled: false,
        cpu_temp_c: 0,
        fan_rpm: 0,
        fan2_rpm: 0,
        cpu_power_w: 0,
        smart_mode_type: 0,
        smart_mode_data: 0,
        smart_mode_profile: null,
        qfan_mode: 0,
        perf_profile: 1,
        tdp_w: 0,
        ac_flags: 1,
        ac_connected: true,
        ac_adapter_w: 65,
        battery_current_ma: 0,
        battery_capacity_mah: 0,
        battery_voltage_mv: 0,
        charge_threshold_pct: 0,
        battery_temp_c: 0,
        display_brightness_level: 0,
        keyboard_backlight_level: 0,
        raw_hex: 'UNAVAILABLE',
        available: false,
        blocked_regions: ['ERAM', 'SMA2'],
        blocked_reason:
          'ERAM could not be read: ecram_service answered "DeviceIoControl ECRAM_READ: Access is denied. (0x80070005)"',
        blocked_kind: 'driver_blocked',
        perf_profile_from_wmi: true,
      } as T;

    case 'get_iot_device_info':
      return {
        pipe_available: true,
        model: 'xiaomi.laptop.p52',
        fw_version: '1.0.3_0010',
        bind_status: { bound: false, uid: 0 },
        device_id: 2175217920,
        device_status: 'online (0x00)',
        wifi_status: { wifi_status: 3, ssid: null },
        wifi_network_count: null,
      } as T;

    case 'get_iot_wifi_list':
      return { networks: [], connected_ssid: 'MockWiFi' } as T;

    // ── AI usage stats ──────────────────────────────────────────────────────
    case 'get_ai_usage':
      return {
        total_requests: 42,
        total_input_tokens: 128_500,
        total_output_tokens: 15_200,
        estimated_cost_usd: 0.23,
      } as T;

    case 'reset_ai_usage':
      return undefined as T;

    case 'read_ai_perf_logs':
      return [] as T;

    case 'write_ai_perf_log':
      return undefined as T;

    case 'open_ai_logs_dir':
      return undefined as T;

    // ── Audio devices ───────────────────────────────────────────────────────
    case 'get_audio_devices':
      return {
        playback: [
          {
            name: 'Speakers (Realtek Audio)',
            id: 'dev0',
            direction: 'playback',
            is_default: true,
            volume: 65,
            muted: false,
          },
          {
            name: 'Headphones (Bluetooth)',
            id: 'dev1',
            direction: 'playback',
            is_default: false,
            volume: 50,
            muted: false,
          },
        ],
        capture: [
          {
            name: 'Microphone (Realtek Audio)',
            id: 'dev2',
            direction: 'capture',
            is_default: true,
            volume: 80,
            muted: false,
          },
        ],
      } as T;

    // ── Screen cast ──────────────────────────────────────────────────────────
    case 'get_cast_devices':
      return [
        { name: 'Living Room TV', id: 'cast-0', device_type: 'display' },
        { name: 'Office Monitor', id: 'cast-1', device_type: 'display' },
      ] as T;

    case 'start_casting':
      return { success: true, message: 'Casting started (mock)' } as T;

    case 'stop_casting':
      return { success: true, message: 'Casting stopped (mock)' } as T;

    // ── Data management ──────────────────────────────────────────────────────
    case 'export_user_data':
      return 'C:\\Users\\mock\\miControl_export.zip' as T;

    case 'delete_all_user_data':
      return undefined as T;

    // ── File / system helpers ───────────────────────────────────────────────
    case 'reveal_in_explorer':
      return undefined as T;

    case 'relaunch_as_admin':
      return undefined as T;

    case 'resize_tray_popup':
      return undefined as T;

    // ── EC / WMI read commands ──────────────────────────────────────────────
    case 'wmi_ec_read':
      return {
        sger: 0,
        futr: 0,
        frd0: 0,
        frd1: 0,
        frd2: 0,
        frd3: 0,
        raw: [
          0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        ],
      } as T;

    case 'wmi_ec_write':
      return {
        sger: 0,
        futr: 0,
        frd0: 0,
        frd1: 0,
        frd2: 0,
        frd3: 0,
        raw: [
          0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        ],
      } as T;

    case 'wmi_ec_get_performance_mode':
      return 'Balanced' as T;

    case 'wmi_ec_read_battery_health':
      return 94 as T;

    case 'wmi_ec_read_adapter_power':
      return { supported: true, watts: 65 } as T;

    case 'wmi_ec_read_sensor_data':
      return {
        battery_health: 94,
        adapter_power: 65,
        mi_usage_type: 1,
        wmid_type: 0,
        lid_open_type: 1,
        removable_type: 0,
        current_mode: 6,
      } as T;

    // ── EC / WMI set commands (all no-ops in mock) ─────────────────────────
    case 'wmi_ec_set_performance_mode':
    case 'wmi_ec_set_auto_illumination':
    case 'wmi_ec_set_epof_flag':
    case 'wmi_ec_set_label_mode':
    case 'wmi_ec_set_lid_open_type':
    case 'wmi_ec_set_mi_usage_type':
    case 'wmi_ec_set_pl1_flag':
    case 'wmi_ec_set_removable_type':
    case 'wmi_ec_set_sagv_mode':
    case 'wmi_ec_set_wmid_type':
      return undefined as T;

    // ── HQWmi commands ──────────────────────────────────────────────────────
    //
    // SEC-11: these BIOS commands now take a typed, allowlisted envelope (not a
    // raw `req` string). The mock mirrors the backend's fixed-token derivation
    // so tests see the same WMI `req` the real dispatcher would send.
    case 'hq_set_performance_mode':
    case 'hq_change_boot_option':
    case 'hq_load_default':
    case 'hq_s5_rtc_wake_enable':
    case 'hq_enable_pxe_boot':
    case 'hq_set_wifi_country_code':
    case 'hq_set_shipping_country_code': {
      const r = (args?.req ?? {}) as Record<string, unknown>;
      const token =
        typeof r.mode === 'string'
          ? ({ performance: '1', balanced: '2', quiet: '3' }[r.mode] ?? '')
          : typeof r.target === 'string'
            ? ({
                windows_boot_manager: 'Windows Boot Manager',
                uefi_usb: 'UEFI USB',
                uefi_network: 'UEFI Network',
              }[r.target] ?? '')
            : typeof r.confirm === 'string'
              ? r.confirm === 'reset_to_defaults'
                ? '1'
                : ''
              : typeof r.enabled === 'boolean'
                ? r.enabled
                  ? '1'
                  : '0'
                : typeof r.countryCode === 'string'
                  ? r.countryCode
                  : '';
      return { method: command, req: token, ret: 'OK', success: true } as T;
    }

    // ── IoT hex / region ─────────────────────────────────────────────────────
    case 'get_iot_region_hex': {
      // Same split as the real driver: ERAM/SMA2 are refused by address,
      // IOT_STATUS/IOT_SENSORS answer.
      const region = String(args?.region ?? '');
      if (region === 'ERAM' || region === 'SMA2') {
        throw JSON.stringify({
          code: 'ecram_driver_blocked',
          message: `${region} could not be read: ecram_service answered "DeviceIoControl ECRAM_READ: Access is denied. (0x80070005)"`,
        });
      }
      return '0008010200000000' as T;
    }

    case 'write_iot_hex':
      return undefined as T;

    case 'iot_notify_event':
      return undefined as T;

    // ── EC RAM raw read ──────────────────────────────────────────────────────
    case 'read_ecram_raw':
      return '00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00' as T;

    // ── Performance debug ────────────────────────────────────────────────────
    case 'get_perf_debug':
      return {
        hq_wmi_instance: 'ACPI\\PNP0C14\\0',
        hq_wmi_works: true,
        hq_wmi_test_ret: 'OK',
        vhf_device_path: HARDWARE_PROFILE.vhf_device_path,
        registry_mode: 'balance',
        overlay_mode: 'none',
      } as T;

    // ── Keyboard / hotkeys ──────────────────────────────────────────────────
    case 'get_hotkey_config':
      return {
        ai_key: { enabled: true, action: { type: 'toggle_ai_brightness' } },
        xiaomi_key: { enabled: true, action: { type: 'open_main_window' } },
        copilot_key: { enabled: false, action: { type: 'none' } },
      } as T;

    case 'set_hotkey_config':
      return undefined as T;

    case 'start_key_detect':
      return undefined as T;

    case 'get_detected_key':
      return 162 as T; // VK_LCONTROL

    case 'is_hook_active':
      return true as T;

    // ── WiFi ─────────────────────────────────────────────────────────────────
    case 'wifi_scan':
      return [
        { ssid: 'MiHome-2.4G', signal: 85, security: 'WPA2', connected: true },
        { ssid: 'TP-Link_5G', signal: 62, security: 'WPA2', connected: false },
        { ssid: 'eduroam', signal: 40, security: 'WPA2-Enterprise', connected: false },
      ] as T;

    case 'wifi_status':
      return {
        connected: true,
        ssid: 'Ramtula & Freitas',
        signal: 91,
        interface: 'Intel(R) Wi-Fi 6E AX211 160MHz',
      } as T;

    case 'wifi_connect':
      return undefined as T;

    case 'wifi_disconnect':
      return undefined as T;

    default:
      console.warn(`[mock] Unknown command: ${command}`, args);
      return undefined as T;
  }
}

// Re-export the rest of the tauri core API as no-ops so imports don't break
export const transformCallback = () => 0;
export const convertFileSrc = (p: string) => p;
export const Channel = class {};
export const PluginListener = class {};
export const addPluginListener = async () => ({ unregister: async () => {} });
export const checkPermissions = async () => ({});
export const requestPermissions = async () => ({});
// Minimal Resource base class , plugins (e.g. updater) subclass it and
// consume the resource id via super(rid) + .rid.
export class Resource {
  rid: number;

  constructor(rid: number) {
    this.rid = rid;
  }

  async close(): Promise<void> {}
}
