//! Virtual-display screen-off workaround for Windows Modern Standby.

use crate::hw::errors::{HardwareError, HardwareResult};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

const STATE_MAGIC: &[u8; 8] = b"MCSDOFF1";
const STATE_VERSION: u32 = 1;
const STATE_HEADER_SIZE: usize = 8 + 5 * std::mem::size_of::<u32>();

fn encode_state<P: Copy, M: Copy>(paths: &[P], modes: &[M]) -> Option<Vec<u8>> {
    let path_count = u32::try_from(paths.len()).ok()?;
    let mode_count = u32::try_from(modes.len()).ok()?;
    let path_bytes = std::mem::size_of_val(paths);
    let mode_bytes = std::mem::size_of_val(modes);
    let mut bytes = Vec::with_capacity(
        STATE_HEADER_SIZE
            .checked_add(path_bytes)?
            .checked_add(mode_bytes)?,
    );
    bytes.extend_from_slice(STATE_MAGIC);
    for value in [
        STATE_VERSION,
        u32::try_from(std::mem::size_of::<P>()).ok()?,
        u32::try_from(std::mem::size_of::<M>()).ok()?,
        path_count,
        mode_count,
    ] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    let paths_raw = unsafe { std::slice::from_raw_parts(paths.as_ptr().cast::<u8>(), path_bytes) };
    let modes_raw = unsafe { std::slice::from_raw_parts(modes.as_ptr().cast::<u8>(), mode_bytes) };
    bytes.extend_from_slice(paths_raw);
    bytes.extend_from_slice(modes_raw);
    Some(bytes)
}

fn decode_state<P: Copy + Default, M: Copy + Default>(bytes: &[u8]) -> Option<(Vec<P>, Vec<M>)> {
    if bytes.len() < STATE_HEADER_SIZE || &bytes[..8] != STATE_MAGIC {
        return None;
    }
    let mut fields = [0u32; 5];
    for (index, field) in fields.iter_mut().enumerate() {
        let start = 8 + index * 4;
        *field = u32::from_le_bytes(bytes[start..start + 4].try_into().ok()?);
    }
    if fields[0] != STATE_VERSION
        || fields[1] as usize != std::mem::size_of::<P>()
        || fields[2] as usize != std::mem::size_of::<M>()
    {
        return None;
    }
    let path_count = fields[3] as usize;
    let mode_count = fields[4] as usize;
    let path_bytes = path_count.checked_mul(std::mem::size_of::<P>())?;
    let mode_bytes = mode_count.checked_mul(std::mem::size_of::<M>())?;
    let expected = STATE_HEADER_SIZE
        .checked_add(path_bytes)?
        .checked_add(mode_bytes)?;
    if bytes.len() != expected {
        return None;
    }
    let mut paths = vec![P::default(); path_count];
    let mut modes = vec![M::default(); mode_count];
    unsafe {
        std::ptr::copy_nonoverlapping(
            bytes[STATE_HEADER_SIZE..].as_ptr(),
            paths.as_mut_ptr().cast(),
            path_bytes,
        );
        std::ptr::copy_nonoverlapping(
            bytes[STATE_HEADER_SIZE + path_bytes..].as_ptr(),
            modes.as_mut_ptr().cast(),
            mode_bytes,
        );
    }
    Some((paths, modes))
}

static ACTIVE: AtomicBool = AtomicBool::new(false);
static ESC_SEEN: AtomicBool = AtomicBool::new(false);

const SDC_APPLY: u32 = 0x80;
const SDC_USE_SUPPLIED_DISPLAY_CONFIG: u32 = 0x20;
const SDC_ALLOW_CHANGES: u32 = 0x400;
const SDC_TOPOLOGY_INTERNAL: u32 = 0x01;
const SDC_TOPOLOGY_EXTERNAL: u32 = 0x08;
const DISPLAYCONFIG_PATH_ACTIVE: u32 = 0x1;

#[cfg(windows)]
use windows::Win32::Devices::Display::{
    DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes, QueryDisplayConfig,
    DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME, DISPLAYCONFIG_DEVICE_INFO_HEADER,
    DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO, DISPLAYCONFIG_TARGET_DEVICE_NAME,
    QDC_ALL_PATHS, QDC_ONLY_ACTIVE_PATHS, QUERY_DISPLAY_CONFIG_FLAGS,
};
#[cfg(windows)]
use windows::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS};
const VK_ESCAPE: u32 = 0x1b;

