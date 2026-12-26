//! Virtual-display screen-off workaround for Windows Modern Standby.

use crate::hw::errors::{HardwareError, HardwareResult};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Duration;

static ACTIVE: AtomicBool = AtomicBool::new(false);
static HOOK_THREAD_ID: AtomicU32 = AtomicU32::new(0);
static ESC_SEEN: AtomicBool = AtomicBool::new(false);

const SDC_APPLY: u32 = 0x80;
const SDC_TOPOLOGY_INTERNAL: u32 = 0x01;
const SDC_TOPOLOGY_EXTERNAL: u32 = 0x08;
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
    let request = acquire_power_request()?;
    let external = unsafe {
        SetDisplayConfig(
            0,
            std::ptr::null_mut(),
            0,
            std::ptr::null_mut(),
            SDC_TOPOLOGY_EXTERNAL | SDC_APPLY,
        )
    };
    if external != 0 {
        log::warn!("[display] screen off: external topology failed with code {external}");
        drop(request);
        return Err(HardwareError::Display("Não foi possível ativar o ecrã virtual. Instale o Virtual Display Driver (dispositivo Root\\MttVDD) e tente novamente.".into()));
    }
    log::info!("[display] screen off: external-only topology applied, waiting for Escape");
    wait_for_escape();
    let internal = unsafe {
        SetDisplayConfig(
            0,
            std::ptr::null_mut(),
            0,
            std::ptr::null_mut(),
            SDC_TOPOLOGY_INTERNAL | SDC_APPLY,
        )
    };
    if internal != 0 {
        log::warn!("[display] screen off: restoring internal topology failed with code {internal}");
        drop(request);
        return Err(HardwareError::Display(format!(
            "Falha ao restaurar o ecrã interno (código {internal})"
        )));
    }
    log::info!("[display] screen off: internal topology restored");
    drop(request);
    Ok(())
}
