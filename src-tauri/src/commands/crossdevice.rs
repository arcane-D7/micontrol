//! Tauri commands for cross-device / IoT features (MIOT-04+).
//!
//! Exposes BLE phone presence status/config to the frontend. Future MIOT
//! features (LocalSend, scrcpy, transcription, KDE Connect, Syncthing) attach
//! their commands here so the cross-device tab has one command surface.

use crate::hw::ble_presence::{PresenceConfig, PresenceStatus};
use crate::hw::ble_scan::BleScanResult;
use crate::hw::errors::{HardwareError, HardwareResult};
use crate::hw::kde_connect::KdeDevice;
use crate::hw::localsend::{LocalSendConfig, LocalSendPeer, ReceiverStatus, SendReport};
use crate::hw::nfc_pairing::NfcGuidance;
use crate::hw::scrcpy_bridge::ScrcpyStatus;
use crate::hw::syncthing::{SyncthingConfig, SyncthingStatus};
use crate::hw::transcription::TranscriptionStatus;
use std::time::Duration;

impl From<HardwareError> for tauri::ipc::InvokeError {
    fn from(error: HardwareError) -> Self {
        String::from(error).into()
    }
}

/// Current BLE presence state (phone near/far/unknown + telemetry).
#[tauri::command]
pub async fn get_presence_status() -> HardwareResult<PresenceStatus> {
    Ok(crate::hw::ble_presence::get_presence_status())
}

/// Load the persisted presence configuration for the UI to pre-fill.
#[tauri::command]
pub async fn get_presence_config() -> HardwareResult<PresenceConfig> {
    Ok(PresenceConfig::load())
}

/// Persist presence config (enable toggle, phone MAC/name, RSSI threshold,
/// auto-lock). If enabled and the monitor is not running yet, starts it.
#[tauri::command]
pub async fn set_presence_config(config: PresenceConfig) -> HardwareResult<()> {
    config.save();
    if config.enabled {
        crate::hw::ble_presence::start_presence_monitor();
    }
    Ok(())
}

/// Trigger a one-off presence scan; returns the updated status.
#[tauri::command]
pub async fn scan_presence_now() -> HardwareResult<PresenceStatus> {
    crate::hw::ble_presence::scan_now();
    // Give the one-off scanner a moment to land a result (best-effort).
    tokio::time::sleep(std::time::Duration::from_millis(6000)).await;
    Ok(crate::hw::ble_presence::get_presence_status())
}

/// Discover BLE devices for the pairing modal: Windows-paired devices
/// (primary, from WinRT `DeviceInformation`) + a short active scan.
/// `seconds` caps the active scan (default 5, clamped ≤ 20).
#[tauri::command]
pub async fn ble_discover(seconds: Option<u64>) -> HardwareResult<BleScanResult> {
    let secs = seconds.unwrap_or(5).clamp(1, 20);
    Ok(crate::hw::ble_scan::discover_devices(secs).await)
}

/// Read the BLE-advertising config (enabled + advertised name) for the UI.
#[tauri::command]
pub async fn ble_advertise_config() -> HardwareResult<crate::hw::ble_advertise::BleAdvertiseConfig>
{
    Ok(crate::hw::ble_advertise::get_config())
}

/// Persist the BLE-advertising config and start/stop the publisher so the PC
/// is discoverable by nearby phones via BLE.
#[tauri::command]
pub async fn set_ble_advertise_config(
    config: crate::hw::ble_advertise::BleAdvertiseConfig,
) -> HardwareResult<()> {
    let mut cfg = config;
    cfg.set_enabled(cfg.enabled);
    Ok(())
}

/// True while the BLE advertiser is actually running (publisher Started).
#[tauri::command]
pub async fn ble_advertise_status() -> HardwareResult<bool> {
    Ok(crate::hw::ble_advertise::is_advertising())
}

/// Discover LocalSend peers on the LAN for `seconds` (default 3).
#[tauri::command]
pub async fn localsend_discover(seconds: Option<u64>) -> HardwareResult<Vec<LocalSendPeer>> {
    let secs = seconds.unwrap_or(3).min(15);
    Ok(crate::hw::localsend::discover_peers(Duration::from_secs(secs)).await)
}

/// Send files to a discovered LocalSend peer.
#[tauri::command]
pub async fn localsend_send_files(
    peer: LocalSendPeer,
    paths: Vec<String>,
) -> HardwareResult<SendReport> {
    crate::hw::localsend::send_files(&peer, &paths)
        .await
        .map_err(HardwareError::Other)
}