pub fn is_screen_off_active() -> bool {
    ACTIVE.load(Ordering::Acquire)
}

fn restore_key_held_long_enough(elapsed: Duration) -> bool {
    elapsed >= Duration::from_millis(crate::hw::hotkeys::HOLD_MS)
}

pub(crate) fn restore_hold_keys(map: &crate::hw::hotkeys::HotkeyMap) -> Vec<(u32, String)> {
    [
        (0xB6, &map.ai_key),
        (0xB7, &map.xiaomi_key),
        (0xC3, &map.copilot_key),
    ]
    .into_iter()
    .filter(|(_, binding)| {
        binding.enabled
            && binding.hold_action == Some(crate::hw::hotkeys::HotkeyAction::ToggleScreenOff)
    })
    .map(|(vk, binding)| {
        (
            vk,
            binding
                .label
                .clone()
                .unwrap_or_else(|| format!("VK {vk:#04X}")),
        )
    })
    .collect()
}
const WM_KEYDOWN: u32 = 0x0100;
const WM_SYSKEYDOWN: u32 = 0x0104;
const WH_KEYBOARD_LL: i32 = 13;

fn escape_state_pressed(state: i16) -> bool {
    state & (0x8000_u16 | 0x0001) as i16 != 0
}

#[repr(C)]
union ReasonDetail {
    simple_reason_string: *const u16,
    reserved: [usize; 2],
}

#[repr(C)]
struct ReasonContext {
    version: u32,
    flags: u32,
    reason: ReasonDetail,
}

#[repr(C)]
struct KeyboardHookData {
    vk_code: u32,
    scan_code: u32,
    flags: u32,
    time: u32,
    extra_info: usize,
}

#[repr(C)]
struct Message {
    hwnd: *mut std::ffi::c_void,
    message: u32,
    w_param: usize,
    l_param: isize,
    time: u32,
    point_x: i32,
    point_y: i32,
}

type HookProc = unsafe extern "system" fn(i32, usize, isize) -> isize;

#[link(name = "user32")]
unsafe extern "system" {
    fn SetDisplayConfig(
        paths: u32,
        path_array: *mut std::ffi::c_void,
        modes: u32,
        mode_array: *mut std::ffi::c_void,
        flags: u32,
    ) -> i32;
    fn GetAsyncKeyState(key: i32) -> i16;
    fn SetWindowsHookExW(
        id: i32,
        proc: Option<HookProc>,
        module: *mut std::ffi::c_void,
        thread_id: u32,
    ) -> *mut std::ffi::c_void;
    fn UnhookWindowsHookEx(hook: *mut std::ffi::c_void) -> i32;
    fn CallNextHookEx(
        hook: *mut std::ffi::c_void,
        code: i32,
        w_param: usize,
        l_param: isize,
    ) -> isize;
    fn PeekMessageW(
        message: *mut Message,
        hwnd: *mut std::ffi::c_void,
        min: u32,
        max: u32,
        remove: u32,
    ) -> i32;
    fn TranslateMessage(message: *const Message) -> i32;
    fn DispatchMessageW(message: *const Message) -> isize;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn PowerCreateRequest(context: *const ReasonContext) -> *mut std::ffi::c_void;
    fn PowerSetRequest(handle: *mut std::ffi::c_void, request_type: i32) -> i32;
    fn PowerClearRequest(handle: *mut std::ffi::c_void, request_type: i32) -> i32;
    fn CloseHandle(handle: *mut std::ffi::c_void) -> i32;
    fn SetThreadExecutionState(flags: u32) -> u32;
}

unsafe extern "system" fn keyboard_hook(code: i32, w_param: usize, l_param: isize) -> isize {
    if code >= 0 && (w_param as u32 == WM_KEYDOWN || w_param as u32 == WM_SYSKEYDOWN) {
        let data = unsafe { &*(l_param as *const KeyboardHookData) };
        if data.vk_code == VK_ESCAPE {
            ESC_SEEN.store(true, Ordering::Release);
            return 1;
        }
    }
    unsafe { CallNextHookEx(std::ptr::null_mut(), code, w_param, l_param) }
}

