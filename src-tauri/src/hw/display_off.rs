//! Virtual-display screen-off workaround for Windows Modern Standby.

use crate::hw::errors::{HardwareError, HardwareResult};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Duration;

static ACTIVE: AtomicBool = AtomicBool::new(false);
static HOOK_THREAD_ID: AtomicU32 = AtomicU32::new(0);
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
const WM_KEYDOWN: u32 = 0x0100;
const WM_SYSKEYDOWN: u32 = 0x0104;
const WM_QUIT: u32 = 0x0012;
const WH_KEYBOARD_LL: i32 = 13;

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
    fn GetMessageW(message: *mut Message, hwnd: *mut std::ffi::c_void, min: u32, max: u32) -> i32;
    fn PeekMessageW(
        message: *mut Message,
        hwnd: *mut std::ffi::c_void,
        min: u32,
        max: u32,
        remove: u32,
    ) -> i32;
    fn PostThreadMessageW(thread_id: u32, message: u32, w_param: usize, l_param: isize) -> i32;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn PowerCreateRequest(context: *const ReasonContext) -> *mut std::ffi::c_void;
    fn PowerSetRequest(handle: *mut std::ffi::c_void, request_type: i32) -> i32;
    fn PowerClearRequest(handle: *mut std::ffi::c_void, request_type: i32) -> i32;
    fn CloseHandle(handle: *mut std::ffi::c_void) -> i32;
    fn SetThreadExecutionState(flags: u32) -> u32;
    fn GetCurrentThreadId() -> u32;
}

unsafe extern "system" fn keyboard_hook(code: i32, w_param: usize, l_param: isize) -> isize {
    if code >= 0 && (w_param as u32 == WM_KEYDOWN || w_param as u32 == WM_SYSKEYDOWN) {
        let data = unsafe { &*(l_param as *const KeyboardHookData) };
        if data.vk_code == VK_ESCAPE {
            ESC_SEEN.store(true, Ordering::Release);
            let tid = HOOK_THREAD_ID.load(Ordering::Acquire);
            if tid != 0 {
                unsafe { PostThreadMessageW(tid, WM_QUIT, 0, 0) };
            }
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
    let (ready_tx, ready_rx) = std::sync::mpsc::channel();
    let thread = std::thread::spawn(move || {
        let tid = unsafe { GetCurrentThreadId() };
        HOOK_THREAD_ID.store(tid, Ordering::Release);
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
        let hook = unsafe {
            SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_hook), std::ptr::null_mut(), 0)
        };
        let _ = ready_tx.send(!hook.is_null());
        if !hook.is_null() {
            let mut message = Message {
                hwnd: std::ptr::null_mut(),
                message: 0,
                w_param: 0,
                l_param: 0,
                time: 0,
                point_x: 0,
                point_y: 0,
            };
            while unsafe { GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) } > 0 {}
            unsafe { UnhookWindowsHookEx(hook) };
        }
        HOOK_THREAD_ID.store(0, Ordering::Release);
    });
    let hooked = ready_rx.recv().unwrap_or(false);
    if !hooked {
        log::warn!("[display] screen off: keyboard hook unavailable, polling Escape every 25 ms");
        while unsafe { GetAsyncKeyState(VK_ESCAPE as i32) } & i16::MIN == 0 {
            std::thread::sleep(Duration::from_millis(25));
        }
    } else {
        let _ = thread.join();
        log::info!("[display] screen off: Escape captured and swallowed by keyboard hook");
        return;
    }
    let _ = thread.join();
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
        return Err(HardwareError::Display("Não foi possível ativar o ecrã virtual. Instale o Virtual Display Driver (dispositivo Root\\MttVDD) e tente novamente.".into()));
    }
    log::info!("[display] screen off: virtual-only={virtual_only}, waiting for Escape");
    wait_for_escape();
    #[cfg(windows)]
    let restore = unsafe {
        SetDisplayConfig(
            saved.paths.len() as u32,
            saved.paths.as_ptr().cast_mut().cast(),
            saved.modes.len() as u32,
            saved.modes.as_ptr().cast_mut().cast(),
            SDC_USE_SUPPLIED_DISPLAY_CONFIG | SDC_APPLY | SDC_ALLOW_CHANGES,
        )
    };
    #[cfg(not(windows))]
    let restore = 1;
    log::info!("[display] screen off: saved topology restore returned {restore}");
    let internal = if restore == 0 {
        0
    } else {
        unsafe {
            SetDisplayConfig(
                0,
                std::ptr::null_mut(),
                0,
                std::ptr::null_mut(),
                SDC_TOPOLOGY_INTERNAL | SDC_APPLY,
            )
        }
    };
    log::info!("[display] screen off: internal topology fallback returned {internal}");
    if internal != 0 {
        drop(request);
        return Err(HardwareError::Display(format!(
            "Falha ao restaurar a topologia (código {internal})"
        )));
    }
    drop(request);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{find_virtual_path_index, set_only_path_active, DISPLAYCONFIG_PATH_ACTIVE};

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