/// Start the embedded LocalSend receiver.
///
/// The app handle is what lets an incoming transfer ask the UI for consent;
/// without it every transfer is declined. Nothing is auto-accepted except the
/// devices the user explicitly added to the auto-accept list.
#[tauri::command]
pub async fn localsend_receiver_start(app: tauri::AppHandle) -> HardwareResult<ReceiverStatus> {
    let port = crate::hw::localsend::start_receiver(app).map_err(HardwareError::Other)?;
    let mut status = crate::hw::localsend::receiver_status();
    status.port = port;
    Ok(status)
}

/// Stop the embedded LocalSend receiver.
#[tauri::command]
pub async fn localsend_receiver_stop() -> HardwareResult<ReceiverStatus> {
    crate::hw::localsend::stop_receiver();
    Ok(crate::hw::localsend::receiver_status())
}

/// Current LocalSend receiver status.
#[tauri::command]
pub async fn localsend_receiver_status() -> HardwareResult<ReceiverStatus> {
    Ok(crate::hw::localsend::receiver_status())
}

/// Answer the consent prompt for an incoming transfer.
///
/// `remember` opts the sending device into the auto-accept list, so the next
/// transfer from it is not interrupted. Returns an error when the prompt has
/// already expired (the sender gave up, or the 60 s window closed), so the UI
/// can say so instead of pretending it was accepted.
#[tauri::command]
pub async fn localsend_respond_consent(
    session_id: String,
    accept: bool,
    remember: Option<bool>,
) -> HardwareResult<()> {
    if remember.unwrap_or(false) && accept {
        // Only a device that just asked can be remembered, and only after the
        // user said yes , the fingerprint comes from the pending prompt, not
        // from the caller, so the UI cannot whitelist an arbitrary id.
        if let Some(pending) = crate::hw::localsend::pending_device(&session_id) {
            let mut cfg = LocalSendConfig::load();
            if cfg.allow_device(&pending) {
                cfg.save();
                log::info!("[localsend] device {pending} added to the auto-accept list");
            }
        }
    }
    if crate::hw::localsend::respond_consent(&session_id, accept) {
        Ok(())
    } else {
        Err(HardwareError::Other(
            "This transfer request has expired. Ask the sender to retry.".into(),
        ))
    }
}

/// Read the receiver settings (auto-accept list + size limit).
#[tauri::command]
pub async fn localsend_config() -> HardwareResult<LocalSendConfig> {
    Ok(LocalSendConfig::load())
}

/// Opt a device in/out of auto-accept.
#[tauri::command]
pub async fn localsend_set_auto_accept(
    fingerprint: String,
    enabled: bool,
) -> HardwareResult<LocalSendConfig> {
    let mut cfg = LocalSendConfig::load();
    let changed = if enabled {
        cfg.allow_device(&fingerprint)
    } else {
        cfg.forget_device(&fingerprint)
    };
    if changed {
        cfg.save();
    }
    Ok(cfg)
}

/// Change the per-file size limit (MiB).
#[tauri::command]
pub async fn localsend_set_max_upload_mb(max_upload_mb: u64) -> HardwareResult<LocalSendConfig> {
    let mut cfg = LocalSendConfig::load();
    cfg.max_upload_mb = max_upload_mb.clamp(1, crate::hw::localsend::MAX_MAX_UPLOAD_MB);
    cfg.save();
    Ok(cfg)
}

/// scrcpy orchestration (MIOT-07): turn the phone camera into a webcam.
/// Returns a friendly `not-installed` state when the binary is missing.
#[tauri::command]
pub async fn scrcpy_status() -> HardwareResult<ScrcpyStatus> {
    Ok(crate::hw::scrcpy_bridge::status())
}

/// Start `scrcpy --camera-facing=front` (detached child, PID-tracked).
#[tauri::command]
pub async fn scrcpy_start() -> HardwareResult<u32> {
    crate::hw::scrcpy_bridge::start_camera().map_err(HardwareError::Other)
}

/// Stop the running scrcpy child process.
#[tauri::command]
pub async fn scrcpy_stop() -> HardwareResult<()> {
    crate::hw::scrcpy_bridge::stop_camera().map_err(HardwareError::Other)
}

/// Install scrcpy via winget (background task; may take a minute).
#[tauri::command]
pub async fn scrcpy_install() -> HardwareResult<()> {
    // S69: FIXED pool with a long budget , winget installs take minutes.
    crate::util::fixed_pool::run_blocking_timeout(
        std::time::Duration::from_secs(600),
        crate::hw::scrcpy_bridge::install_scrcpy,
    )
    .await
    .map_err(|e| HardwareError::Other(format!("install task failed: {e}")))?
    .map_err(HardwareError::Other)
}