struct ActiveGuard;
impl Drop for ActiveGuard {
    fn drop(&mut self) {
        ACTIVE.store(false, Ordering::Release);
    }
}

struct PowerRequest {
    handle: *mut std::ffi::c_void,
    display: bool,
    system: bool,
    execution: bool,
}
impl Drop for PowerRequest {
    fn drop(&mut self) {
        unsafe {
            if self.display {
                PowerClearRequest(self.handle, 0);
            }
            if self.system {
                PowerClearRequest(self.handle, 1);
            }
            if self.execution {
                PowerClearRequest(self.handle, 3);
            }
            CloseHandle(self.handle);
            SetThreadExecutionState(0x80000000);
        }
        log::info!("[display] screen off: power requests released");
    }
}

fn acquire_power_request() -> HardwareResult<PowerRequest> {
    let reason: Vec<u16> = "Ecra virtual: painel interno desligado sem standby\0"
        .encode_utf16()
        .collect();
    let context = ReasonContext {
        version: 0,
        flags: 1,
        reason: ReasonDetail {
            simple_reason_string: reason.as_ptr(),
        },
    };
    let handle = unsafe { PowerCreateRequest(&context) };
    if handle.is_null() || handle as isize == -1 {
        return Err(HardwareError::Display("PowerCreateRequest falhou".into()));
    }
    let mut request = PowerRequest {
        handle,
        display: false,
        system: false,
        execution: false,
    };
    unsafe {
        request.display = PowerSetRequest(handle, 0) != 0;
        request.system = PowerSetRequest(handle, 1) != 0;
        request.execution = PowerSetRequest(handle, 3) != 0;
        SetThreadExecutionState(0x80000001);
    }
    log::info!(
        "[display] screen off: power requests display={} system={} execution={}",
        request.display,
        request.system,
        request.execution
    );
    Ok(request)
}

fn wait_for_escape() {
    ESC_SEEN.store(false, Ordering::Release);
    let restore_keys = restore_hold_keys(&crate::hw::hotkeys::load_config());
    let thread_restore_keys = restore_keys.clone();
    let (ready_tx, ready_rx) = std::sync::mpsc::channel();
    let thread = std::thread::spawn(move || {
        let mut message = Message {
            hwnd: std::ptr::null_mut(),
            message: 0,
            w_param: 0,
            l_param: 0,
            time: 0,
            point_x: 0,
            point_y: 0,
        };
        unsafe { PeekMessageW(&mut message, std::ptr::null_mut(), 0, 0, 0) };

        let mut escape_state = unsafe { GetAsyncKeyState(VK_ESCAPE as i32) };
        if escape_state & i16::MIN != 0 {
            let release_deadline = std::time::Instant::now() + Duration::from_secs(3);
            while escape_state & i16::MIN != 0 && std::time::Instant::now() < release_deadline {
                std::thread::sleep(Duration::from_millis(15));
                escape_state = unsafe { GetAsyncKeyState(VK_ESCAPE as i32) };
            }
        }

        let mut hook = unsafe {
            SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_hook), std::ptr::null_mut(), 0)
        };
        let _ = ready_tx.send(!hook.is_null());
        let mut warned_rearm = false;
        let mut next_rearm = std::time::Instant::now() + Duration::from_secs(1);
        let mut hook_caught = false;
        let mut restore_started: Option<(u32, std::time::Instant)> = None;
        let restore_vk = loop {
            while unsafe { PeekMessageW(&mut message, std::ptr::null_mut(), 0, 0, 1) } != 0 {
                unsafe {
                    TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
            }
            if ESC_SEEN.swap(false, Ordering::AcqRel) {
                hook_caught = true;
                break None;
            }
            if escape_state_pressed(unsafe { GetAsyncKeyState(VK_ESCAPE as i32) }) {
                break None;
            }
            let held_vk = thread_restore_keys.iter().find_map(|(vk, _)| {
                (unsafe { GetAsyncKeyState(*vk as i32) } & i16::MIN != 0).then_some(*vk)
            });
            if let Some(vk) = held_vk {
                match restore_started {
                    Some((tracked_vk, _)) if tracked_vk == vk => {}
                    _ => restore_started = Some((vk, std::time::Instant::now())),
                }
                if restore_key_held_long_enough(restore_started.unwrap().1.elapsed()) {
                    break Some(vk);
                }
            } else {
                restore_started = None;
            }
            if std::time::Instant::now() >= next_rearm {
                if !hook.is_null() {
                    unsafe { UnhookWindowsHookEx(hook) };
                }
                hook = unsafe {
                    SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_hook), std::ptr::null_mut(), 0)
                };
                if hook.is_null() && !warned_rearm {
                    log::warn!("[display] screen off: keyboard hook re-arm failed; polling GetAsyncKeyState for Escape");
                    warned_rearm = true;
                }
                next_rearm = std::time::Instant::now() + Duration::from_secs(1);
            }
            std::thread::sleep(Duration::from_millis(15));
        };
        if !hook.is_null() {
            unsafe { UnhookWindowsHookEx(hook) };
        }
        (hook_caught, restore_vk)
    });
    let initial_hooked = ready_rx.recv().unwrap_or(false);
    let (hook_caught, restore_vk) = thread.join().unwrap_or((false, None));
    if let Some(vk) = restore_vk {
        let label = restore_keys
            .iter()
            .find(|(key, _)| *key == vk)
            .map(|(_, label)| label.as_str())
            .unwrap_or("key");
        log::info!("[display] screen off: {label} held 5 s");
    } else if hook_caught {
        log::info!("[display] screen off: Escape captured by keyboard hook");
    } else if !initial_hooked {
        log::warn!("[display] screen off: keyboard hook unavailable; Escape captured by GetAsyncKeyState polling");
    } else {
        log::warn!("[display] screen off: Escape captured by GetAsyncKeyState polling");
    }
}

