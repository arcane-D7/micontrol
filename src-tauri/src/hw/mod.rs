//! Hardware abstraction layer for MiControl.
//!
//! Each sub-module wraps a specific hardware domain (battery, display,
//! fan, audio, etc.) accessed via WMI, IoTService IPC, IOCTL, or
//! Windows API calls.

pub mod adapter_power;
pub mod audio;
pub mod audio_effects;
pub mod battery;
pub mod bios_info;
pub mod ble_advertise;
pub mod ble_presence;
pub mod ble_scan;
pub mod charging;
pub mod cleanup;
pub mod color_calibration;
pub mod crash_recovery;
pub mod discovery;
pub mod display;
#[cfg(windows)]
pub mod display_off;
pub mod driver_catalog;
pub mod driver_prepare;
pub mod ec_log;
pub mod ecram;
pub mod ecram_service_mgmt;
pub mod errors;
pub mod event_log;
pub mod eye_protection;
pub mod face;
pub mod fan;
pub mod fn_key;
pub mod hotkeys;
pub mod hq_wmi;
pub mod icc_catalog;
pub mod iot_events;
pub mod iot_watchdog;
pub mod iotservice;
pub mod ish_sensors;
pub mod kde_connect;
pub mod localsend;
pub mod me_health;
pub mod mic;
pub mod nfc_pairing;
pub mod npu_sysman;
pub mod npu_util;
pub mod os_turbo;
pub mod os_turbo_log;
pub mod os_turbo_policy;
pub mod os_turbo_stats;
pub mod os_turbo_suggest;
#[cfg(windows)]
pub mod osd;
pub mod overview;
pub mod panel_edid;
pub mod performance;
pub mod phone_link;
#[cfg(windows)]
pub mod power_listener;
pub mod processes;
pub mod scenario_rules;
pub mod scrcpy_bridge;
pub mod screen_cast;
pub mod security_scan;
pub mod startup;
pub mod startup_manager;
pub mod syncthing;
pub mod sys_opt;
pub mod system_info;
pub mod taskmgr;
pub mod thermal;
pub mod touchpad;
pub mod transcription;
pub mod update;
pub mod wifi;
#[cfg(windows)]
pub mod wmi_cache;
pub mod wmi_ec;
pub mod wmi_inventory;