/// Local transcription status: binary installed? model downloaded?
#[tauri::command]
pub async fn transcription_status() -> HardwareResult<TranscriptionStatus> {
    Ok(crate::hw::transcription::status())
}

/// Download the int8 paraformer model into app-data (best-effort, streams
/// from GitHub releases). Returns the model dir when ready.
#[tauri::command]
pub async fn transcription_download_model() -> HardwareResult<String> {
    let dir = crate::hw::transcription::download_model().map_err(HardwareError::Other)?;
    Ok(dir.display().to_string())
}

/// Install the sherpa-onnx CLI (downloads the official Windows build into
/// app-data , not on winget). Runs on the fixed pool (S69) with a long budget.
#[tauri::command]
pub async fn transcription_install_binary() -> HardwareResult<String> {
    let dir = crate::util::fixed_pool::run_blocking_timeout(
        std::time::Duration::from_secs(600),
        crate::hw::transcription::install_binary,
    )
    .await
    .map_err(|e| HardwareError::Other(format!("install task failed: {e}")))?
    .map_err(HardwareError::Other)?;
    Ok(dir.display().to_string())
}

/// Transcribe a local `.wav` file with sherpa-onnx (on-device, no cloud).
#[tauri::command]
pub async fn transcribe_audio(wav_path: String) -> HardwareResult<String> {
    crate::hw::transcription::transcribe(&wav_path).map_err(HardwareError::Other)
}

/// Discover KDE Connect devices on the LAN (UDP 1716 broadcast identity).
/// Returns the devices found during the sweep.
#[tauri::command]
pub async fn kde_discover(seconds: Option<u32>) -> HardwareResult<Vec<KdeDevice>> {
    let secs = seconds.unwrap_or(3).clamp(1, 15);
    let devs = crate::hw::kde_connect::discover_devices(Duration::from_secs(secs as u64)).await;
    Ok(devs)
}

/// Send a `kdeconnect.ping` to a discovered device (non-TLS MVP).
#[tauri::command]
pub async fn kde_ping(device: KdeDevice) -> HardwareResult<bool> {
    crate::hw::kde_connect::send_ping(&device, Duration::from_secs(5))
        .await
        .map_err(HardwareError::Other)
}

/// Build NFC pairing guidance for the UI (deep link + NDEF handshake text).
#[tauri::command]
pub fn nfc_guidance(
    display_name: String,
    fingerprint: Option<String>,
    pair_uri: Option<String>,
) -> HardwareResult<NfcGuidance> {
    Ok(crate::hw::nfc_pairing::guidance(
        &display_name,
        fingerprint.as_deref(),
        pair_uri.as_deref(),
    ))
}

/// Build a user-defined NFC tag payload (URI / text / internal action).
/// Returns the base64 NDEF bytes + a human description, ready for the user to
/// write to a blank NFC tag with their phone (e.g. NFC Tools) or scan as QR.
#[tauri::command]
pub fn nfc_build_custom(
    request: crate::hw::nfc_pairing::NfcCustomRequest,
) -> HardwareResult<crate::hw::nfc_pairing::NfcCustomResult> {
    crate::hw::nfc_pairing::build_custom_tag(&request).map_err(HardwareError::Other)
}

/// Open the Phone Link pairing wizard via the `ms-phone-link:` deep link
/// (built by `nfc_guidance`). Safe: only Phone-Link schemes are allowed.
#[tauri::command]
pub fn nfc_open_link(uri: String) -> HardwareResult<()> {
    crate::hw::phone_link::launch_phone_link_pairing(&uri)
}

/// Syncthing: fetch the compact status (reachable? version? folders?).
#[tauri::command]
pub async fn syncthing_status(config: Option<SyncthingConfig>) -> HardwareResult<SyncthingStatus> {
    let cfg = config.unwrap_or_default();
    Ok(crate::hw::syncthing::get_status(&cfg).await)
}

/// Syncthing: pause/resume a folder (requires read+write API key).
#[tauri::command]
pub async fn syncthing_set_folder(
    config: Option<SyncthingConfig>,
    folder_id: String,
    paused: bool,
) -> HardwareResult<()> {
    let cfg = config.unwrap_or_default();
    crate::hw::syncthing::set_folder_paused(&cfg, &folder_id, paused)
        .await
        .map_err(HardwareError::Other)
}