fn find_virtual_path_index(names: &[(String, String)]) -> Option<usize> {
    names.iter().position(|(device_path, friendly_name)| {
        device_path.to_ascii_lowercase().contains("mtt1337")
            || friendly_name.to_ascii_lowercase().contains("virtual")
    })
}

fn set_only_path_active(flags: &mut [u32], active_index: usize) -> bool {
    if active_index >= flags.len() {
        return false;
    }
    for (index, value) in flags.iter_mut().enumerate() {
        if index == active_index {
            *value |= DISPLAYCONFIG_PATH_ACTIVE;
        } else {
            *value &= !DISPLAYCONFIG_PATH_ACTIVE;
        }
    }
    true
}

#[cfg(windows)]
fn state_file() -> Option<std::path::PathBuf> {
    std::env::var("LOCALAPPDATA")
        .ok()
        .filter(|value| !value.is_empty())
        .map(|value| {
            std::path::PathBuf::from(value)
                .join("MiControl")
                .join("screen_off_state.bin")
        })
}

#[cfg(windows)]
fn save_state(
    paths: &[DISPLAYCONFIG_PATH_INFO],
    modes: &[DISPLAYCONFIG_MODE_INFO],
) -> HardwareResult<()> {
    use std::io::Write;
    let path = state_file()
        .ok_or_else(|| HardwareError::Display("LOCALAPPDATA não está disponível".into()))?;
    let parent = path
        .parent()
        .ok_or_else(|| HardwareError::Display("Caminho de estado inválido".into()))?;
    std::fs::create_dir_all(parent)
        .map_err(|e| HardwareError::Display(format!("Falha ao criar estado de ecrã: {e}")))?;
    let bytes = encode_state(paths, modes)
        .ok_or_else(|| HardwareError::Display("Snapshot de ecrã demasiado grande".into()))?;
    let temp = parent.join(format!("screen_off_state.{}.tmp", std::process::id()));
    let result = (|| -> std::io::Result<()> {
        let mut file = std::fs::File::create(&temp)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        std::fs::rename(&temp, &path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result.map_err(|e| HardwareError::Display(format!("Falha ao guardar estado de ecrã: {e}")))
}

#[cfg(windows)]
fn remove_state() {
    let Some(path) = state_file() else { return };
    if let Err(error) = std::fs::remove_file(path) {
        if error.kind() != std::io::ErrorKind::NotFound {
            log::warn!("[display] screen off: could not remove state file: {error}");
        }
    }
}

#[cfg(windows)]
pub fn recover_screen_off_state() {
    let Some(path) = state_file() else { return };
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
        Err(error) => {
            log::warn!("[display] screen off: could not read stale state: {error}");
            return;
        }
    };
    let Some((paths, modes)) =
        decode_state::<DISPLAYCONFIG_PATH_INFO, DISPLAYCONFIG_MODE_INFO>(&bytes)
    else {
        log::warn!("[display] screen off: malformed stale state removed");
        remove_state();
        return;
    };
    let outcome = restore_saved_topology(&paths, &modes);
    if outcome.succeeded() {
        remove_state();
    }
}

#[cfg(not(windows))]
pub fn recover_screen_off_state() {}

#[cfg(windows)]
struct DisplayConfig {
    paths: Vec<DISPLAYCONFIG_PATH_INFO>,
    modes: Vec<DISPLAYCONFIG_MODE_INFO>,
}

#[cfg(windows)]
unsafe fn query_config(flags: QUERY_DISPLAY_CONFIG_FLAGS) -> HardwareResult<DisplayConfig> {
    for _ in 0..5 {
        let mut path_count = 0;
        let mut mode_count = 0;
        let rc = unsafe { GetDisplayConfigBufferSizes(flags, &mut path_count, &mut mode_count) };
        if rc != ERROR_SUCCESS {
            return Err(HardwareError::Display(format!(
                "GetDisplayConfigBufferSizes failed: {}",
                rc.0
            )));
        }
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); path_count as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); mode_count as usize];
        let rc = unsafe {
            QueryDisplayConfig(
                flags,
                &mut path_count,
                paths.as_mut_ptr(),
                &mut mode_count,
                modes.as_mut_ptr(),
                None,
            )
        };
        if rc == ERROR_INSUFFICIENT_BUFFER {
            continue;
        }
        if rc != ERROR_SUCCESS {
            return Err(HardwareError::Display(format!(
                "QueryDisplayConfig failed: {}",
                rc.0
            )));
        }
        paths.truncate(path_count as usize);
        modes.truncate(mode_count as usize);
        return Ok(DisplayConfig { paths, modes });
    }
    Err(HardwareError::Display(
        "QueryDisplayConfig: too many retries (display config keeps changing)".into(),
    ))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct TopologyPath {
    source_id: u32,
    target_id: u32,
    width: u32,
    height: u32,
}

fn topologies_match(saved: &[TopologyPath], current: &[TopologyPath]) -> bool {
    saved.len() == current.len()
        && saved
            .iter()
            .zip(current)
            .all(|(saved, current)| saved == current)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum RestoreOutcome {
    AlreadySaved,
    RestoredExactly,
    FallbackInternal,
    Failed,
}

impl RestoreOutcome {
    fn succeeded(self) -> bool {
        !matches!(self, Self::Failed)
    }
}

#[cfg(windows)]
fn topology_paths(
    paths: &[DISPLAYCONFIG_PATH_INFO],
    modes: &[DISPLAYCONFIG_MODE_INFO],
) -> Vec<TopologyPath> {
    paths
        .iter()
        .map(|path| {
            let mode_index = unsafe { path.sourceInfo.Anonymous.modeInfoIdx };
            let dimensions = modes
                .get(mode_index as usize)
                .map(|mode| unsafe {
                    let source = mode.Anonymous.sourceMode;
                    (source.width, source.height)
                })
                .unwrap_or_default();
            TopologyPath {
                source_id: path.sourceInfo.id,
                target_id: path.targetInfo.id,
                width: dimensions.0,
                height: dimensions.1,
            }
        })
        .collect()
}

#[cfg(windows)]
fn restore_saved_topology(
    paths: &[DISPLAYCONFIG_PATH_INFO],
    modes: &[DISPLAYCONFIG_MODE_INFO],
) -> RestoreOutcome {
    if let Ok(current) = unsafe { query_config(QDC_ONLY_ACTIVE_PATHS) } {
        if topologies_match(
            &topology_paths(paths, modes),
            &topology_paths(&current.paths, &current.modes),
        ) {
            log::info!("[display] screen off: current topology already matches the saved snapshot");
            return RestoreOutcome::AlreadySaved;
        }
    }

    let strict = unsafe {
        SetDisplayConfig(
            paths.len() as u32,
            paths.as_ptr().cast_mut().cast(),
            modes.len() as u32,
            modes.as_ptr().cast_mut().cast(),
            SDC_USE_SUPPLIED_DISPLAY_CONFIG | SDC_APPLY,
        )
    };
    if strict == 0 {
        return verify_saved_topology(paths, modes);
    }
    log::warn!("[display] screen off: strict exact restore failed with code {strict}");
    let relaxed = unsafe {
        SetDisplayConfig(
            paths.len() as u32,
            paths.as_ptr().cast_mut().cast(),
            modes.len() as u32,
            modes.as_ptr().cast_mut().cast(),
            SDC_USE_SUPPLIED_DISPLAY_CONFIG | SDC_APPLY | SDC_ALLOW_CHANGES,
        )
    };
    if relaxed == 0 {
        return verify_saved_topology(paths, modes);
    }
    log::warn!("[display] screen off: exact restore attempts failed with codes strict={strict}, allow_changes={relaxed}");
    let fallback = unsafe {
        SetDisplayConfig(
            0,
            std::ptr::null_mut(),
            0,
            std::ptr::null_mut(),
            SDC_TOPOLOGY_INTERNAL | SDC_APPLY,
        )
    };
    if fallback == 0 {
        log::warn!("[display] screen off: exact restore failed, fell back to internal topology");
        RestoreOutcome::FallbackInternal
    } else {
        log::warn!("[display] screen off: exact restore and internal topology fallback failed with codes strict={strict}, allow_changes={relaxed}, internal={fallback}");
        RestoreOutcome::Failed
    }
}

#[cfg(windows)]
fn verify_saved_topology(
    paths: &[DISPLAYCONFIG_PATH_INFO],
    modes: &[DISPLAYCONFIG_MODE_INFO],
) -> RestoreOutcome {
    match unsafe { query_config(QDC_ONLY_ACTIVE_PATHS) } {
        Ok(current) => {
            let saved = topology_paths(paths, modes);
            let actual = topology_paths(&current.paths, &current.modes);
            if topologies_match(&saved, &actual) {
                log::info!(
                    "[display] screen off: saved topology restored exactly ({} path(s))",
                    saved.len()
                );
                RestoreOutcome::RestoredExactly
            } else {
                log::warn!("[display] screen off: restore verification did not match saved topology (saved {} path(s), current {} path(s))", saved.len(), actual.len());
                RestoreOutcome::Failed
            }
        }
        Err(error) => {
            log::warn!("[display] screen off: restore verification query failed: {error}");
            RestoreOutcome::Failed
        }
    }
}

#[cfg(windows)]
fn target_names(paths: &[DISPLAYCONFIG_PATH_INFO]) -> Vec<(String, String)> {
    paths
        .iter()
        .map(|path| {
            let mut target = DISPLAYCONFIG_TARGET_DEVICE_NAME {
                header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                    r#type: DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
                    size: std::mem::size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32,
                    adapterId: path.targetInfo.adapterId,
                    id: path.targetInfo.id,
                },
                ..Default::default()
            };
            if unsafe { DisplayConfigGetDeviceInfo(&mut target.header as *mut _) } != 0 {
                return (String::new(), String::new());
            }
            (
                wide_name(&target.monitorDevicePath),
                wide_name(&target.monitorFriendlyDeviceName),
            )
        })
        .collect()
}

#[cfg(windows)]
fn wide_name(value: &[u16]) -> String {
    let end = value
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(value.len());
    String::from_utf16_lossy(&value[..end])
}

#[cfg(windows)]
fn apply_virtual_only() -> bool {
    let Ok(mut config) = (unsafe { query_config(QDC_ALL_PATHS) }) else {
        log::warn!("[display] screen off: all-path topology query failed");
        return false;
    };
    let names = target_names(&config.paths);
    let Some(virtual_index) = find_virtual_path_index(&names) else {
        log::warn!("[display] screen off: virtual display path not found");
        return false;
    };
    let mut flags: Vec<u32> = config.paths.iter().map(|path| path.flags).collect();
    if !set_only_path_active(&mut flags, virtual_index) {
        log::warn!("[display] screen off: virtual display path index was invalid");
        return false;
    }
    for (path, new_flags) in config.paths.iter_mut().zip(flags) {
        path.flags = new_flags;
    }
    let rc = unsafe {
        SetDisplayConfig(
            config.paths.len() as u32,
            config.paths.as_mut_ptr().cast(),
            config.modes.len() as u32,
            config.modes.as_mut_ptr().cast(),
            SDC_USE_SUPPLIED_DISPLAY_CONFIG | SDC_APPLY | SDC_ALLOW_CHANGES,
        )
    };
    if rc != 0 {
        log::warn!("[display] screen off: virtual-only topology failed with code {rc}");
        return false;
    }
    let verified = unsafe { query_config(QDC_ONLY_ACTIVE_PATHS) };
    match verified {
        Ok(active) => {
            let names = target_names(&active.paths);
            let only_virtual = active.paths.len() == 1
                && find_virtual_path_index(&names) == Some(0)
                && active.paths[0].flags & DISPLAYCONFIG_PATH_ACTIVE != 0;
            if !only_virtual {
                log::warn!("[display] screen off: virtual-only topology verification failed");
            }
            only_virtual
        }
        Err(error) => {
            log::warn!("[display] screen off: topology verification query failed: {error}");
            false
        }
    }
}

pub fn turn_off_display() -> HardwareResult<()> {
    if ACTIVE
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return Err(HardwareError::Display(
            "O desligamento do ecrã já está ativo".into(),
        ));
    }
    let _active_guard = ActiveGuard;
    #[cfg(windows)]
    let saved = unsafe { query_config(QDC_ONLY_ACTIVE_PATHS) }?;
    let request = acquire_power_request()?;
    #[cfg(windows)]
    save_state(&saved.paths, &saved.modes)?;
    #[cfg(windows)]
    let virtual_only = apply_virtual_only();
    #[cfg(not(windows))]
    let virtual_only = false;
    let external = if virtual_only {
        0
    } else {
        unsafe {
            SetDisplayConfig(
                0,
                std::ptr::null_mut(),
                0,
                std::ptr::null_mut(),
                SDC_TOPOLOGY_EXTERNAL | SDC_APPLY,
            )
        }
    };
    if !virtual_only && external != 0 {
        log::warn!("[display] screen off: external topology fallback failed with code {external}");
        drop(request);
        #[cfg(windows)]
        remove_state();
        return Err(HardwareError::Display("Não foi possível ativar o ecrã virtual. Instale o Virtual Display Driver (dispositivo Root\\MttVDD) e tente novamente.".into()));
    }
    log::info!("[display] screen off: virtual-only={virtual_only}, waiting for Escape");
    wait_for_escape();
    #[cfg(windows)]
    let restore = restore_saved_topology(&saved.paths, &saved.modes);
    #[cfg(not(windows))]
    let restore = RestoreOutcome::Failed;
    if !restore.succeeded() {
        drop(request);
        return Err(HardwareError::Display(
            "Falha ao restaurar a topologia do ecrã".into(),
        ));
    }
    #[cfg(windows)]
    remove_state();
    drop(request);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        decode_state, encode_state, escape_state_pressed, find_virtual_path_index,
        restore_hold_keys, restore_key_held_long_enough, set_only_path_active, topologies_match,
        RestoreOutcome, TopologyPath, DISPLAYCONFIG_PATH_ACTIVE,
    };
    use std::time::Duration;

    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default, PartialEq)]
    struct TestPath {
        id: u32,
        flags: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default, PartialEq)]
    struct TestMode {
        width: u32,
        height: u32,
        refresh: u32,
    }

    #[test]
    fn hold_threshold_is_five_seconds() {
        assert!(!restore_key_held_long_enough(Duration::from_millis(4999)));
        assert!(restore_key_held_long_enough(Duration::from_secs(5)));
    }

    #[test]
    fn restore_keys_are_selected_from_toggle_bindings() {
        let mut map = crate::hw::hotkeys::HotkeyMap::default();
        map.ai_key.enabled = true;
        map.ai_key.hold_action = Some(crate::hw::hotkeys::HotkeyAction::ToggleScreenOff);
        map.copilot_key.enabled = true;
        map.copilot_key.label = Some("Copilot".into());
        map.copilot_key.hold_action = Some(crate::hw::hotkeys::HotkeyAction::ToggleScreenOff);
        assert_eq!(
            restore_hold_keys(&map),
            vec![
                (0xB6, "Xiaomi AI Key (Fn+F7)".into()),
                (0xC3, "Copilot".into())
            ]
        );
    }

    #[test]
    fn escape_state_detects_high_bit_only() {
        assert!(escape_state_pressed(0x8000_u16 as i16));
    }

    #[test]
    fn escape_state_detects_low_bit_only() {
        assert!(escape_state_pressed(0x0001));
    }

    #[test]
    fn escape_state_detects_both_bits() {
        assert!(escape_state_pressed(0x8001_u16 as i16));
    }

    #[test]
    fn escape_state_rejects_neither_bit() {
        assert!(!escape_state_pressed(0));
    }

    #[test]
    fn saved_topology_comparison_checks_paths_ids_and_dimensions() {
        let saved = [
            TopologyPath {
                source_id: 0,
                target_id: 2,
                width: 1920,
                height: 1080,
            },
            TopologyPath {
                source_id: 1,
                target_id: 4,
                width: 2560,
                height: 1440,
            },
        ];
        assert!(topologies_match(&saved, &saved));
        assert!(!topologies_match(&saved, &saved[..1]));
        let changed_target = [
            saved[0],
            TopologyPath {
                target_id: 5,
                ..saved[1]
            },
        ];
        assert!(!topologies_match(&saved, &changed_target));
        let changed_dimensions = [
            saved[0],
            TopologyPath {
                width: 1920,
                height: 1080,
                ..saved[1]
            },
        ];
        assert!(!topologies_match(&saved, &changed_dimensions));
    }

    #[test]
    fn fallback_and_already_saved_count_as_successful_restore_outcomes() {
        assert!(RestoreOutcome::AlreadySaved.succeeded());
        assert!(RestoreOutcome::FallbackInternal.succeeded());
        assert!(!RestoreOutcome::Failed.succeeded());
    }

    #[test]
    fn state_serialization_round_trip() {
        let paths = [TestPath { id: 7, flags: 3 }, TestPath { id: 9, flags: 1 }];
        let modes = [TestMode {
            width: 1920,
            height: 1080,
            refresh: 60,
        }];
        let encoded = encode_state(&paths, &modes).unwrap();
        let (decoded_paths, decoded_modes) = decode_state::<TestPath, TestMode>(&encoded).unwrap();
        assert_eq!(decoded_paths, paths);
        assert_eq!(decoded_modes, modes);
    }

    #[test]
    fn state_serialization_rejects_truncated_file() {
        let encoded =
            encode_state(&[TestPath { id: 7, flags: 3 }], &[TestMode::default()]).unwrap();
        assert!(decode_state::<TestPath, TestMode>(&encoded[..encoded.len() - 1]).is_none());
    }

    #[test]
    fn finds_virtual_target_by_device_path_or_friendly_name() {
        let names = vec![
            (r"\\?\DISPLAY#ABC".into(), "External monitor".into()),
            (r"\\?\display#mtt1337#123".into(), "Monitor".into()),
            (String::new(), "Virtual Display".into()),
        ];
        assert_eq!(find_virtual_path_index(&names), Some(1));
        assert_eq!(find_virtual_path_index(&names[2..]), Some(0));
        assert_eq!(find_virtual_path_index(&names[..1]), None);
    }

    #[test]
    fn activates_only_the_selected_path_without_changing_other_bits() {
        let mut flags = [
            0x10 | DISPLAYCONFIG_PATH_ACTIVE,
            0x20,
            0x40 | DISPLAYCONFIG_PATH_ACTIVE,
        ];
        assert!(set_only_path_active(&mut flags, 1));
        assert_eq!(flags, [0x10, 0x21, 0x40]);
        assert!(!set_only_path_active(&mut flags, 3));
    }
}
