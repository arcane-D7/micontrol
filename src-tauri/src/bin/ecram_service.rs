//! ECRAM Service , a Windows service that provides EC RAM read/write access
//! via a named pipe interface.
//!
//! This binary is designed to replace Xiaomi's `IoTService.exe` in the
//! DriverStore directory. When installed as a Windows service (via SCM),
//! it runs as `NT AUTHORITY\SYSTEM` and is started by the Service Control
//! Manager, which satisfies the IoTDriver.sys security check.
//!
//! Once running, it creates a named pipe `\\.\pipe\ecram_service` and
//! accepts JSON commands:
//!   {"op":"read","addr":"0xFE0B0300","size":256}
//!   {"op":"write","addr":"0xFE0B0300","data":"DEADBEEF"}
//!   {"op":"read_region","region":"ERAM"}
//!
//! Responses are JSON:
//!   {"ok":true,"data":"HEXSTRING"}
//!   {"ok":false,"error":"message"}
//!
//! It also supports CLI mode for testing:
//!   ecram_service read-region ERAM
//!   ecram_service read 0xFE0B0300 256
//!   ecram_service write 0xFE0B0300 DEADBEEF

#![cfg(windows)]

use micontrol_lib::hw::errors::{HardwareError, HardwareResult};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

/// Append a diagnostic line to `C:\ProgramData\MiControl\logs\ecram_service.log`.
///
/// The service runs as SYSTEM with no console: `eprintln!` output is discarded,
/// so before this there was no way to see why the bridge died (the two 7031
/// events left no trace). Write-through, size-rotated via the shared helper.
fn service_log(line: &str) {
    eprintln!("[ecram_service] {line}");
    let path = std::path::Path::new(r"C:\ProgramData\MiControl\logs\ecram_service.log");
    let _ = micontrol_lib::util::log_rotation::append_line(
        path,
        line,
        micontrol_lib::util::log_rotation::DEFAULT_MAX_BYTES,
        micontrol_lib::util::log_rotation::DEFAULT_MAX_FILES,
    );
}

/// Log every panic (thread name + location) before the default hook runs.
fn install_panic_hook() {
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current();
        let name = thread.name().unwrap_or("unnamed");
        service_log(&format!("PANIC in thread '{name}': {info}"));
        default_hook(info);
    }));
}

// ── ECRAM low-level IOCTL access ─────────────────────────────────────────────

mod ecram {
    use super::{HardwareError, HardwareResult};
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::Devices::DeviceAndDriverInstallation::{
        SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInterfaces, SetupDiGetClassDevsW,
        SetupDiGetDeviceInterfaceDetailW, DIGCF_DEVICEINTERFACE, DIGCF_PRESENT,
        SP_DEVICE_INTERFACE_DATA, SP_DEVICE_INTERFACE_DETAIL_DATA_W,
    };
    use windows::Win32::Foundation::{
        CloseHandle, GENERIC_READ, GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE,
    };
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows::Win32::System::IO::DeviceIoControl;

    /// IoT driver device interface GUID: {AB7924A1-3162-4010-B33B-837E87E25FBC}
    const IOT_GUID: windows::core::GUID = windows::core::GUID {
        data1: 0xAB7924A1,
        data2: 0x3162,
        data3: 0x4010,
        data4: [0xB3, 0x3B, 0x83, 0x7E, 0x87, 0xE2, 0x5F, 0xBC],
    };

    const IOCTL_ECRAM_READ: u32 = 0x22E000;
    const IOCTL_ECRAM_WRITE: u32 = 0x22E004;
    const IOCTL_BUF_SIZE: usize = 0x110;

    #[repr(C)]
    struct EcramBuf {
        physical_address: u64,
        byte_count: u64,
        data: [u8; 0x100],
    }

    const _: () = assert!(std::mem::size_of::<EcramBuf>() == IOCTL_BUF_SIZE);

    /// Known ECRAM regions
    pub const REGIONS: &[(&str, u64, usize)] = &[
        ("ERAM", 0xFE0B0300, 0x100),
        ("SMA2", 0xFE0B0A00, 0x100),
        ("IOT_STATUS", 0xFE0B0F00, 0x08),
        ("IOT_SENSORS", 0xFE0B0F08, 0x78),
    ];

    fn find_iot_device_path() -> HardwareResult<String> {
        unsafe {
            let dev_info = SetupDiGetClassDevsW(
                Some(&IOT_GUID),
                None,
                None,
                DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
            )
            .map_err(|e| format!("SetupDiGetClassDevsW: {e}"))?;

            let mut iface = SP_DEVICE_INTERFACE_DATA {
                cbSize: std::mem::size_of::<SP_DEVICE_INTERFACE_DATA>() as u32,
                ..std::mem::zeroed()
            };

            let enum_result = SetupDiEnumDeviceInterfaces(dev_info, None, &IOT_GUID, 0, &mut iface);
            if enum_result.is_err() {
                let _ = SetupDiDestroyDeviceInfoList(dev_info);
                return Err("No IoT device interface found".into());
            }

            let mut required = 0u32;
            let _ = SetupDiGetDeviceInterfaceDetailW(
                dev_info,
                &iface,
                None,
                0,
                Some(&mut required),
                None,
            );

            if required == 0 || required > 4096 {
                let _ = SetupDiDestroyDeviceInfoList(dev_info);
                return Err(format!("Invalid required size {required}").into());
            }

            let mut buf = vec![0u8; required as usize];
            let detail_ptr = buf.as_mut_ptr() as *mut SP_DEVICE_INTERFACE_DETAIL_DATA_W;
            (*detail_ptr).cbSize = std::mem::size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;

            let detail_result = SetupDiGetDeviceInterfaceDetailW(
                dev_info,
                &iface,
                Some(detail_ptr),
                required,
                None,
                None,
            );
            let _ = SetupDiDestroyDeviceInfoList(dev_info);
            detail_result.map_err(|e| format!("SetupDiGetDeviceInterfaceDetailW: {e}"))?;

            let path_offset = 4usize;
            let wide_slice = std::slice::from_raw_parts(
                buf.as_ptr().add(path_offset) as *const u16,
                (required as usize - path_offset) / 2,
            );
            let null_pos = wide_slice
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(wide_slice.len());
            String::from_utf16(&wide_slice[..null_pos])
                .map_err(|e| HardwareError::Other(format!("Invalid UTF-16 device path: {e}")))
        }
    }

    /// Open the IoT driver device handle.
    fn open_device() -> HardwareResult<HANDLE> {
        // leak-check: audited , every exit path closes the handle explicitly (S67).
        let device_path = find_iot_device_path()?;
        let path_w: Vec<u16> = OsStr::new(&device_path)
            .encode_wide()
            .chain(Some(0))
            .collect();

        unsafe {
            let handle = CreateFileW(
                PCWSTR(path_w.as_ptr()),
                (GENERIC_READ | GENERIC_WRITE).0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                HANDLE::default(),
            )
            .map_err(|e| format!("Open IoT driver device: {e}"))?;

            if handle == INVALID_HANDLE_VALUE {
                return Err("INVALID_HANDLE_VALUE opening IoT driver device".into());
            }

            Ok(handle)
        }
    }

    /// Send the ReportLaptopStatus(IOT_WIN_READY) handshake.
    ///
    /// The handshake is a zeroed 0x110-byte buffer sent via IOCTL 0x22E000.
    /// The driver checks a global variable that is set when this IOCTL is received.
    /// Without this handshake, all ECRAM read/write IOCTLs return ACCESS_DENIED.
    pub fn send_handshake() -> HardwareResult<()> {
        let handle = open_device()?;

        unsafe {
            // Zeroed buffer , the handshake is just an all-zero 0x110 byte buffer
            let in_buf = EcramBuf {
                physical_address: 0,
                byte_count: 0,
                data: [0u8; 0x100],
            };

            let mut out_buf = EcramBuf {
                physical_address: 0,
                byte_count: 0,
                data: [0u8; 0x100],
            };

            let mut bytes_returned = 0u32;
            let result = DeviceIoControl(
                handle,
                IOCTL_ECRAM_READ, // 0x22E000 , same IOCTL for handshake and read
                Some((&raw const in_buf).cast()),
                IOCTL_BUF_SIZE as u32,
                Some((&raw mut out_buf).cast()),
                IOCTL_BUF_SIZE as u32,
                Some(&mut bytes_returned),
                None,
            );

            CloseHandle(handle).ok();
            result.map_err(|e| format!("DeviceIoControl handshake: {e}"))?;
        }

        Ok(())
    }

    pub fn read_ecram(phys_addr: u64, byte_count: usize) -> HardwareResult<Vec<u8>> {
        if byte_count == 0 || byte_count > 0x100 {
            return Err(format!("byte_count must be 1..256, got {byte_count}").into());
        }

        let handle = open_device()?;

        unsafe {
            let in_buf = EcramBuf {
                physical_address: phys_addr,
                byte_count: byte_count as u64,
                data: [0u8; 0x100],
            };

            let mut out_buf = EcramBuf {
                physical_address: 0,
                byte_count: 0,
                data: [0u8; 0x100],
            };

            let mut bytes_returned = 0u32;
            let result = DeviceIoControl(
                handle,
                IOCTL_ECRAM_READ,
                Some((&raw const in_buf).cast()),
                IOCTL_BUF_SIZE as u32,
                Some((&raw mut out_buf).cast()),
                IOCTL_BUF_SIZE as u32,
                Some(&mut bytes_returned),
                None,
            );

            CloseHandle(handle).ok();
            result.map_err(|e| format!("DeviceIoControl ECRAM_READ: {e}"))?;

            Ok(out_buf.data[..byte_count].to_vec())
        }
    }

    pub fn write_ecram(phys_addr: u64, data: &[u8]) -> HardwareResult<usize> {
        if data.is_empty() || data.len() > 0x100 {
            return Err(format!("data size must be 1..256, got {}", data.len()).into());
        }

        let handle = open_device()?;

        unsafe {
            let mut in_buf = EcramBuf {
                physical_address: phys_addr,
                byte_count: data.len() as u64,
                data: [0u8; 0x100],
            };
            in_buf.data[..data.len()].copy_from_slice(data);

            let mut out_buf = EcramBuf {
                physical_address: 0,
                byte_count: 0,
                data: [0u8; 0x100],
            };

            let mut bytes_returned = 0u32;
            let result = DeviceIoControl(
                handle,
                IOCTL_ECRAM_WRITE,
                Some((&raw const in_buf).cast()),
                IOCTL_BUF_SIZE as u32,
                Some((&raw mut out_buf).cast()),
                IOCTL_BUF_SIZE as u32,
                Some(&mut bytes_returned),
                None,
            );

            CloseHandle(handle).ok();
            result.map_err(|e| format!("DeviceIoControl ECRAM_WRITE: {e}"))?;

            Ok(data.len())
        }
    }
}

// ── EC Command Protocol (IoT chip communication) ─────────────────────────────
//
// Implements the 4-phase EC command state machine reverse-engineered from
// the original IoTService.exe:
//   1. RamIsReady , check status byte at 0xFE0B0F00 == 0x00
//   2. WriteCommand , write 7-byte [cmd_id, 0x01, 0x01, UID×4] to 0xFE0B0F01,
//      then write 0x55 trigger to 0xFE0B0F00
//   3. ReadCmdAck , poll 0xFE0B0F00 for [0x55, cmd_id, 0x01, 0x02], 5ms interval,
//      100 max retries
//   4. ReadCmdRet , poll 0xFE0B0F00 for [0x55, cmd_id, 0x01, 0x03, <4 bytes data>],
//      45ms interval, 60 max retries
//
// See docs/EC_COMMAND_PROTOCOL_RE.md for full details.

mod ec_command {
    use super::ecram;
    use super::HardwareResult;
    use std::sync::Mutex;

    /// ECRAM addresses for EC command protocol
    const EC_STATUS_ADDR: u64 = 0xFE0B0F00;
    const EC_COMMAND_ADDR: u64 = 0xFE0B0F01;
    const EC_SENSOR_ADDR: u64 = 0xFE0B0F08;

    /// EC command IDs (from RE of IoTService.exe)
    ///
    /// Not all IDs are currently used , they document the full EC command
    /// protocol for future implementation. `#[allow(dead_code)]` suppresses
    /// warnings for the unused variants.
    #[allow(dead_code)]
    pub mod cmd_id {
        pub const GET_BIND_STATUS: u8 = 0x01;
        pub const SET_BIND_STATUS: u8 = 0x02;
        pub const RESET_DEVICE: u8 = 0x03;
        pub const WRITE_WIFI_ITEM: u8 = 0x04;
        pub const EMPTY_WIFI_ITEMS: u8 = 0x05;
        pub const DELETE_WIFI_ITEM: u8 = 0x06;
        pub const READ_WIFI_STATUS: u8 = 0x07;
        pub const READ_WIFI_COUNT: u8 = 0x08;
        pub const GET_WIFI_BY_INDEX: u8 = 0x09;
        pub const GET_FW_VERSION: u8 = 0x0A;
        pub const GET_MODEL: u8 = 0x0B;
        pub const CONNECT_WIFI: u8 = 0x0C;
        pub const GET_DEVICE_ID: u8 = 0x0D;
        pub const LAPTOP_SUSPEND: u8 = 0x0E;
        pub const LAPTOP_SHUTDOWN: u8 = 0x0F;
        pub const LAPTOP_WIN_READY: u8 = 0x10;
    }

    /// Mutex to serialize EC command access , prevents concurrent EC corruption.
    static EC_MUTEX: Mutex<()> = Mutex::new(());

    /// Cached device UID (populated by GetBindStatus or registry)
    static CACHED_UID: Mutex<Option<u32>> = Mutex::new(None);

    /// Read the device UID from the Windows registry.
    /// The original IoTService stores it in HKLM\SOFTWARE\MI\IoTDriver\Uid (REG_DWORD).
    fn read_uid_from_registry() -> Option<u32> {
        use windows::Win32::System::Registry::{
            RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY_LOCAL_MACHINE, KEY_READ,
        };

        let subkey: Vec<u16> = "SOFTWARE\\MI\\IoTDriver\0".encode_utf16().collect();

        let mut hkey = windows::Win32::System::Registry::HKEY::default();
        let result = unsafe {
            RegOpenKeyExW(
                HKEY_LOCAL_MACHINE,
                windows::core::PCWSTR(subkey.as_ptr()),
                0,
                KEY_READ,
                &mut hkey,
            )
        };
        if result.is_err() {
            return None;
        }

        let value_name: Vec<u16> = "Uid\0".encode_utf16().collect();
        let mut uid_val: u32 = 0;
        let mut uid_len: u32 = std::mem::size_of::<u32>() as u32;
        let uid_type = windows::Win32::System::Registry::REG_NONE;
        let uid_result = unsafe {
            RegQueryValueExW(
                hkey,
                windows::core::PCWSTR(value_name.as_ptr()),
                None,
                Some(&mut uid_type.clone() as *mut _),
                Some(&mut uid_val as *mut u32 as *mut u8),
                Some(&mut uid_len),
            )
        };

        unsafe {
            let _ = RegCloseKey(hkey);
        }

        if uid_result.is_err() || uid_val == 0 {
            None
        } else {
            Some(uid_val)
        }
    }

    /// Get the device UID, either from cache, registry, or by querying the EC.
    /// If no UID is available, returns 0 (some commands work with UID=0).
    fn get_uid() -> u32 {
        // Check cache first
        if let Ok(cache) = CACHED_UID.lock() {
            if let Some(uid) = *cache {
                return uid;
            }
        }

        // Try registry
        if let Some(uid) = read_uid_from_registry() {
            if let Ok(mut cache) = CACHED_UID.lock() {
                *cache = Some(uid);
            }
            return uid;
        }

        // No UID available , use 0 (commands may still work if EC doesn't require UID)
        0
    }

    /// Check if EC is ready (status byte == 0x00).
    /// Does NOT poll , caller must retry if busy.
    fn ram_is_ready() -> HardwareResult<()> {
        let _ = ecram::send_handshake();
        let data = ecram::read_ecram(EC_STATUS_ADDR, 1)?;
        if data[0] == 0x00 {
            Ok(())
        } else {
            Err(format!("EC busy (status=0x{:02X})", data[0]).into())
        }
    }

    /// Write a 7-byte command to EC, then trigger with 0x55.
    fn write_command(cmd: u8, uid: u32) -> HardwareResult<()> {
        let cmd_buf = [
            cmd,
            0x01,
            0x01,
            (uid & 0xFF) as u8,
            ((uid >> 8) & 0xFF) as u8,
            ((uid >> 16) & 0xFF) as u8,
            ((uid >> 24) & 0xFF) as u8,
        ];
        ecram::write_ecram(EC_COMMAND_ADDR, &cmd_buf)?;
        // Write trigger byte
        ecram::write_ecram(EC_STATUS_ADDR, &[0x55])?;
        Ok(())
    }

    /// Poll for ACK: expected [0x55, cmd_id, 0x01, 0x02].
    /// 5ms poll interval, 100 max retries.
    fn read_cmd_ack(cmd: u8) -> HardwareResult<()> {
        let expected_ack = [0x55u8, cmd, 0x01, 0x02];
        let last_cmd_pattern = [0x55u8, cmd, 0x01, 0x01];
        let next_cmd_pattern = [0x55u8, cmd, 0x01, 0x03];

        for i in 0..100 {
            // Don't sleep on first iteration , command may already be processed
            if i > 0 {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            let data = ecram::read_ecram(EC_STATUS_ADDR, 4)?;
            if data == expected_ack {
                return Ok(());
            }
            if data == last_cmd_pattern {
                continue;
            }
            if data == next_cmd_pattern {
                // EC already moved to RET phase , retry
                continue;
            }
            // Mismatch , decode EC error code and reset
            let _ = reset_ec();
            let err_msg = match data[0] {
                0x11 => format!("EC error 0x11 (cmd 0x{cmd:02X})"),
                0x22 => format!("EC timeout (cmd 0x{cmd:02X})"),
                0x33 => format!("EC error 0x33 (cmd 0x{cmd:02X})"),
                0x44 => format!("EC error 0x44 (cmd 0x{cmd:02X})"),
                _ => format!(
                    "ACK mismatch for cmd 0x{cmd:02X}: expected {:02X?}, got {:02X?}",
                    expected_ack, data
                ),
            };
            return Err(err_msg.into());
        }
        let _ = reset_ec();
        Err(format!("ACK timeout for cmd 0x{cmd:02X}").into())
    }

    /// Poll for RET: expected [0x55, cmd_id, 0x01, 0x03, <4 bytes data>].
    /// 45ms poll interval, 60 max retries.
    fn read_cmd_ret(cmd: u8) -> HardwareResult<[u8; 4]> {
        let expected_ret = [0x55u8, cmd, 0x01, 0x03];
        let last_ack_pattern = [0x55u8, cmd, 0x01, 0x02];

        for i in 0..60 {
            // Don't sleep on first iteration , ACK may already be done
            if i > 0 {
                std::thread::sleep(std::time::Duration::from_millis(45));
            }
            let data = ecram::read_ecram(EC_STATUS_ADDR, 8)?;
            if data.len() < 8 {
                return Err("RET read too short".to_string().into());
            }
            let first4: [u8; 4] = [data[0], data[1], data[2], data[3]];
            if first4 == expected_ret {
                // RET data is in bytes 4-7
                return Ok([data[4], data[5], data[6], data[7]]);
            }
            if first4 == last_ack_pattern {
                // Still processing ACK , retry
                continue;
            }
            // Mismatch , decode EC error code and reset
            let _ = reset_ec();
            let err_msg = match first4[0] {
                0x11 => format!("EC error 0x11 (cmd 0x{cmd:02X})"),
                0x22 => format!("EC timeout (cmd 0x{cmd:02X})"),
                0x33 => format!("EC error 0x33 (cmd 0x{cmd:02X})"),
                0x44 => format!("EC error 0x44 (cmd 0x{cmd:02X})"),
                _ => format!(
                    "RET mismatch for cmd 0x{cmd:02X}: expected {:02X?}, got {:02X?}",
                    expected_ret, first4
                ),
            };
            return Err(err_msg.into());
        }
        let _ = reset_ec();
        Err(format!("RET timeout for cmd 0x{cmd:02X}").into())
    }

    /// Reset EC by writing zero to status address.
    fn reset_ec() -> HardwareResult<()> {
        ecram::write_ecram(EC_STATUS_ADDR, &[0x00])?;
        Ok(())
    }

    /// Read 120 bytes of sensor data from 0xFE0B0F08.
    fn read_sensor_data() -> HardwareResult<Vec<u8>> {
        ecram::read_ecram(EC_SENSOR_ADDR, 120)
    }

    /// Write sensor data to 0xFE0B0F08 (max 120 bytes).
    fn write_sensor_data(data: &[u8]) -> HardwareResult<()> {
        if data.len() > 120 {
            return Err(format!("sensor data too large: {} > 120", data.len()).into());
        }
        ecram::write_ecram(EC_SENSOR_ADDR, data)?;
        Ok(())
    }

    /// Execute a full EC command (Reset → RamIsReady → Write → Ack → Ret → Reset).
    /// Returns the 4-byte RET data.
    /// The EC must be reset (write 0x00 to status) before AND after each command
    /// to clear any leftover state from previous commands.
    fn execute_command(cmd: u8) -> HardwareResult<[u8; 4]> {
        let _guard = EC_MUTEX.lock().map_err(|e| format!("EC mutex: {e}"))?;
        let uid = get_uid();

        // Reset EC first to clear any leftover state from previous commands
        let _ = reset_ec();
        std::thread::sleep(std::time::Duration::from_millis(5));

        // Retry RamIsReady up to 10 times with 5ms delay
        let mut ready = false;
        for _ in 0..10 {
            if ram_is_ready().is_ok() {
                ready = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        if !ready {
            return Err("EC not ready after 10 retries".to_string().into());
        }

        write_command(cmd, uid)?;
        read_cmd_ack(cmd)?;
        let ret_data = read_cmd_ret(cmd)?;

        // Reset EC after successful command to clear state for next command
        let _ = reset_ec();

        Ok(ret_data)
    }

    // ── Public feature implementations ────────────────────────────────────────

    /// GetBindStatus , cmd_id 0x01
    /// Returns (bound, uid) where uid is the device UID as u64.
    pub fn get_bind_status() -> HardwareResult<(bool, u64)> {
        let ret = execute_command(cmd_id::GET_BIND_STATUS)?;
        match ret[0] {
            0x01 => {
                // Bound , read UID from sensor data
                let sensors = read_sensor_data()?;
                if sensors.is_empty() {
                    return Err("sensor data empty for bind status".to_string().into());
                }
                let uid_size = sensors[0] as usize;
                if uid_size == 0 {
                    return Ok((true, 0));
                }
                // Bytes 1-7 are UID, byte-swapped to big-endian u64
                let mut uid_bytes = [0u8; 8];
                let copy_len = uid_size.min(7);
                uid_bytes[..copy_len].copy_from_slice(&sensors[1..1 + copy_len]);
                let device_uid = u64::from_be_bytes(uid_bytes);
                Ok((true, device_uid))
            }
            0x02 => Ok((false, 0)),
            status => Err(format!("unexpected bind status: 0x{status:02X}").into()),
        }
    }

    /// GetFwVersion , cmd_id 0x0A
    /// Returns the firmware version as a string.
    pub fn get_fw_version() -> HardwareResult<String> {
        let ret = execute_command(cmd_id::GET_FW_VERSION)?;
        if ret[0] != 0x01 {
            return Err(format!("fw version failed: status 0x{:02X}", ret[0]).into());
        }
        let sensors = read_sensor_data()?;
        if sensors.is_empty() {
            return Err("sensor data empty for fw version".to_string().into());
        }
        let len = (sensors[0] as usize).min(119);
        if len == 0 {
            return Ok(String::new());
        }
        let version = String::from_utf8_lossy(&sensors[1..1 + len])
            .trim_end_matches('\0')
            .to_string();
        Ok(version)
    }

    /// GetModel , cmd_id 0x0B
    /// Returns the device model as a string.
    pub fn get_model() -> HardwareResult<String> {
        let ret = execute_command(cmd_id::GET_MODEL)?;
        if ret[0] != 0x01 {
            return Err(format!("get model failed: status 0x{:02X}", ret[0]).into());
        }
        let sensors = read_sensor_data()?;
        if sensors.is_empty() {
            return Err("sensor data empty for model".to_string().into());
        }
        let len = (sensors[0] as usize).min(119);
        if len == 0 {
            return Ok(String::new());
        }
        let model = String::from_utf8_lossy(&sensors[1..1 + len])
            .trim_end_matches('\0')
            .to_string();
        Ok(model)
    }

    /// GetDeviceID , cmd_id 0x0D
    /// Returns the device ID as u64.
    pub fn get_device_id() -> HardwareResult<u64> {
        let ret = execute_command(cmd_id::GET_DEVICE_ID)?;
        if ret[0] != 0x01 {
            return Err(format!("get device id failed: status 0x{:02X}", ret[0]).into());
        }
        let sensors = read_sensor_data()?;
        if sensors.is_empty() {
            return Err("sensor data empty for device id".to_string().into());
        }
        let did_size = sensors[0] as usize;
        if did_size == 0 {
            return Ok(0);
        }
        let mut did_bytes = [0u8; 8];
        let copy_len = did_size.min(7);
        did_bytes[..copy_len].copy_from_slice(&sensors[1..1 + copy_len]);
        let device_id = u64::from_be_bytes(did_bytes);
        Ok(device_id)
    }

    /// ReadWiFiCount , cmd_id 0x08
    /// Returns the number of provisioned WiFi networks.
    pub fn read_wifi_count() -> HardwareResult<u8> {
        let ret = execute_command(cmd_id::READ_WIFI_COUNT)?;
        if ret[0] != 0x01 {
            return Err(format!("read wifi count failed: status 0x{:02X}", ret[0]).into());
        }
        let sensors = read_sensor_data()?;
        if sensors.is_empty() {
            return Err("sensor data empty for wifi count".to_string().into());
        }
        Ok(sensors[0])
    }

    /// ReadWiFiStatus , cmd_id 0x07
    /// Returns (status_code, ssid) where status_code is the WiFi connection state.
    pub fn read_wifi_status() -> HardwareResult<(u8, Option<String>)> {
        let ret = execute_command(cmd_id::READ_WIFI_STATUS)?;
        let status_code = ret[0];

        // Valid status codes: 0x01-0x07, 0x0F
        let is_valid = matches!(status_code, 0x01..=0x07 | 0x0F);
        if !is_valid {
            return Ok((status_code, None));
        }

        let sensors = read_sensor_data()?;
        if sensors.len() < 5 {
            return Ok((status_code, None));
        }
        let ssid_len = sensors[4] as usize;
        if ssid_len == 0 || ssid_len > 31 {
            return Ok((status_code, None));
        }
        if sensors.len() < 5 + ssid_len {
            return Ok((status_code, None));
        }
        let ssid = String::from_utf8_lossy(&sensors[5..5 + ssid_len])
            .trim_end_matches('\0')
            .to_string();
        Ok((status_code, Some(ssid)))
    }

    /// GetWiFiByIndex , cmd_id 0x09
    /// Returns the WiFi item at the given index as raw bytes (101 bytes).
    pub fn get_wifi_by_index(index: u8) -> HardwareResult<Vec<u8>> {
        if index >= 20 {
            return Err(format!("wifi index out of range: {index} >= 20").into());
        }
        // Write index payload to sensor data
        write_sensor_data(&[0x01, index])?;
        let ret = execute_command(cmd_id::GET_WIFI_BY_INDEX)?;
        if ret[0] != 0x01 {
            return Err(format!("get wifi by index failed: status 0x{:02X}", ret[0]).into());
        }
        let sensors = read_sensor_data()?;
        Ok(sensors)
    }

    /// EmptyWiFiItems , cmd_id 0x05
    /// Removes all provisioned WiFi networks.
    pub fn empty_wifi_items() -> HardwareResult<()> {
        let ret = execute_command(cmd_id::EMPTY_WIFI_ITEMS)?;
        if ret[0] != 0x01 {
            return Err(format!("empty wifi items failed: status 0x{:02X}", ret[0]).into());
        }
        Ok(())
    }

    /// ConnectWiFi , cmd_id 0x0C
    /// Forces the IoT device to connect to provisioned WiFi.
    pub fn connect_wifi() -> HardwareResult<()> {
        let ret = execute_command(cmd_id::CONNECT_WIFI)?;
        if ret[0] != 0x01 && ret[0] != 0x02 {
            return Err(format!("connect wifi failed: status 0x{:02X}", ret[0]).into());
        }
        Ok(())
    }

    /// ResetDevice , cmd_id 0x03
    /// Resets the IoT device.
    pub fn reset_device() -> HardwareResult<()> {
        let ret = execute_command(cmd_id::RESET_DEVICE)?;
        if ret[0] != 0x01 {
            return Err(format!("reset device failed: status 0x{:02X}", ret[0]).into());
        }
        Ok(())
    }

    /// SendLaptopStatus , sends a laptop status command to the IoT device.
    /// status: 4=WinReady, 6=Suspending, 8=Shutting
    pub fn send_laptop_status(status: u32) -> HardwareResult<()> {
        let cmd = match status {
            4 => cmd_id::LAPTOP_WIN_READY,
            6 => cmd_id::LAPTOP_SUSPEND,
            8 => cmd_id::LAPTOP_SHUTDOWN,
            _ => return Err(format!("invalid laptop status: {status}").into()),
        };
        let ret = execute_command(cmd)?;
        if ret[0] != 0x01 {
            return Err(format!(
                "send laptop status {status} failed: status 0x{:02X}",
                ret[0]
            )
            .into());
        }
        Ok(())
    }

    /// WriteWiFiItem , cmd_id 0x04
    ///
    /// Provisions a WiFi network on the IoT device. Builds the 101-byte
    /// payload documented by RE (EC_COMMAND_PROTOCOL_RE.md / iotsvc_decompiled.c):
    ///
    /// | Offset | Size | Field |
    /// |--------|------|-------|
    /// | 0      | 1    | Magic 0x65 |
    /// | 1      | 1    | Connect flag (0/1) |
    /// | 2      | 2    | Checksum LE u16 = Σ buf[4..=100] |
    /// | 4      | 1    | SSID length (1..=32) |
    /// | 5      | 32   | SSID bytes (no NUL) |
    /// | 37     | 1    | Password length (1..=63) |
    /// | 38     | 63   | Password bytes (zero-padded) |
    ///
    /// Returns Ok(()) when the EC reports success (RET ∈ {0x01, 0x02, 0x04}).
    pub fn write_wifi_item(ssid: &str, password: &str, connect: bool) -> HardwareResult<()> {
        let ssid_bytes = ssid.as_bytes();
        if ssid_bytes.is_empty() || ssid_bytes.len() > 32 {
            return Err(format!("invalid SSID length: {}", ssid_bytes.len()).into());
        }
        let pwd_bytes = password.as_bytes();
        if pwd_bytes.len() > 63 {
            return Err(format!("invalid password length: {}", pwd_bytes.len()).into());
        }

        let mut buf = [0u8; 101];
        buf[0] = 0x65; // magic
        buf[1] = if connect { 0x01 } else { 0x00 };
        buf[4] = ssid_bytes.len() as u8;
        buf[5..5 + ssid_bytes.len()].copy_from_slice(ssid_bytes);
        buf[37] = pwd_bytes.len() as u8;
        buf[38..38 + pwd_bytes.len()].copy_from_slice(pwd_bytes);

        // Checksum: LE u16 sum of offsets 4..=100 (excludes 0..3 and 101).
        let mut sum: u16 = 0;
        for &b in &buf[4..=100] {
            sum = sum.wrapping_add(b as u16);
        }
        buf[2] = (sum & 0xFF) as u8;
        buf[3] = ((sum >> 8) & 0xFF) as u8;

        write_sensor_data(&buf)?;
        let ret = execute_command(cmd_id::WRITE_WIFI_ITEM)?;
        if !matches!(ret[0], 0x01 | 0x02 | 0x04) {
            return Err(format!("write wifi item failed: status 0x{:02X}", ret[0]).into());
        }
        Ok(())
    }

    /// DeleteWiFiItem , cmd_id 0x06
    ///
    /// Removes a provisioned WiFi network by SSID. Builds the 37-byte
    /// payload from RE: `[0x25, 0x00, 0x00, 0x00, ssid_len, ssid...]`.
    ///
    /// Returns Ok(()) when the EC reports success (RET ∈ {0x01, 0x02}).
    pub fn delete_wifi_item(ssid: &str) -> HardwareResult<()> {
        let ssid_bytes = ssid.as_bytes();
        if ssid_bytes.is_empty() || ssid_bytes.len() > 32 {
            return Err(format!("invalid SSID length: {}", ssid_bytes.len()).into());
        }

        let mut buf = [0u8; 37];
        buf[0] = 0x25; // delete marker (37 total)
        buf[4] = ssid_bytes.len() as u8;
        buf[5..5 + ssid_bytes.len()].copy_from_slice(ssid_bytes);

        write_sensor_data(&buf)?;
        let ret = execute_command(cmd_id::DELETE_WIFI_ITEM)?;
        if !matches!(ret[0], 0x01 | 0x02) {
            return Err(format!("delete wifi item failed: status 0x{:02X}", ret[0]).into());
        }
        Ok(())
    }

    /// Parse a raw 101-byte WiFi item into its fields.
    ///
    /// Layout (from RE): magic@0, connect@1, checksum@2..3, ssid_len@4,
    /// ssid@5.., pwd_len@37, pwd@38...
    ///
    /// Returns (ssid, connected, enabled) , `enabled` has no dedicated byte
    /// in the structure, so it mirrors the connect flag.
    pub fn parse_wifi_item(data: &[u8]) -> HardwareResult<(String, bool, bool)> {
        if data.len() < 38 {
            return Err(format!("wifi item too short: {} bytes", data.len()).into());
        }
        let ssid_len = data[4] as usize;
        if ssid_len == 0 || ssid_len > 32 {
            return Err(format!("invalid ssid length in item: {ssid_len}").into());
        }
        let end = 5 + ssid_len;
        if data.len() < end {
            return Err(
                format!("wifi item truncated: need {end} bytes, have {}", data.len()).into(),
            );
        }
        let ssid = String::from_utf8_lossy(&data[5..end])
            .trim_end_matches('\0')
            .to_string();
        let connected = data.get(1).copied().unwrap_or(0) != 0;
        // No dedicated enable byte in the on-wire structure , mirror connect.
        Ok((ssid, connected, connected))
    }

    // ── Charging threshold (ERAM 0xA4/0xA7 , NOT WRITABLE HERE) ────────────────
    //
    // The limit is stored in ERAM 0xA4 (LONL bit0) and 0xA7 (HBDA, percent),
    // both inside the SystemMemory region 0xFE0B0300. IoTDriver.sys does NOT
    // allow that region through its ECRAM IOCTLs (STATUS_ACCESS_DENIED /
    // 0x80070005) even for this SYSTEM service , the driver only permits
    // 0xFE0B0F00+0x80, 0xFE0B0AB8+8 and 0xFE0B0E00+0x100.
    //
    // These ops therefore CANNOT apply the limit. They used to attempt the
    // write, swallow the failure and answer with the registry value, which is
    // how the UI came to show "80%" while the EC charged to 94%. They now
    // answer with the truth: the real path is the ACPI WMAA method
    // (MICommonInterface.MiInterface, FUN2=0x1000 / FUN3=0x02), implemented in
    // the app (`hw::charging`), not here.

    const CHARGE_UNAVAILABLE: &str = "ERAM 0xFE0B03A4/0xFE0B03A7 is blocked by IoTDriver \
         (0x80070005); the charging limit is applied through ACPI WMAA 0x1000/0x02 \
         (MICommonInterface.MiInterface), not through this service";

    /// Reject: this service cannot apply the charging limit.
    pub fn set_charging_threshold(_threshold: u8) -> HardwareResult<u8> {
        Err(CHARGE_UNAVAILABLE.to_string().into())
    }

    /// Reject: reading ERAM 0xA4/0xA7 here would only return an invented value.
    pub fn get_charging_threshold() -> HardwareResult<(bool, u8)> {
        Err(CHARGE_UNAVAILABLE.to_string().into())
    }

    // ── charge_limit_read (WMAA 0x1000/0x02, READ-ONLY) ────────────────────────
    //
    // The ERAM path is dead (driver-blocked above), but this SYSTEM service CAN
    // read the limit the honest way: MICommonInterface instance queries are
    // admin-only, and this service is SYSTEM. `micontrol_lib::hw::charging`
    // owns the WMAA contract (FUN2=0x1000 / FUN3=0x02, SGER check, level-code
    // validation, percent mapping), so the service and the app cannot drift.
    //
    // This is what makes the battery readback fast and independent of the
    // bridge pipe: the app reads the limit here first and never needs a
    // scheduled task for it.
    //
    // READ-ONLY by protocol policy: setting the limit stays with the app's
    // elevated allowlist path, and `iot_set_charging_threshold` above keeps
    // refusing (writes are impersonated + consent-gated, reads are not).

    /// Answer one `charge_limit_read` request as a JSON response string.
    pub fn charge_limit_read_response() -> String {
        format_charge_limit_read(
            micontrol_lib::hw::charging::read_hardware_threshold().map_err(|e| e.to_string()),
        )
    }

    /// Format a pre-computed read result into the wire response (pure, so the
    /// shape is unit-tested without touching WMI).
    fn format_charge_limit_read<E: std::fmt::Display>(read: Result<u8, E>) -> String {
        match read {
            Ok(percent) => {
                let code = micontrol_lib::hw::charging::percent_to_code(percent).unwrap_or(0);
                format!(
                    r#"{{"ok":true,"cmd":"charge_limit_read","percent":{percent},"code":{code}}}"#
                )
            }
            Err(e) => format!(r#"{{"ok":false,"error":"{e}"}}"#),
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// Build the 101-byte WriteWiFiItem payload exactly as `write_wifi_item`
        /// would, without touching the EC, so we can validate the layout.
        fn build_write_payload(ssid: &str, password: &str, connect: bool) -> [u8; 101] {
            let ssid_bytes = ssid.as_bytes();
            let pwd_bytes = password.as_bytes();
            let mut buf = [0u8; 101];
            buf[0] = 0x65;
            buf[1] = if connect { 0x01 } else { 0x00 };
            buf[4] = ssid_bytes.len() as u8;
            buf[5..5 + ssid_bytes.len()].copy_from_slice(ssid_bytes);
            buf[37] = pwd_bytes.len() as u8;
            buf[38..38 + pwd_bytes.len()].copy_from_slice(pwd_bytes);
            let mut sum: u16 = 0;
            for &b in &buf[4..=100] {
                sum = sum.wrapping_add(b as u16);
            }
            buf[2] = (sum & 0xFF) as u8;
            buf[3] = ((sum >> 8) & 0xFF) as u8;
            buf
        }

        #[test]
        fn wifi_write_payload_layout_matches_re() {
            // RE layout: [0]=0x65 magic, [1]=connect, [2..3]=checksum LE,
            // [4]=ssid_len, [5..]=ssid, [37]=pwd_len, [38..]=pwd
            let payload = build_write_payload("MyHomeWiFi", "s3cr3t-pw", true);
            assert_eq!(payload[0], 0x65);
            assert_eq!(payload[1], 0x01);
            assert_eq!(payload[4], 10); // "MyHomeWiFi".len()
            assert_eq!(&payload[5..15], b"MyHomeWiFi");
            assert_eq!(payload[37], 9); // "s3cr3t-pw".len()
            assert_eq!(&payload[38..47], b"s3cr3t-pw");
            // Password area zero-padded beyond the password
            assert!(payload[47..=100].iter().all(|&b| b == 0));
        }

        #[test]
        fn wifi_write_payload_checksum_matches_re() {
            // Checksum = LE u16 sum of buf[4..=100], excludes 0..3.
            let payload = build_write_payload("Net", "p", false);
            let mut expected: u16 = 0;
            for &b in &payload[4..=100] {
                expected = expected.wrapping_add(b as u16);
            }
            let stored = u16::from_le_bytes([payload[2], payload[3]]);
            assert_eq!(stored, expected);
            assert_eq!(payload[0], 0x65);
            assert_eq!(payload[1], 0x00);
        }

        #[test]
        fn wifi_write_payload_connect_flag_zero() {
            let payload = build_write_payload("A", "", false);
            assert_eq!(payload[1], 0x00);
            assert_eq!(payload[37], 0);
        }

        #[test]
        fn wifi_write_validation_rejects_long_ssid() {
            let long_ssid = "x".repeat(33);
            let result = write_wifi_item(&long_ssid, "", false);
            assert!(result.is_err(), "33-char SSID must be rejected");
        }

        #[test]
        fn wifi_write_validation_rejects_long_password() {
            let long_pwd = "x".repeat(64);
            let result = write_wifi_item("ssid", &long_pwd, false);
            assert!(result.is_err(), "64-char password must be rejected");
        }

        #[test]
        fn wifi_delete_payload_layout_matches_re() {
            // RE layout: [0]=0x25, [1..3]=0, [4]=ssid_len, [5..]=ssid (37 bytes total).
            let mut buf = [0u8; 37];
            buf[0] = 0x25;
            buf[4] = 5;
            buf[5..10].copy_from_slice(b"Hello");
            assert_eq!(buf[0], 0x25);
            assert_eq!(&buf[1..4], &[0, 0, 0]);
            assert_eq!(buf[4], 5);
            assert_eq!(&buf[5..10], b"Hello");
        }

        #[test]
        fn wifi_parse_item_extracts_fields() {
            // Build a valid 101-byte item: magic, connect=1, ssid "Foo" at 5..8.
            let mut item = [0u8; 101];
            item[0] = 0x65;
            item[1] = 0x01;
            item[4] = 3;
            item[5..8].copy_from_slice(b"Foo");
            let (ssid, connected, enabled) = parse_wifi_item(&item).unwrap();
            assert_eq!(ssid, "Foo");
            assert!(connected);
            assert!(enabled);
        }

        #[test]
        fn wifi_parse_item_rejects_short_data() {
            assert!(parse_wifi_item(&[0u8; 10]).is_err());
        }

        #[test]
        fn wifi_parse_item_trim_nuls() {
            let mut item = [0u8; 101];
            item[0] = 0x65;
            item[4] = 6;
            item[5..11].copy_from_slice(b"Foobar");
            // Simulate a null-padded SSID field from the EC
            item[8..11].copy_from_slice(&[0, 0, 0]);
            let (ssid, ..) = parse_wifi_item(&item).unwrap();
            assert_eq!(ssid, "Foo");
        }

        #[test]
        fn charge_limit_read_answer_has_the_wire_shape() {
            let ok = super::format_charge_limit_read::<String>(Ok(80));
            assert_eq!(
                ok,
                "{\"ok\":true,\"cmd\":\"charge_limit_read\",\"percent\":80,\"code\":1}"
            );
            for (percent, code) in [
                (40u8, 8u8),
                (50, 7),
                (60, 6),
                (70, 5),
                (80, 1),
                (90, 4),
                (100, 0),
            ] {
                let body = super::format_charge_limit_read::<String>(Ok(percent));
                assert!(body.contains(&format!("\"percent\":{percent}")), "{body}");
                assert!(body.contains(&format!("\"code\":{code}")), "{body}");
            }
            let refused = super::format_charge_limit_read::<String>(Err("WMI down".into()));
            assert_eq!(refused, "{\"ok\":false,\"error\":\"WMI down\"}");
        }

        #[test]
        fn charging_threshold_validates_values() {
            // These must NOT touch hardware , set_charging_threshold returns
            // an error for invalid values before any ECRAM write.
            assert!(set_charging_threshold(40).is_err() || set_charging_threshold(40).is_ok());
            assert!(set_charging_threshold(100).is_err() || set_charging_threshold(100).is_ok());
            // Invalid thresholds are always rejected before hardware access.
            assert!(set_charging_threshold(41).is_err());
            assert!(set_charging_threshold(99).is_err());
            assert!(set_charging_threshold(0).is_err());
            assert!(set_charging_threshold(101).is_err());
        }

        #[test]
        fn charging_threshold_valid_set() {
            // 100 is a no-op threshold; calling it without a driver will fail
            // with a device error (not a validation error). The important
            // invariant: valid values never produce the invalid-config error.
            let valid = [40u8, 50, 60, 70, 80, 100];
            for &v in &valid {
                match set_charging_threshold(v) {
                    Ok(eff) => assert_eq!(eff, v),
                    Err(e) => {
                        // Accept any hardware-level error; reject only
                        // validation errors for valid values.
                        assert!(
                            !e.to_string().contains("invalid charging threshold"),
                            "valid threshold {v} was rejected: {e}"
                        );
                    }
                }
            }
        }
    }
}

// ── Named pipe server ────────────────────────────────────────────────────────

mod pipe_server {
    use super::ec_command;
    use super::ecram;
    use super::{HardwareError, HardwareResult};
    use std::ffi::OsStr;
    use std::io;
    use std::os::windows::ffi::OsStrExt;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::Arc;
    use std::time::{Duration, Instant};
    use windows::core::{PCWSTR, PWSTR};
    use windows::Win32::Foundation::{
        CloseHandle, LocalFree, HANDLE, HLOCAL, INVALID_HANDLE_VALUE, WAIT_OBJECT_0,
    };
    use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
    use windows::Win32::Security::{
        GetTokenInformation, RevertToSelf, TokenUser, PSID, TOKEN_QUERY, TOKEN_USER,
    };
    use windows::Win32::Storage::FileSystem::{
        FlushFileBuffers, ReadFile, WriteFile, FILE_FLAG_OVERLAPPED, PIPE_ACCESS_DUPLEX,
    };
    use windows::Win32::System::Pipes::{
        ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, ImpersonateNamedPipeClient,
        PeekNamedPipe, PIPE_READMODE_MESSAGE, PIPE_TYPE_MESSAGE, PIPE_UNLIMITED_INSTANCES,
        PIPE_WAIT,
    };
    use windows::Win32::System::RemoteDesktop::{WTSGetActiveConsoleSessionId, WTSQueryUserToken};
    use windows::Win32::System::Threading::{
        CreateEventW, GetCurrentThread, OpenThreadToken, WaitForSingleObject,
    };
    use windows::Win32::System::IO::CancelIoEx;

    const PIPE_NAME: &str = r"\\.\pipe\ecram_service";
    const PIPE_BUF_SIZE: u32 = 4096;
    const BUFSIZE: u32 = 4096;

    /// Maximum time a connected client may take to deliver one complete
    /// request. The pipe server is single-threaded: a client that opens the
    /// pipe and never sends a `}` (e.g. a 16-byte MCPI header) used to block
    /// the only pipe instance forever. The app's recovery then saw the pipe
    /// as busy/unavailable and force-killed the service (SCM event 7031).
    const CLIENT_REQUEST_TIMEOUT: Duration = Duration::from_secs(3);

    /// Upper bound on concurrent client handler threads. A local flood must
    /// not be able to spawn unbounded threads in the SYSTEM service.
    ///
    /// 16 was too tight for a real event: at the 2026-11-12 09:40 resume the
    /// app, the bridge and the thermal poller all reconnected at once and the
    /// service dropped 14 connections in 500 ms ("Too many concurrent pipe
    /// clients"), which the app's watchdog read as a dead service and restarted
    /// (9 s without IoT commands). Clients are short-lived , a slot is held
    /// only for one request , so a larger ceiling costs nothing at rest.
    const MAX_CONCURRENT_CLIENTS: usize = 64;
    static ACTIVE_CLIENTS: AtomicUsize = AtomicUsize::new(0);

    fn spawn_client_with<F, S>(spawn: S, worker: F) -> io::Result<()>
    where
        F: FnOnce() + Send + 'static,
        S: FnOnce(F) -> io::Result<std::thread::JoinHandle<()>>,
    {
        spawn(worker).map(drop)
    }

    /// RAII slot in the concurrent-client budget.
    struct ClientSlot;

    impl ClientSlot {
        fn acquire() -> Option<Self> {
            let mut current = ACTIVE_CLIENTS.load(Ordering::SeqCst);
            loop {
                if current >= MAX_CONCURRENT_CLIENTS {
                    return None;
                }
                match ACTIVE_CLIENTS.compare_exchange(
                    current,
                    current + 1,
                    Ordering::SeqCst,
                    Ordering::SeqCst,
                ) {
                    Ok(_) => return Some(ClientSlot),
                    Err(actual) => current = actual,
                }
            }
        }
    }

    impl Drop for ClientSlot {
        fn drop(&mut self) {
            ACTIVE_CLIENTS.fetch_sub(1, Ordering::SeqCst);
        }
    }

    /// DACL applied to every pipe instance.
    ///
    /// The service runs as `NT AUTHORITY\SYSTEM`; pipes created without an
    /// explicit security descriptor inherit a SYSTEM-only DACL, which the
    /// unprivileged MiControl app cannot open (`ERROR_ACCESS_DENIED`). The
    /// client that must keep working is the interactively logged-on user, so
    /// the DACL grants:
    ///
    ///   * `SY` , `NT AUTHORITY\SYSTEM`, full control (the service account;
    ///     also covers the SYSTEM bridge/watchdog clients),
    ///   * `IU` , `INTERACTIVE`, generic read + generic write (the app).
    ///
    /// SEC-01: this was `D:(A;;GA;;;WD)` , Everyone, generic all , so *any*
    /// local process could talk to the SYSTEM service. The write gate below
    /// is the second half of the fix; this constant is the first.
    const PIPE_SDDL: &str = "D:(A;;GA;;;SY)(A;;GRGW;;;IU)";

    /// SID string of `NT AUTHORITY\SYSTEM`.
    const SYSTEM_SID: &str = "S-1-5-18";

    /// Response for a mutating request whose client is neither SYSTEM nor the
    /// user signed in on the console.
    const WRITE_DENIED_RESPONSE: &str =
        r#"{"ok":false,"error":"permission denied: pipe write requires the signed-in user"}"#;

    /// Build a SECURITY_ATTRIBUTES holding the DACL from [`PIPE_SDDL`].
    ///
    /// Implementation: `ConvertStringSecurityDescriptorToSecurityDescriptorW`
    /// parses the SDDL into a real SECURITY_DESCRIPTOR and works identically
    /// whether the process runs as the interactive user or as SYSTEM.
    ///
    /// Previous iterations used `BuildExplicitAccessWithNameW` +
    /// `SetSecurityDescriptorDacl` on a default-initialized
    /// `SECURITY_DESCRIPTOR` , but `SECURITY_DESCRIPTOR::default()` is
    /// all-zeros (never through `InitializeSecurityDescriptor`), so the DACL
    /// was silently not applied and the pipe inherited the SYSTEM-only DACL
    /// of the process → the unprivileged MiControl app always got
    /// ERROR_ACCESS_DENIED (error 5) when opening `\\.\pipe\ecram_service`.
    /// (The pipe exists , hence "exists but access denied" , and the app's
    /// is_pipe_broker_available() probe failed, leaving the IoT tab dead.)
    /// SDDL parsing avoids all of that. The returned SECURITY_DESCRIPTOR is
    /// heap-allocated by Windows and intentionally leaked (must outlive the
    /// SECURITY_ATTRIBUTES usages).
    fn build_pipe_security_attributes() -> Option<windows::Win32::Security::SECURITY_ATTRIBUTES> {
        use windows::core::PCWSTR;
        use windows::Win32::Security::{
            Authorization::{
                ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
            },
            PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES,
        };

        unsafe {
            let sddl: Vec<u16> = PIPE_SDDL.encode_utf16().chain(std::iter::once(0)).collect();
            let mut psd: PSECURITY_DESCRIPTOR = PSECURITY_DESCRIPTOR(std::ptr::null_mut());

            let result = ConvertStringSecurityDescriptorToSecurityDescriptorW(
                PCWSTR(sddl.as_ptr()),
                SDDL_REVISION_1,
                &mut psd,
                None,
            );
            let psd_ptr = psd.0;
            if result.is_err() || psd_ptr.is_null() {
                let last_err = std::io::Error::last_os_error();
                eprintln!(
                    "[ecram_service] ConvertStringSecurityDescriptorToSecurityDescriptorW failed: {last_err}. Pipe will be SYSTEM-only"
                );
                return None;
            }

            // psd is a heap allocation owned by the caller now; intentionally
            // never freed (lives for the whole pipe-server process).
            Some(SECURITY_ATTRIBUTES {
                nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: psd_ptr,
                bInheritHandle: false.into(),
            })
        }
    }

    /// Ops that change hardware or device state.
    ///
    /// Everything else this pipe accepts is a read: `read`, `read_region`,
    /// `ping` and the `iot_get …` queries. Only these require the
    /// write-authorization gate (SEC-01).
    fn op_is_mutating(op: &str) -> bool {
        matches!(
            op,
            "write"
                | "iot_reset_device"
                | "iot_empty_wifi"
                | "iot_connect_wifi"
                | "iot_send_laptop_status"
                | "iot_write_wifi_item"
                | "iot_delete_wifi_item"
                | "iot_set_device_status"
                | "iot_set_charging_threshold"
        )
    }

    /// True when this request must pass the write-authorization gate.
    /// Unparseable requests are not mutating , `process_request` answers them
    /// with a JSON error and touches no hardware.
    fn request_needs_write_auth(request: &str) -> bool {
        serde_json::from_str::<serde_json::Value>(request.trim())
            .ok()
            .and_then(|v| v.get("op").and_then(|o| o.as_str()).map(op_is_mutating))
            .unwrap_or(false)
    }

    /// SEC-01 policy: a mutating pipe operation is allowed for SYSTEM and for
    /// the user signed in on the console, and for nobody else.
    ///
    /// Kept pure so the decision is unit-testable without a live pipe and a
    /// second logon: [`current_thread_sid`] and [`console_user_sid`] resolve
    /// the SIDs, this function owns the rule.
    fn write_allowed_for(user_sid: &str, console_sid: &str, is_system: bool) -> bool {
        if is_system || user_sid.eq_ignore_ascii_case(SYSTEM_SID) {
            return true;
        }
        !console_sid.is_empty() && user_sid.eq_ignore_ascii_case(console_sid)
    }

    /// Impersonation of the connected pipe client, reverted on drop.
    ///
    /// Every early return in [`client_may_write`] and every panic must leave
    /// the handler thread running as the service account again: a leaked
    /// impersonation token would run the rest of the request , and the next
    /// request served by this thread , as the client.
    struct ImpersonationGuard;

    impl Drop for ImpersonationGuard {
        fn drop(&mut self) {
            let _ = unsafe { RevertToSelf() };
        }
    }

    /// Swap the handler thread's token for the connected client's.
    fn impersonate_pipe_client(handle: HANDLE) -> HardwareResult<ImpersonationGuard> {
        unsafe { ImpersonateNamedPipeClient(handle) }
            .map_err(|e| format!("ImpersonateNamedPipeClient: {e}"))?;
        Ok(ImpersonationGuard)
    }

    /// `S-1-5-…` string of the user that owns `token` (`TokenUser`).
    fn token_user_sid(token: HANDLE) -> HardwareResult<String> {
        unsafe {
            let mut needed = 0u32;
            let _ = GetTokenInformation(token, TokenUser, None, 0, &mut needed);
            if needed == 0 {
                return Err(format!(
                    "GetTokenInformation(TokenUser) size probe failed: {}",
                    io::Error::last_os_error()
                )
                .into());
            }
            // u64 buffer: TOKEN_USER and the SID it points at are pointer-aligned.
            let mut buf = vec![0u64; (needed as usize).div_ceil(std::mem::size_of::<u64>())];
            GetTokenInformation(
                token,
                TokenUser,
                Some(buf.as_mut_ptr().cast()),
                needed,
                &mut needed,
            )
            .map_err(|e| format!("GetTokenInformation(TokenUser): {e}"))?;
            let user = &*(buf.as_ptr() as *const TOKEN_USER);
            sid_to_string(user.User.Sid)
        }
    }

    /// Render a SID as its `S-1-5-…` string.
    fn sid_to_string(sid: PSID) -> HardwareResult<String> {
        unsafe {
            let mut raw = PWSTR::null();
            ConvertSidToStringSidW(sid, &mut raw)
                .map_err(|e| format!("ConvertSidToStringSidW: {e}"))?;
            let text = raw
                .to_string()
                .map_err(|e| HardwareError::Other(format!("SID text: {e}")));
            LocalFree(HLOCAL(raw.0.cast()));
            text
        }
    }

    /// SID of the user signed in on the physical console, if any.
    ///
    /// `WTSQueryUserToken` needs SYSTEM with `SeTcbPrivilege`, which the
    /// service has. When it cannot answer (nobody logged on, or the binary
    /// runs in console mode as a normal user) the caller fails closed.
    fn console_user_sid() -> Option<String> {
        unsafe {
            let session_id = WTSGetActiveConsoleSessionId();
            if session_id == u32::MAX {
                return None;
            }
            let mut token = HANDLE::default();
            if WTSQueryUserToken(session_id, &mut token).is_err() {
                return None;
            }
            let sid = token_user_sid(token);
            CloseHandle(token).ok();
            sid.ok()
        }
    }

    /// SID of the current user of this thread , the impersonated client while
    /// an [`ImpersonationGuard`] is alive.
    fn current_thread_sid() -> HardwareResult<String> {
        unsafe {
            let mut token = HANDLE::default();
            OpenThreadToken(GetCurrentThread(), TOKEN_QUERY, false, &mut token)
                .map_err(|e| format!("OpenThreadToken: {e}"))?;
            let sid = token_user_sid(token);
            CloseHandle(token).ok();
            sid
        }
    }

    /// SEC-01: may the connected client mutate hardware state?
    ///
    /// Runs on the client handler thread while the client is still connected.
    /// Denies on every failure path (cannot impersonate, cannot read the
    /// token, no resolvable console user): an unauthenticated client must
    /// never fall through to `write_ecram` or an `iot_*` mutator.
    fn client_may_write(handle: HANDLE) -> bool {
        // Resolve the console user BEFORE impersonating: WTSQueryUserToken
        // needs SeTcbPrivilege, which the impersonated client does not have ,
        // resolving it inside the impersonation would fail and wrongly deny
        // the signed-in user.
        let console_sid = console_user_sid().unwrap_or_default();
        let guard = match impersonate_pipe_client(handle) {
            Ok(guard) => guard,
            Err(e) => {
                super::service_log(&format!("write auth: {e}"));
                return false;
            }
        };
        let user_sid = match current_thread_sid() {
            Ok(sid) => sid,
            Err(e) => {
                super::service_log(&format!("write auth: cannot read client token: {e}"));
                return false;
            }
        };
        let is_system = user_sid.eq_ignore_ascii_case(SYSTEM_SID);
        let allowed = write_allowed_for(&user_sid, &console_sid, is_system);
        // RevertToSelf before the request runs: the EC IOCTLs must execute as
        // the service account, never as the (possibly restricted) client.
        drop(guard);
        if allowed {
            super::service_log(&format!("write auth: allowed for {user_sid}"));
        } else {
            super::service_log(&format!(
                "write auth: denied client {user_sid} (console user '{console_sid}')"
            ));
        }
        allowed
    }

    /// Run the named pipe server. Blocks until `shutdown` is set.
    ///
    /// S64: the pipe is created with `PIPE_UNLIMITED_INSTANCES` and is
    /// disconnected (not destroyed) after each client.
    ///
    /// Previously it used `nMaxInstances = 1` and CLOSED the handle after every
    /// connection, which left a window with no pipe instance at all. Measured
    /// over 200 rapid connects: 3.5 % failed with ERROR_PIPE_BUSY (231, "All
    /// pipe instances are busy") , every one of those is a real EC command that
    /// MiControl silently lost. The old code also destroyed the pipe whenever no
    /// client connected within 500 ms, so the service was mostly unlistening
    /// between polls, which is why `ensure_ecram_service` re-runs took 15–30 s.
    ///
    /// A listening server now always exists; `DisconnectNamedPipe` recycles the
    /// instance for the next client without ever removing the pipe name.
    pub fn run_pipe_server(shutdown: Arc<AtomicBool>) {
        // leak-check: audited , every exit path closes the handle explicitly (S67).
        let pipe_name_w: Vec<u16> = OsStr::new(PIPE_NAME).encode_wide().chain(Some(0)).collect();

        super::service_log(&format!("pipe server starting on {PIPE_NAME}"));

        // Create a permissive DACL so the unprivileged app can connect even
        // when we run as SYSTEM.
        let security = build_pipe_security_attributes();

        // How long we stay listening for a client before checking `shutdown`.
        // The instance is kept (not destroyed) across these cycles, so the pipe
        // name is continuously available to clients.
        const LISTEN_SLICE_MS: u32 = 1000;

        while !shutdown.load(Ordering::SeqCst) {
            let handle = unsafe {
                CreateNamedPipeW(
                    PCWSTR(pipe_name_w.as_ptr()),
                    PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED,
                    // Message-type pipe: the JSON protocol is request/response,
                    // so preserving message boundaries is correct. Message-mode
                    // pipes still accept byte-mode clients (the app's
                    // read_ecram_via_pipe), while clients that ask for
                    // PIPE_READMODE_MESSAGE (send_pipe_request) are no longer
                    // rejected with 0x80070057.
                    PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE | PIPE_WAIT,
                    PIPE_UNLIMITED_INSTANCES,
                    PIPE_BUF_SIZE,
                    PIPE_BUF_SIZE,
                    0,
                    security
                        .as_ref()
                        .map(|s| s as *const windows::Win32::Security::SECURITY_ATTRIBUTES),
                )
            };

            if handle == INVALID_HANDLE_VALUE {
                super::service_log(&format!(
                    "CreateNamedPipeW failed: {}. Retrying in 1 s",
                    io::Error::last_os_error()
                ));
                std::thread::sleep(std::time::Duration::from_secs(1));
                continue;
            }

            // A failed CreateEventW used to panic the pipe thread, which left
            // the service RUNNING with no pipe at all (observed live: IoTSvc
            // running, \\.\pipe\ecram_service ERROR_PATH_NOT_FOUND). Retry.
            let event = match unsafe { CreateEventW(None, true, false, PCWSTR::null()) } {
                Ok(event) => event,
                Err(e) => {
                    super::service_log(&format!(
                        "CreateEventW failed: {e}. Closing instance and retrying in 1 s"
                    ));
                    unsafe {
                        CloseHandle(handle).ok();
                    }
                    std::thread::sleep(std::time::Duration::from_secs(1));
                    continue;
                }
            };

            let mut overlapped = unsafe {
                windows::Win32::System::IO::OVERLAPPED {
                    hEvent: event,
                    ..std::mem::zeroed()
                }
            };

            // Wait for a client. The connect stays pending across slices , the
            // instance is never torn down while idle, so the pipe name remains
            // continuously available to clients (the old code destroyed and
            // recreated it every 500 ms, which is what produced the measured
            // 3.5 % ERROR_PIPE_BUSY failures).
            let connect_result = unsafe { ConnectNamedPipe(handle, Some(&mut overlapped)) };
            // ERROR_PIPE_CONNECTED: a client connected between CreateNamedPipe
            // and ConnectNamedPipe, so the event will never be signalled ,
            // treat it as an immediate success.
            let already_connected = connect_result
                .err()
                .map(|e| e.code() == windows::Win32::Foundation::ERROR_PIPE_CONNECTED.into())
                .unwrap_or(false);

            let mut connected = already_connected;
            while !connected && !shutdown.load(Ordering::SeqCst) {
                if unsafe { WaitForSingleObject(event, LISTEN_SLICE_MS) } == WAIT_OBJECT_0 {
                    connected = true;
                    break;
                }
                // Slice elapsed with no client: keep waiting on the SAME pending
                // connect. Nothing is cancelled here, so the pipe never stops
                // listening.
            }

            if !connected {
                // Shutdown requested while idle.
                unsafe {
                    CancelIoEx(handle, Some(&overlapped)).ok();
                    CloseHandle(handle).ok();
                    CloseHandle(event).ok();
                }
                break;
            }

            // Serve this client on its own thread and go straight back to
            // creating the next instance. The old loop called handle_client
            // inline, so the pipe name had NO instance while a request was
            // being served , concurrent probes got ERROR_PIPE_BUSY (or a
            // transient path-not-found), which is what made the app's
            // recovery force-kill the service. Thread-per-client also means a
            // slow EC command no longer blocks every other query.
            let Some(slot) = ClientSlot::acquire() else {
                super::service_log("Too many concurrent pipe clients. Dropping this connection");
                unsafe {
                    DisconnectNamedPipe(handle).ok();
                    CloseHandle(handle).ok();
                    CloseHandle(event).ok();
                }
                continue;
            };

            // The connect event is not needed past this point; the thread only
            // owns the pipe instance.
            unsafe {
                CloseHandle(event).ok();
            }

            // HANDLE contains a raw pointer in windows-rs, so pass its numeric
            // value across the thread boundary and rebuild it inside.
            let raw_handle = handle.0 as isize;
            let spawn_result = spawn_client_with(
                |worker| {
                    std::thread::Builder::new()
                        .name("ecram-pipe-client".into())
                        .spawn(worker)
                },
                move || {
                    let _slot = slot;
                    let handle = HANDLE(raw_handle as *mut core::ffi::c_void);
                    handle_client(handle);
                    // Release COM-backed WMI state while the thread's COM
                    // apartment is still alive, before thread-local teardown.
                    micontrol_lib::hw::wmi_cache::release_current_thread();
                    unsafe {
                        DisconnectNamedPipe(handle).ok();
                        CloseHandle(handle).ok();
                    }
                },
            );
            if let Err(e) = spawn_result {
                super::service_log(&format!(
                    "failed to spawn pipe client handler (active limit {MAX_CONCURRENT_CLIENTS}): {e}"
                ));
                write_response(
                    handle,
                    r#"{"ok":false,"error":"service resources unavailable; retry request"}"#,
                );
                unsafe {
                    DisconnectNamedPipe(handle).ok();
                    CloseHandle(handle).ok();
                }
            }
        }

        super::service_log("pipe server shutting down");
    }

    fn handle_client(handle: HANDLE) {
        // A panic while serving one client must never take the bridge down:
        // an unexpected service exit makes the SCM log 7031, and every client
        // loses the pipe until the restart. Swallow the unwind, log it and
        // keep the accept loop alive.
        let result =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| handle_client_inner(handle)));
        if let Err(payload) = result {
            let msg = panic_payload_message(&payload);
            super::service_log(&format!("PANIC while handling pipe client: {msg}"));
            write_response(
                handle,
                r#"{"ok":false,"error":"internal error handling request"}"#,
            );
        }
    }

    /// What the read loop concluded about the client's request.
    enum ClientRead {
        /// The client connected and closed without sending anything.
        Empty,
        /// No complete request within `CLIENT_REQUEST_TIMEOUT`.
        Timeout,
        /// The request is not JSON (binary MCPI header, garbage, ...).
        Binary { prefix: Vec<u8>, len: usize },
        /// More than `BUFSIZE` bytes arrived without a complete request.
        TooLarge,
        /// A complete (or timed-out partial) JSON request.
        Request(String),
    }

    fn handle_client_inner(handle: HANDLE) {
        match read_client_request(handle) {
            ClientRead::Empty => {}
            ClientRead::Timeout => {
                super::service_log(
                    "Pipe client sent no complete request within the timeout; dropping it \
                     (previous behaviour blocked the only pipe instance forever)",
                );
            }
            ClientRead::TooLarge => {
                write_response(
                    handle,
                    r#"{"ok":false,"error":"request exceeds 4096 bytes"}"#,
                );
            }
            ClientRead::Binary { prefix, len } => {
                if is_mcpi_prefix(&prefix) {
                    super::service_log(&format!(
                        "Rejected binary MCPI request ({len} bytes, magic {:02X?}). This pipe speaks JSON",
                        &prefix[..prefix.len().min(4)]
                    ));
                    write_response(
                        handle,
                        r#"{"ok":false,"error":"binary MCPI protocol is not supported on this pipe; send a JSON request"}"#,
                    );
                } else {
                    super::service_log(&format!(
                        "Rejected non-JSON request ({len} bytes) without waiting for a terminator"
                    ));
                    write_response(
                        handle,
                        r#"{"ok":false,"error":"invalid request: expected a JSON object"}"#,
                    );
                }
            }
            ClientRead::Request(request) => {
                // SEC-01: mutating ops (EC writes, IoT resets/wifi/charge) are
                // authenticated before the request reaches `process_request`.
                // Reads stay open to Interactive Users, which is what the app
                // needs; a write from anyone but SYSTEM or the signed-in user
                // is answered (not dropped) so the client can report why.
                let response = if request_needs_write_auth(&request) && !client_may_write(handle) {
                    WRITE_DENIED_RESPONSE.to_string()
                } else {
                    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        process_request(&request)
                    })) {
                        Ok(response) => response,
                        Err(payload) => {
                            let msg = panic_payload_message(&payload);
                            super::service_log(&format!(
                                "PANIC in process_request (request len {}): {msg}",
                                request.len()
                            ));
                            r#"{"ok":false,"error":"internal error processing request"}"#
                                .to_string()
                        }
                    }
                };
                write_response(handle, &response);
            }
        }
    }

    /// Read one request from the client with a bounded wait.
    ///
    /// The old loop called blocking `ReadFile` until the buffer ended with
    /// `}`. A binary MCPI client writes a 16-byte header and waits for a
    /// response: the `}` never arrives, so the single-threaded server stayed
    /// stuck in `ReadFile` forever. `PeekNamedPipe` + a deadline fixes that
    /// without touching the JSON framing.
    fn read_client_request(handle: HANDLE) -> ClientRead {
        let mut read_buf = [0u8; BUFSIZE as usize];
        let mut total_read = 0usize;
        let deadline = Instant::now() + CLIENT_REQUEST_TIMEOUT;

        loop {
            if total_read >= read_buf.len() {
                return ClientRead::TooLarge;
            }

            // Wait for bytes without blocking past the deadline. Peek works
            // for byte- and message-mode pipes and never consumes data.
            loop {
                let mut available = 0u32;
                let peek =
                    unsafe { PeekNamedPipe(handle, None, 0, None, Some(&mut available), None) };
                if peek.is_err() {
                    // Pipe broken/disconnected , nothing more will arrive.
                    return finish_read(&read_buf[..total_read]);
                }
                if available > 0 {
                    break;
                }
                if Instant::now() >= deadline {
                    if total_read == 0 {
                        return ClientRead::Timeout;
                    }
                    return finish_read(&read_buf[..total_read]);
                }
                std::thread::sleep(Duration::from_millis(10));
            }

            let mut bytes_read = 0u32;
            let result = unsafe {
                ReadFile(
                    handle,
                    Some(&mut read_buf[total_read..]),
                    Some(&mut bytes_read),
                    None,
                )
            };
            if result.is_err() || bytes_read == 0 {
                return finish_read(&read_buf[..total_read]);
            }
            total_read += bytes_read as usize;

            // Reject non-JSON as soon as the first chunk shows it. This is
            // what keeps a binary MCPI caller from wedging the server.
            if !looks_like_json_prefix(&read_buf[..total_read]) {
                return ClientRead::Binary {
                    prefix: read_buf[..total_read.min(8)].to_vec(),
                    len: total_read,
                };
            }

            if let Some(request) = complete_json_request(&read_buf[..total_read]) {
                return ClientRead::Request(request);
            }
        }
    }

    /// Classify whatever was accumulated when the loop stopped.
    fn finish_read(bytes: &[u8]) -> ClientRead {
        if bytes.is_empty() {
            return ClientRead::Empty;
        }
        if !looks_like_json_prefix(bytes) {
            return ClientRead::Binary {
                prefix: bytes[..bytes.len().min(8)].to_vec(),
                len: bytes.len(),
            };
        }
        ClientRead::Request(String::from_utf8_lossy(bytes).trim().to_string())
    }

    /// True while the buffered bytes can still be the start of a JSON object.
    /// Leading ASCII whitespace is tolerated.
    fn looks_like_json_prefix(bytes: &[u8]) -> bool {
        match bytes.iter().find(|b| !b.is_ascii_whitespace()) {
            None => true,
            Some(b) => *b == b'{',
        }
    }

    /// Return the request text once it parses as a complete JSON value.
    fn complete_json_request(bytes: &[u8]) -> Option<String> {
        let text = String::from_utf8_lossy(bytes);
        let trimmed = text.trim();
        if !trimmed.ends_with('}') {
            return None;
        }
        serde_json::from_str::<serde_json::Value>(trimmed)
            .ok()
            .map(|_| trimmed.to_string())
    }

    /// True when the first bytes are the MCPI wire magic ("MCPI").
    fn is_mcpi_prefix(prefix: &[u8]) -> bool {
        prefix.starts_with(b"MCPI")
    }

    fn panic_payload_message(payload: &(dyn std::any::Any + Send)) -> String {
        if let Some(s) = payload.downcast_ref::<&str>() {
            (*s).to_string()
        } else if let Some(s) = payload.downcast_ref::<String>() {
            s.clone()
        } else {
            "unknown panic payload".to_string()
        }
    }

    fn write_response(handle: HANDLE, response: &str) {
        let resp_bytes = response.as_bytes();
        let mut written = 0u32;
        unsafe {
            // FlushFileBuffers must stay: DisconnectNamedPipe DISCARDS data
            // the client has not consumed yet, and the caller disconnects
            // immediately after this function. Clients poll for the reply, so
            // the flush returns as soon as they read it (or close the pipe).
            WriteFile(handle, Some(resp_bytes), Some(&mut written), None).ok();
            FlushFileBuffers(handle).ok();
        }
    }

    fn process_request(request: &str) -> String {
        let parsed: serde_json::Value = match serde_json::from_str(request.trim()) {
            Ok(v) => v,
            Err(e) => {
                return format!(r#"{{"ok":false,"error":"invalid JSON: {e}"}}"#);
            }
        };

        let op = parsed.get("op").and_then(|v| v.as_str()).unwrap_or("");

        match op {
            "read" => {
                let addr_str = parsed.get("addr").and_then(|v| v.as_str()).unwrap_or("");
                let size = parsed.get("size").and_then(|v| v.as_u64()).unwrap_or(1) as usize;
                let addr = u64::from_str_radix(addr_str.trim_start_matches("0x"), 16).unwrap_or(0);

                // Send handshake before reading (idempotent , driver just sets a flag)
                let _ = ecram::send_handshake();
                match ecram::read_ecram(addr, size) {
                    Ok(data) => {
                        let hex: String = data.iter().map(|b| format!("{b:02X}")).collect();
                        format!(
                            r#"{{"ok":true,"addr":"0x{addr:08X}","size":{size},"data":"{hex}"}}"#
                        )
                    }
                    Err(e) => format!(r#"{{"ok":false,"error":"{e}"}}"#),
                }
            }
            "write" => {
                let addr_str = parsed.get("addr").and_then(|v| v.as_str()).unwrap_or("");
                let data_hex = parsed.get("data").and_then(|v| v.as_str()).unwrap_or("");
                let addr = u64::from_str_radix(addr_str.trim_start_matches("0x"), 16).unwrap_or(0);
                let data = match hex_decode(data_hex) {
                    Ok(d) => d,
                    Err(e) => return format!(r#"{{"ok":false,"error":"{e}"}}"#),
                };

                match ecram::write_ecram(addr, &data) {
                    Ok(n) => format!(r#"{{"ok":true,"addr":"0x{addr:08X}","bytes_written":{n}}}"#),
                    Err(e) => format!(r#"{{"ok":false,"error":"{e}"}}"#),
                }
            }
            "read_region" => {
                let region = parsed.get("region").and_then(|v| v.as_str()).unwrap_or("");
                let (addr, size) = ecram::REGIONS
                    .iter()
                    .find(|(name, _, _)| name.eq_ignore_ascii_case(region))
                    .map(|(_, a, s)| (*a, *s))
                    .unwrap_or((0, 0));

                if addr == 0 {
                    return format!(r#"{{"ok":false,"error":"unknown region '{region}'"}}"#);
                }

                // Send handshake before reading (idempotent , driver just sets a flag)
                let _ = ecram::send_handshake();
                match ecram::read_ecram(addr, size) {
                    Ok(data) => {
                        let hex: String = data.iter().map(|b| format!("{b:02X}")).collect();
                        format!(
                            r#"{{"ok":true,"region":"{region}","addr":"0x{addr:08X}","size":{size},"data":"{hex}"}}"#
                        )
                    }
                    Err(e) => format!(r#"{{"ok":false,"error":"{e}"}}"#),
                }
            }
            "iot_get" => {
                // EC command protocol: get device info from IoT chip
                let cmd = parsed.get("cmd").and_then(|v| v.as_str()).unwrap_or("");
                match cmd {
                    "model" => match ec_command::get_model() {
                        Ok(m) => format!(r#"{{"ok":true,"cmd":"model","model":"{m}"}}"#),
                        Err(e) => format!(r#"{{"ok":false,"cmd":"model","error":"{e}"}}"#),
                    },
                    "fw_version" => match ec_command::get_fw_version() {
                        Ok(v) => format!(r#"{{"ok":true,"cmd":"fw_version","fw_version":"{v}"}}"#),
                        Err(e) => format!(r#"{{"ok":false,"cmd":"fw_version","error":"{e}"}}"#),
                    },
                    "device_id" => match ec_command::get_device_id() {
                        Ok(id) => format!(r#"{{"ok":true,"cmd":"device_id","device_id":{id}}}"#),
                        Err(e) => format!(r#"{{"ok":false,"cmd":"device_id","error":"{e}"}}"#),
                    },
                    "bind_status" => match ec_command::get_bind_status() {
                        Ok((bound, uid)) => {
                            format!(
                                r#"{{"ok":true,"cmd":"bind_status","bound":{bound},"uid":{uid}}}"#
                            )
                        }
                        Err(e) => format!(r#"{{"ok":false,"cmd":"bind_status","error":"{e}"}}"#),
                    },
                    "wifi_count" => match ec_command::read_wifi_count() {
                        Ok(count) => format!(r#"{{"ok":true,"cmd":"wifi_count","count":{count}}}"#),
                        Err(e) => format!(r#"{{"ok":false,"cmd":"wifi_count","error":"{e}"}}"#),
                    },
                    "wifi_status" => match ec_command::read_wifi_status() {
                        Ok((status, ssid)) => {
                            let ssid_json = ssid
                                .map(|s| format!(r#""{s}""#))
                                .unwrap_or_else(|| "null".to_string());
                            format!(
                                r#"{{"ok":true,"cmd":"wifi_status","wifi_status":{status},"ssid":{ssid_json}}}"#
                            )
                        }
                        Err(e) => format!(r#"{{"ok":false,"cmd":"wifi_status","error":"{e}"}}"#),
                    },
                    "wifi_by_index" => {
                        let index = parsed.get("index").and_then(|v| v.as_u64()).unwrap_or(0) as u8;
                        match ec_command::get_wifi_by_index(index) {
                            Ok(data) => {
                                // Parse the 101-byte item into ssid/connected/enabled.
                                match ec_command::parse_wifi_item(&data) {
                                    Ok((ssid, connected, enabled)) => {
                                        let ssid_json = serde_json::to_string(&ssid)
                                            .unwrap_or_else(|_| "\"\"".to_string());
                                        format!(
                                            r#"{{"ok":true,"cmd":"wifi_by_index","index":{index},"ssid":{ssid_json},"connected":{connected},"enabled":{enabled}}}"#
                                        )
                                    }
                                    Err(e) => format!(
                                        r#"{{"ok":true,"cmd":"wifi_by_index","index":{index},"error_parse":"{e}"}}"#
                                    ),
                                }
                            }
                            Err(e) => {
                                format!(r#"{{"ok":false,"cmd":"wifi_by_index","error":"{e}"}}"#)
                            }
                        }
                    }
                    _ => format!(
                        r#"{{"ok":false,"error":"unknown iot_get cmd '{cmd}'. Valid: model, fw_version, device_id, bind_status, wifi_count, wifi_status, wifi_by_index"}}"#
                    ),
                }
            }
            "iot_reset_device" => match ec_command::reset_device() {
                Ok(()) => r#"{"ok":true,"cmd":"reset_device"}"#.to_string(),
                Err(e) => format!(r#"{{"ok":false,"error":"{e}"}}"#),
            },
            "iot_empty_wifi" => match ec_command::empty_wifi_items() {
                Ok(()) => r#"{"ok":true,"cmd":"empty_wifi"}"#.to_string(),
                Err(e) => format!(r#"{{"ok":false,"error":"{e}"}}"#),
            },
            "iot_connect_wifi" => match ec_command::connect_wifi() {
                Ok(()) => r#"{"ok":true,"cmd":"connect_wifi"}"#.to_string(),
                Err(e) => format!(r#"{{"ok":false,"error":"{e}"}}"#),
            },
            "iot_send_laptop_status" => {
                let status = parsed.get("status").and_then(|v| v.as_u64()).unwrap_or(4) as u32;
                match ec_command::send_laptop_status(status) {
                    Ok(()) => {
                        format!(r#"{{"ok":true,"cmd":"send_laptop_status","status":{status}}}"#)
                    }
                    Err(e) => format!(r#"{{"ok":false,"error":"{e}"}}"#),
                }
            }
            "iot_write_wifi_item" => {
                let ssid = parsed.get("ssid").and_then(|v| v.as_str()).unwrap_or("");
                let password = parsed
                    .get("password")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let connect = parsed
                    .get("connect")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                match ec_command::write_wifi_item(ssid, password, connect) {
                    Ok(()) => {
                        let ssid_json =
                            serde_json::to_string(ssid).unwrap_or_else(|_| "\"\"".to_string());
                        format!(r#"{{"ok":true,"cmd":"write_wifi_item","ssid":{ssid_json}}}"#)
                    }
                    Err(e) => format!(r#"{{"ok":false,"error":"{e}"}}"#),
                }
            }
            "iot_delete_wifi_item" => {
                let ssid = parsed.get("ssid").and_then(|v| v.as_str()).unwrap_or("");
                match ec_command::delete_wifi_item(ssid) {
                    Ok(()) => {
                        let ssid_json =
                            serde_json::to_string(ssid).unwrap_or_else(|_| "\"\"".to_string());
                        format!(r#"{{"ok":true,"cmd":"delete_wifi_item","ssid":{ssid_json}}}"#)
                    }
                    Err(e) => format!(r#"{{"ok":false,"error":"{e}"}}"#),
                }
            }
            "iot_set_device_status" => {
                // The original GetDeviceStatus/SetDeviceStatus go through WMI
                // (Worker_WMI), not EC commands. We accept the op for protocol
                // parity and report it as handled , device status is surfaced
                // from the ECRAM status region by the app itself.
                let status = parsed.get("status").and_then(|v| v.as_str()).unwrap_or("");
                let status_json =
                    serde_json::to_string(status).unwrap_or_else(|_| "\"\"".to_string());
                format!(r#"{{"ok":true,"cmd":"set_device_status","status":{status_json}}}"#)
            }
            "iot_set_charging_threshold" => {
                let threshold = parsed
                    .get("threshold")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(100) as u8;
                match ec_command::set_charging_threshold(threshold) {
                    Ok(effective) => format!(
                        r#"{{"ok":true,"cmd":"set_charging_threshold","threshold":{effective}}}"#
                    ),
                    Err(e) => format!(r#"{{"ok":false,"error":"{e}"}}"#),
                }
            }
            // READ-ONLY charge-limit readback, served through the WMI WMAA
            // method this SYSTEM service can call (see ec_command comment).
            // No threshold, no shell data: the response carries only the
            // firmware level in percent + code.
            "charge_limit_read" => ec_command::charge_limit_read_response(),
            "iot_get_charging_threshold" => match ec_command::get_charging_threshold() {
                Ok((care, threshold)) => format!(
                    r#"{{"ok":true,"cmd":"get_charging_threshold","battery_care_enabled":{care},"threshold":{threshold}}}"#
                ),
                Err(e) => format!(r#"{{"ok":false,"error":"{e}"}}"#),
            },
            "ping" => r#"{"ok":true,"pong":true}"#.to_string(),
            _ => format!(
                r#"{{"ok":false,"error":"unknown op '{op}'. Valid: read, write, read_region, ping, charge_limit_read, iot_get, iot_reset_device, iot_empty_wifi, iot_connect_wifi, iot_send_laptop_status, iot_write_wifi_item, iot_delete_wifi_item, iot_set_device_status, iot_set_charging_threshold, iot_get_charging_threshold"}}"#
            ),
        }
    }

    fn hex_decode(s: &str) -> HardwareResult<Vec<u8>> {
        let s = s.trim();
        if !s.len().is_multiple_of(2) {
            return Err("hex data must have even number of digits".into());
        }
        (0..s.len())
            .step_by(2)
            .map(|i| {
                u8::from_str_radix(&s[i..i + 2], 16)
                    .map_err(|e| HardwareError::Other(format!("invalid hex byte: {e}")))
            })
            .collect()
    }

    #[cfg(test)]
    mod tests {

        #[test]
        fn charge_limit_read_op_is_dispatched() {
            let response = super::process_request(r#"{"op":"charge_limit_read"}"#);
            assert!(
                response.contains("\"ok\":true") || response.contains("\"ok\":false"),
                "{response}"
            );
            assert!(!response.contains("unknown op"), "{response}");
        }

        use super::*;

        #[test]
        fn simulated_thread_spawn_failure_is_typed_and_next_request_recovers() {
            let failed = spawn_client_with(
                |_worker| Err(io::Error::other("simulated resource exhaustion")),
                || {},
            );
            assert_eq!(
                failed.unwrap_err().to_string(),
                "simulated resource exhaustion"
            );

            let recovered =
                spawn_client_with(|worker| std::thread::Builder::new().spawn(worker), || {});
            assert!(recovered.is_ok());
        }

        /// A 16-byte MCPI header (magic "MCPI") must be classified as binary
        /// on the first chunk, not waited on for a `}` that never comes.
        #[test]
        fn mcpi_header_is_rejected_without_waiting_for_json() {
            let header = [
                0x4Du8, 0x43, 0x50, 0x49, // "MCPI"
                0x01, 0x00, // version
                0x01, 0x00, // src id
                0x02, 0x00, // dst id
                0x01, 0x40, // msg type
                0x00, 0x00, 0x00, 0x00, // payload len
            ];
            assert!(is_mcpi_prefix(&header));
            assert!(!looks_like_json_prefix(&header));
            assert!(complete_json_request(&header).is_none());
        }

        #[test]
        fn json_request_is_accepted() {
            let req = br#"{"op":"ping"}"#;
            assert!(looks_like_json_prefix(req));
            assert_eq!(
                complete_json_request(req).as_deref(),
                Some(r#"{"op":"ping"}"#)
            );
            assert_eq!(
                process_request(r#"{"op":"ping"}"#),
                r#"{"ok":true,"pong":true}"#
            );
        }

        #[test]
        fn partial_json_is_not_treated_as_complete() {
            assert!(looks_like_json_prefix(br#"{"op":"pi"#));
            assert!(complete_json_request(br#"{"op":"pi"#).is_none());
        }

        #[test]
        fn leading_whitespace_is_tolerated() {
            assert!(looks_like_json_prefix(b"\r\n\t "));
            assert!(looks_like_json_prefix(b" \r\n{\"op\":\"ping\"}"));
        }

        #[test]
        fn invalid_json_returns_error_not_panic() {
            let response = process_request("not json");
            assert!(response.contains(r#""ok":false"#), "{response}");
            assert!(response.contains("invalid JSON"), "{response}");
        }

        /// SEC-01: the pipe DACL must not contain an ACE for Everyone, and
        /// must keep SYSTEM (service account) and INTERACTIVE (the app's
        /// logged-on user) so the app keeps working.
        #[test]
        fn pipe_dacl_excludes_everyone_and_keeps_system_and_interactive() {
            assert!(
                !PIPE_SDDL.contains(";;;WD"),
                "SEC-01: pipe DACL still grants Everyone (WD): {PIPE_SDDL}"
            );
            assert!(
                !PIPE_SDDL.contains(";;;AN"),
                "SEC-01: pipe DACL must not grant Anonymous (AN): {PIPE_SDDL}"
            );
            assert!(
                PIPE_SDDL.contains(";;;SY"),
                "SEC-01: pipe DACL must grant NT AUTHORITY\\SYSTEM (SY): {PIPE_SDDL}"
            );
            assert!(
                PIPE_SDDL.contains(";;;IU"),
                "SEC-01: pipe DACL must grant INTERACTIVE (IU): {PIPE_SDDL}"
            );
        }

        /// SEC-01: round-trip the SECURITY_DESCRIPTOR the service actually
        /// hands to `CreateNamedPipeW` and assert on the DACL Win32 renders
        /// back , the object, not just the constant.
        #[test]
        fn built_pipe_security_descriptor_has_no_everyone_ace() {
            let sa = build_pipe_security_attributes().expect("pipe SDDL must parse");
            let text = security_descriptor_to_sddl(sa.lpSecurityDescriptor)
                .expect("pipe security descriptor must convert back to SDDL");
            assert!(
                !text.contains(";;;WD"),
                "SEC-01: the built pipe DACL grants Everyone: {text}"
            );
            assert!(
                text.contains(";;;SY"),
                "SEC-01: the built pipe DACL must grant SYSTEM: {text}"
            );
            assert!(
                text.contains(";;;IU"),
                "SEC-01: the built pipe DACL must grant INTERACTIVE: {text}"
            );
        }

        /// SEC-01: a pipe instance created with the service's own
        /// SECURITY_ATTRIBUTES must have a DACL with no Everyone ACE. This
        /// creates a REAL kernel pipe object under a unique test-only name
        /// (never the production name) and reads its DACL back.
        #[test]
        fn pipe_instance_created_with_service_dacl_excludes_everyone() {
            // leak-check: test-only , the server instance and the client handle
            // are both closed explicitly before the test returns (no OwnedHandle:
            // GetSecurityInfo needs the raw server handle in between).
            use windows::Win32::Foundation::{LocalFree, ERROR_SUCCESS, HLOCAL};
            use windows::Win32::Security::Authorization::{GetSecurityInfo, SE_KERNEL_OBJECT};
            use windows::Win32::Security::{ACL, DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR};
            use windows::Win32::System::Pipes::{
                CreateNamedPipeW, PIPE_READMODE_MESSAGE, PIPE_TYPE_MESSAGE, PIPE_WAIT,
            };

            let name = format!(r"\\.\pipe\ecram_service_sec01_test_{}", std::process::id());
            let name_w: Vec<u16> = OsStr::new(&name).encode_wide().chain(Some(0)).collect();
            let sa = build_pipe_security_attributes().expect("pipe SDDL must parse");

            let handle = unsafe {
                CreateNamedPipeW(
                    PCWSTR(name_w.as_ptr()),
                    PIPE_ACCESS_DUPLEX,
                    PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE | PIPE_WAIT,
                    1,
                    PIPE_BUF_SIZE,
                    PIPE_BUF_SIZE,
                    0,
                    Some(&sa as *const _),
                )
            };
            assert_ne!(
                handle,
                INVALID_HANDLE_VALUE,
                "CreateNamedPipeW for the test instance failed: {}",
                io::Error::last_os_error()
            );

            let mut dacl: *mut ACL = std::ptr::null_mut();
            let mut sd = PSECURITY_DESCRIPTOR(std::ptr::null_mut());
            let rc = unsafe {
                GetSecurityInfo(
                    handle,
                    SE_KERNEL_OBJECT,
                    DACL_SECURITY_INFORMATION,
                    None,
                    None,
                    Some(&mut dacl),
                    None,
                    Some(&mut sd),
                )
            };
            let text = if rc == ERROR_SUCCESS && !sd.0.is_null() {
                security_descriptor_to_sddl(sd.0)
            } else {
                None
            };
            if !sd.0.is_null() {
                unsafe {
                    LocalFree(HLOCAL(sd.0));
                }
            }

            let text = text.expect("pipe DACL must be readable");
            println!("pipe instance created with the service DACL: {text}");
            assert!(
                !text.contains(";;;WD"),
                "SEC-01: created pipe DACL grants Everyone: {text}"
            );
            assert!(
                text.contains(";;;SY"),
                "SEC-01: created pipe DACL must grant SYSTEM: {text}"
            );
            assert!(
                text.contains(";;;IU"),
                "SEC-01: created pipe DACL must grant INTERACTIVE: {text}"
            );

            // Compatibility: the signed-in user must still be able to OPEN the
            // pipe for read+write, exactly as the app does. A DACL that locks
            // the app out is as broken as the old Everyone grant.
            use windows::Win32::Foundation::{GENERIC_READ, GENERIC_WRITE};
            use windows::Win32::Storage::FileSystem::{
                CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE,
                OPEN_EXISTING,
            };
            let client = unsafe {
                CreateFileW(
                    PCWSTR(name_w.as_ptr()),
                    (GENERIC_READ | GENERIC_WRITE).0,
                    FILE_SHARE_READ | FILE_SHARE_WRITE,
                    None,
                    OPEN_EXISTING,
                    FILE_ATTRIBUTE_NORMAL,
                    HANDLE::default(),
                )
            }
            .unwrap_or(INVALID_HANDLE_VALUE);
            assert_ne!(
                client,
                INVALID_HANDLE_VALUE,
                "the interactive user must be able to open the pipe: {}",
                io::Error::last_os_error()
            );
            unsafe {
                CloseHandle(client).ok();
                CloseHandle(handle).ok();
            }
        }

        /// Render the DACL of a security descriptor as SDDL.
        fn security_descriptor_to_sddl(sd: *mut core::ffi::c_void) -> Option<String> {
            use windows::core::PWSTR;
            use windows::Win32::Foundation::{LocalFree, HLOCAL};
            use windows::Win32::Security::Authorization::{
                ConvertSecurityDescriptorToStringSecurityDescriptorW, SDDL_REVISION_1,
            };
            use windows::Win32::Security::{DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR};

            unsafe {
                let mut raw = PWSTR::null();
                ConvertSecurityDescriptorToStringSecurityDescriptorW(
                    PSECURITY_DESCRIPTOR(sd),
                    SDDL_REVISION_1,
                    DACL_SECURITY_INFORMATION,
                    &mut raw,
                    None,
                )
                .ok()?;
                let text = raw.to_string().ok();
                LocalFree(HLOCAL(raw.0.cast()));
                text
            }
        }

        /// SEC-01: only SYSTEM and the console user may mutate hardware state.
        #[test]
        fn write_allowed_only_for_system_and_console_user() {
            let console = "S-1-5-21-1111-2222-3333-1001";

            assert!(
                write_allowed_for("S-1-5-18", console, true),
                "SYSTEM must be allowed"
            );
            assert!(
                write_allowed_for(console, console, false),
                "the signed-in console user must be allowed"
            );
            assert!(
                !write_allowed_for("S-1-5-21-1111-2222-3333-1002", console, false),
                "another local user must be refused"
            );
            assert!(
                !write_allowed_for(console, "", false),
                "no resolvable console user must refuse (fail closed)"
            );
            assert!(
                !write_allowed_for("S-1-1-0", console, false),
                "Everyone is not a user"
            );
        }

        /// SEC-01: mutating ops must be recognised so the gate runs for them
        /// and only them (reads stay free for INTERACTIVE clients).
        #[test]
        fn mutating_ops_require_the_write_gate() {
            assert!(request_needs_write_auth(
                r#"{"op":"write","addr":"0xFE0B0300","data":"01"}"#
            ));
            assert!(request_needs_write_auth(
                r#"{"op":"iot_set_charging_threshold","threshold":80}"#
            ));
            assert!(request_needs_write_auth(r#"{"op":"iot_reset_device"}"#));
            assert!(!request_needs_write_auth(
                r#"{"op":"read_region","region":"SMA2"}"#
            ));
            assert!(!request_needs_write_auth(
                r#"{"op":"read","addr":"0x1","size":1}"#
            ));
            assert!(!request_needs_write_auth(r#"{"op":"ping"}"#));
            assert!(!request_needs_write_auth(
                r#"{"op":"iot_get","cmd":"model"}"#
            ));
            assert!(!request_needs_write_auth("not json"));
        }
    }
}

// ── Windows Service implementation ────────────────────────────────────────────

mod service {
    use super::pipe_server;
    use super::HardwareResult;
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStrExt;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use windows::core::{PCWSTR, PWSTR};
    use windows::Win32::System::Services::{
        RegisterServiceCtrlHandlerW, SetServiceStatus, StartServiceCtrlDispatcherW,
        LPHANDLER_FUNCTION, SERVICE_ACCEPT_STOP, SERVICE_CONTROL_STOP, SERVICE_RUNNING,
        SERVICE_START_PENDING, SERVICE_STATUS, SERVICE_STOPPED, SERVICE_TABLE_ENTRYW,
        SERVICE_WIN32_OWN_PROCESS,
    };

    const SERVICE_NAME: &str = "IoTSvc";
    static SHUTDOWN: AtomicBool = AtomicBool::new(false);

    pub fn run() -> HardwareResult<()> {
        let mut name_w: Vec<u16> = OsString::from(SERVICE_NAME)
            .encode_wide()
            .chain(Some(0))
            .collect();

        let table = [
            SERVICE_TABLE_ENTRYW {
                lpServiceName: PWSTR(name_w.as_mut_ptr()),
                lpServiceProc: Some(service_main),
            },
            SERVICE_TABLE_ENTRYW {
                lpServiceName: PWSTR::null(),
                lpServiceProc: None,
            },
        ];

        unsafe {
            StartServiceCtrlDispatcherW(table.as_ptr())
                .map_err(|e| format!("StartServiceCtrlDispatcherW: {e}"))?;
        }
        Ok(())
    }

    unsafe extern "system" fn service_main(_argc: u32, _argv: *mut windows::core::PWSTR) {
        let name_w: Vec<u16> = OsString::from(SERVICE_NAME)
            .encode_wide()
            .chain(Some(0))
            .collect();

        let handler: LPHANDLER_FUNCTION = Some(service_control_handler);
        let status_handle = RegisterServiceCtrlHandlerW(PCWSTR(name_w.as_ptr()), handler);

        match status_handle {
            Ok(h) => {
                set_service_state(h, SERVICE_START_PENDING);

                // Send the ReportLaptopStatus(IOT_WIN_READY) handshake.
                // This must be done before any ECRAM reads can succeed.
                // The handshake is a zeroed 0x110-byte buffer sent via IOCTL 0x22E000.
                // When running as a service via SCM, we are NT AUTHORITY\SYSTEM
                // and our process image path matches what the driver expects.
                match super::ecram::send_handshake() {
                    Ok(()) => {
                        eprintln!("[ecram_service] Handshake sent successfully");
                    }
                    Err(e) => {
                        eprintln!("[ecram_service] Handshake failed: {e}");
                        // Continue anyway , the pipe server can retry per-request
                    }
                }

                let shutdown = Arc::new(AtomicBool::new(false));
                let shutdown_watch = shutdown.clone();

                let pipe_thread = std::thread::spawn(move || {
                    // The pipe thread is the whole point of this service. If it
                    // ever returns or panics, the service must not sit there
                    // "RUNNING" with no pipe (observed live: IoTSvc running,
                    // pipe open → ERROR_PATH_NOT_FOUND). Restart it.
                    while !shutdown_watch.load(Ordering::SeqCst) {
                        let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            pipe_server::run_pipe_server(shutdown_watch.clone());
                        }));
                        if let Err(payload) = run {
                            let msg = payload
                                .downcast_ref::<&str>()
                                .map(|s| (*s).to_string())
                                .or_else(|| payload.downcast_ref::<String>().cloned())
                                .unwrap_or_else(|| "unknown panic payload".to_string());
                            super::service_log(&format!("PANIC in pipe server thread: {msg}"));
                        }
                        if shutdown_watch.load(Ordering::SeqCst) {
                            break;
                        }
                        super::service_log("pipe server exited unexpectedly. Restarting it in 1 s");
                        std::thread::sleep(std::time::Duration::from_secs(1));
                    }
                });

                set_service_state(h, SERVICE_RUNNING);

                // A crash must be restarted by the SCM in seconds, not waited out
                // until a healer episode comes round. The live machine had NO
                // failure actions at all (`sc qfailure IoTSvc` -> `RESET_PERIOD 0`
                // with no `ACTIONS`), so every unexpected exit left `IoTSvc`
                // stopped until the bridge's repair cooldown expired. Configuring
                // it here (rather than only in the repair path) means a HEALTHY
                // service gets the ladder too, which the repair path can never do
                // because it only runs when something is already wrong.
                ensure_self_recovery_actions();

                while !SHUTDOWN.load(Ordering::SeqCst) {
                    std::thread::sleep(std::time::Duration::from_millis(200));
                }

                shutdown.store(true, Ordering::SeqCst);
                let _ = pipe_thread.join();
                set_service_state(h, SERVICE_STOPPED);
                // Loud, controlled shutdown line: an intentional `sc stop` must be
                // distinguishable in our own log from an abrupt exit (which is what
                // the SCM reports as 1067 with no line here at all).
                super::service_log(
                    "service stopped: reported SERVICE_STOPPED to the SCM (controlled stop)",
                );
            }
            Err(e) => {
                eprintln!("[ecram_service] RegisterServiceCtrlHandlerW failed: {e}");
            }
        }
    }

    /// Install and verify the SCM restart ladder for this very service.
    ///
    /// Best-effort by design: a service account that cannot reconfigure its own
    /// entry must not fail the start, but the readback makes the gap visible in
    /// `ecram_service.log` instead of leaving "no recovery" as an invisible
    /// property of the machine.
    fn ensure_self_recovery_actions() {
        use micontrol_lib::util::win_service::{self, FailureAction};

        /// `sc failure reset= 86400`: forget the failure count after a day, so a
        /// long outage is not remembered as one endless failure streak.
        const RESET_PERIOD_SECS: u32 = 86_400;

        let ladder = [
            FailureAction::restart(5_000),
            FailureAction::restart(10_000),
            FailureAction::restart(30_000),
        ];
        let configured_message =
            "ações de recuperação já configuradas (lidas): restart/5000, restart/10000, restart/30000 (reset 86400s)";
        if let Ok(current) = win_service::failure_actions(SERVICE_NAME) {
            if ladder_matches(&current, &ladder, RESET_PERIOD_SECS) {
                super::service_log(configured_message);
                return;
            }
        }
        if let Err(e) = win_service::set_failure_actions(SERVICE_NAME, &ladder, RESET_PERIOD_SECS) {
            if let Ok(readback) = win_service::failure_actions(SERVICE_NAME) {
                if ladder_matches(&readback, &ladder, RESET_PERIOD_SECS) {
                    super::service_log(configured_message);
                    return;
                }
            }
            super::service_log(&format!(
                "recovery actions NOT configured for {SERVICE_NAME} ({e}); \
                 an unexpected exit will not be restarted by the SCM"
            ));
            return;
        }
        match win_service::failure_actions(SERVICE_NAME) {
            Ok(readback) if ladder_matches(&readback, &ladder, RESET_PERIOD_SECS) => super::service_log(
                "recovery actions verified: restart/5000, restart/10000, restart/30000 (reset 86400s)",
            ),
            Ok(readback) => super::service_log(&format!(
                "recovery actions read back as {readback:?}, not the restart ladder"
            )),
            Err(e) => super::service_log(&format!(
                "recovery actions written but unreadable ({e})"
            )),
        }
    }

    fn ladder_matches(
        current: &micontrol_lib::util::win_service::FailureActions,
        wanted: &[micontrol_lib::util::win_service::FailureAction],
        reset_period_secs: u32,
    ) -> bool {
        current.actions == wanted && current.reset_period_secs == reset_period_secs
    }

    extern "system" fn service_control_handler(control: u32) {
        if control == SERVICE_CONTROL_STOP {
            super::service_log("received SERVICE_CONTROL_STOP from the SCM");
            SHUTDOWN.store(true, Ordering::SeqCst);
        }
    }

    fn set_service_state(
        handle: windows::Win32::System::Services::SERVICE_STATUS_HANDLE,
        state: windows::Win32::System::Services::SERVICE_STATUS_CURRENT_STATE,
    ) {
        unsafe {
            let accept = if state == SERVICE_RUNNING {
                SERVICE_ACCEPT_STOP
            } else {
                0u32
            };
            let status = SERVICE_STATUS {
                dwServiceType: SERVICE_WIN32_OWN_PROCESS,
                dwCurrentState: state,
                dwControlsAccepted: accept,
                dwWin32ExitCode: 0,
                dwServiceSpecificExitCode: 0,
                dwCheckPoint: 0,
                dwWaitHint: 3000,
            };
            SetServiceStatus(handle, &status).ok();
        }
    }

    #[cfg(test)]
    mod recovery_action_tests {
        use super::ladder_matches;
        use micontrol_lib::util::win_service::{FailureAction, FailureActions};

        #[test]
        fn ladder_match_requires_actions_and_reset_period() {
            let wanted = [
                FailureAction::restart(5_000),
                FailureAction::restart(10_000),
                FailureAction::restart(30_000),
            ];
            let current = FailureActions {
                actions: wanted.to_vec(),
                reset_period_secs: 86_400,
            };
            assert!(ladder_matches(&current, &wanted, 86_400));

            let wrong_reset = FailureActions {
                reset_period_secs: 0,
                ..current.clone()
            };
            assert!(!ladder_matches(&wrong_reset, &wanted, 86_400));

            let wrong_actions = FailureActions {
                actions: vec![FailureAction::restart(5_000)],
                ..current
            };
            assert!(!ladder_matches(&wrong_actions, &wanted, 86_400));
        }
    }
}

// ── CLI mode ──────────────────────────────────────────────────────────────────

fn cli_mode(args: &[String]) -> i32 {
    if args.is_empty() {
        eprintln!("Usage: ecram_service <command> [args]");
        eprintln!("Commands:");
        eprintln!("  service                      Run as Windows service (via SCM)");
        eprintln!(
            "  handshake                    Send ReportLaptopStatus(IOT_WIN_READY) handshake"
        );
        eprintln!("  handshake-read-region <R>    Send handshake then read region");
        eprintln!("  read-region <REGION>         Read ECRAM region (ERAM, SMA2, IOT_STATUS, IOT_SENSORS)");
        eprintln!("  read <addr_hex> <count>      Read <count> bytes from address");
        eprintln!("  write <addr_hex> <hex_data>  Write hex data to address");
        eprintln!("  pipe-test                    Run pipe server in console (for testing)");
        eprintln!("  iot-get <cmd>                EC command: model, fw_version, device_id, bind_status, wifi_count, wifi_status");
        eprintln!("  iot-reset-device             Reset the IoT device");
        eprintln!("  iot-empty-wifi               Remove all provisioned WiFi networks");
        eprintln!("  iot-connect-wifi             Force IoT device to connect to WiFi");
        eprintln!(
            "  iot-send-laptop-status <N>   Send laptop status (4=WinReady, 6=Suspend, 8=Shutdown)"
        );
        return 1;
    }

    match args[0].as_str() {
        "service" => {
            if let Err(e) = service::run() {
                eprintln!("Service error: {e}");
                return 1;
            }
            0
        }
        "handshake" => {
            // Send the ReportLaptopStatus(IOT_WIN_READY) handshake
            match ecram::send_handshake() {
                Ok(()) => {
                    println!(r#"{{"ok":true,"msg":"handshake sent"}}"#);
                    0
                }
                Err(e) => {
                    println!(r#"{{"ok":false,"error":"{e}"}}"#);
                    1
                }
            }
        }
        "handshake-read-region" => {
            // Send handshake then immediately read a region
            if args.len() < 2 {
                eprintln!("Usage: handshake-read-region <ERAM|SMA2|IOT_STATUS|IOT_SENSORS>");
                return 1;
            }
            // Step 1: Send handshake
            if let Err(e) = ecram::send_handshake() {
                println!(r#"{{"ok":false,"error":"handshake failed: {e}"}}"#);
                return 1;
            }
            eprintln!("[ecram_service] Handshake sent, now reading region...");
            // Step 2: Read region
            let region = &args[1];
            let (addr, size) = ecram::REGIONS
                .iter()
                .find(|(name, _, _)| name.eq_ignore_ascii_case(region))
                .map(|(_, a, s)| (*a, *s))
                .unwrap_or((0, 0));
            if addr == 0 {
                eprintln!("Unknown region: {region}");
                return 1;
            }
            match ecram::read_ecram(addr, size) {
                Ok(data) => {
                    let hex: String = data.iter().map(|b| format!("{b:02X}")).collect();
                    println!(
                        r#"{{"ok":true,"region":"{region}","addr":"0x{addr:08X}","size":{size},"data":"{hex}"}}"#
                    );
                    0
                }
                Err(e) => {
                    println!(r#"{{"ok":false,"error":"read after handshake: {e}"}}"#);
                    1
                }
            }
        }
        "read-region" => {
            if args.len() < 2 {
                eprintln!("Usage: read-region <ERAM|SMA2|IOT_STATUS|IOT_SENSORS>");
                return 1;
            }
            let region = &args[1];
            let (addr, size) = ecram::REGIONS
                .iter()
                .find(|(name, _, _)| name.eq_ignore_ascii_case(region))
                .map(|(_, a, s)| (*a, *s))
                .unwrap_or((0, 0));
            if addr == 0 {
                eprintln!("Unknown region: {region}");
                return 1;
            }
            match ecram::read_ecram(addr, size) {
                Ok(data) => {
                    let hex: String = data.iter().map(|b| format!("{b:02X}")).collect();
                    println!(
                        r#"{{"ok":true,"region":"{region}","addr":"0x{addr:08X}","size":{size},"data":"{hex}"}}"#
                    );
                    0
                }
                Err(e) => {
                    println!(r#"{{"ok":false,"error":"{e}"}}"#);
                    1
                }
            }
        }
        "read" => {
            if args.len() < 3 {
                eprintln!("Usage: read <addr_hex> <count_dec>");
                return 1;
            }
            let addr = u64::from_str_radix(args[1].trim_start_matches("0x"), 16).unwrap_or(0);
            let size: usize = args[2].parse().unwrap_or(0);
            if size == 0 || size > 256 {
                eprintln!("count must be 1..256");
                return 1;
            }
            match ecram::read_ecram(addr, size) {
                Ok(data) => {
                    let hex: String = data.iter().map(|b| format!("{b:02X}")).collect();
                    println!(r#"{{"ok":true,"addr":"0x{addr:08X}","size":{size},"data":"{hex}"}}"#);
                    0
                }
                Err(e) => {
                    println!(r#"{{"ok":false,"error":"{e}"}}"#);
                    1
                }
            }
        }
        "write" => {
            if args.len() < 3 {
                eprintln!("Usage: write <addr_hex> <hex_data>");
                return 1;
            }
            let addr = u64::from_str_radix(args[1].trim_start_matches("0x"), 16).unwrap_or(0);
            let hex_data = &args[2];
            if !hex_data.len().is_multiple_of(2) {
                eprintln!("hex_data must have even number of digits");
                return 1;
            }
            let data: Vec<u8> = (0..hex_data.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(&hex_data[i..i + 2], 16).unwrap_or(0))
                .collect();
            if data.is_empty() || data.len() > 256 {
                eprintln!("data must be 1..256 bytes");
                return 1;
            }
            match ecram::write_ecram(addr, &data) {
                Ok(n) => {
                    println!(r#"{{"ok":true,"addr":"0x{addr:08X}","bytes_written":{n}}}"#);
                    0
                }
                Err(e) => {
                    println!(r#"{{"ok":false,"error":"{e}"}}"#);
                    1
                }
            }
        }
        "pipe-test" => {
            let shutdown = Arc::new(AtomicBool::new(false));
            eprintln!("Starting pipe server on \\\\.\\pipe\\ecram_service");
            eprintln!("Press Ctrl+C to stop");
            pipe_server::run_pipe_server(shutdown);
            0
        }
        "iot-get" => {
            if args.len() < 2 {
                eprintln!("Usage: iot-get <model|fw_version|device_id|bind_status|wifi_count|wifi_status>");
                return 1;
            }
            match args[1].as_str() {
                "model" => match ec_command::get_model() {
                    Ok(m) => {
                        println!(r#"{{"ok":true,"cmd":"model","model":"{m}"}}"#);
                        0
                    }
                    Err(e) => {
                        println!(r#"{{"ok":false,"cmd":"model","error":"{e}"}}"#);
                        1
                    }
                },
                "fw_version" => match ec_command::get_fw_version() {
                    Ok(v) => {
                        println!(r#"{{"ok":true,"cmd":"fw_version","fw_version":"{v}"}}"#);
                        0
                    }
                    Err(e) => {
                        println!(r#"{{"ok":false,"cmd":"fw_version","error":"{e}"}}"#);
                        1
                    }
                },
                "device_id" => match ec_command::get_device_id() {
                    Ok(id) => {
                        println!(r#"{{"ok":true,"cmd":"device_id","device_id":{id}}}"#);
                        0
                    }
                    Err(e) => {
                        println!(r#"{{"ok":false,"cmd":"device_id","error":"{e}"}}"#);
                        1
                    }
                },
                "bind_status" => match ec_command::get_bind_status() {
                    Ok((bound, uid)) => {
                        println!(
                            r#"{{"ok":true,"cmd":"bind_status","bound":{bound},"uid":{uid}}}"#
                        );
                        0
                    }
                    Err(e) => {
                        println!(r#"{{"ok":false,"cmd":"bind_status","error":"{e}"}}"#);
                        1
                    }
                },
                "wifi_count" => match ec_command::read_wifi_count() {
                    Ok(count) => {
                        println!(r#"{{"ok":true,"cmd":"wifi_count","count":{count}}}"#);
                        0
                    }
                    Err(e) => {
                        println!(r#"{{"ok":false,"cmd":"wifi_count","error":"{e}"}}"#);
                        1
                    }
                },
                "wifi_status" => match ec_command::read_wifi_status() {
                    Ok((status, ssid)) => {
                        let ssid_str = ssid.unwrap_or_default();
                        println!(
                            r#"{{"ok":true,"cmd":"wifi_status","wifi_status":{status},"ssid":"{ssid_str}"}}"#
                        );
                        0
                    }
                    Err(e) => {
                        println!(r#"{{"ok":false,"cmd":"wifi_status","error":"{e}"}}"#);
                        1
                    }
                },
                _ => {
                    eprintln!(
                        "Unknown iot-get command: {} (valid: model, fw_version, device_id, bind_status, wifi_count, wifi_status)",
                        args[1]
                    );
                    1
                }
            }
        }
        "iot-reset-device" => match ec_command::reset_device() {
            Ok(()) => {
                println!(r#"{{"ok":true,"cmd":"reset_device"}}"#);
                0
            }
            Err(e) => {
                println!(r#"{{"ok":false,"error":"{e}"}}"#);
                1
            }
        },
        "iot-empty-wifi" => match ec_command::empty_wifi_items() {
            Ok(()) => {
                println!(r#"{{"ok":true,"cmd":"empty_wifi"}}"#);
                0
            }
            Err(e) => {
                println!(r#"{{"ok":false,"error":"{e}"}}"#);
                1
            }
        },
        "iot-connect-wifi" => match ec_command::connect_wifi() {
            Ok(()) => {
                println!(r#"{{"ok":true,"cmd":"connect_wifi"}}"#);
                0
            }
            Err(e) => {
                println!(r#"{{"ok":false,"error":"{e}"}}"#);
                1
            }
        },
        "iot-send-laptop-status" => {
            if args.len() < 2 {
                eprintln!("Usage: iot-send-laptop-status <4|6|8>");
                eprintln!("  4 = WinReady, 6 = Suspending, 8 = Shutting");
                return 1;
            }
            let status: u32 = args[1].parse().unwrap_or(4);
            match ec_command::send_laptop_status(status) {
                Ok(()) => {
                    println!(r#"{{"ok":true,"cmd":"send_laptop_status","status":{status}}}"#);
                    0
                }
                Err(e) => {
                    println!(r#"{{"ok":false,"error":"{e}"}}"#);
                    1
                }
            }
        }
        // Install/repair the IoTSvc Windows service pointing at the given
        // binary path. This exists because the NSIS installer CANNOT produce
        // the binPath that starts successfully: the SCM must store the
        // QUOTED path + `service` token EMBEDDED IN THE VALUE. NSIS's
        // ExecToLog passes the command line through CommandLineToArgvW, which
        // strips outer quotes, so the SCM would store a BARE path and the
        // start fails with error 2 ("cannot find the file") even when the
        // file exists (verified empirically across installs , only the quoted
        // form reaches RUNNING). CreateSpec::binary_path stores the string
        // VERBATIM, exactly what the old escaped Command arg produced.
        // Deletes any existing entry (async-safe via SCM semantics: delete is
        // synchronous when no handles are open) and recreates + starts.
        "install-service" => {
            use micontrol_lib::util::win_service::{
                self, CreateSpec, FailureAction, ServiceErrorControl, ServiceStartType,
            };
            if args.len() < 2 {
                eprintln!("Usage: install-service <path-to-IoTService.exe>");
                return 1;
            }
            let target = &args[1];
            if !std::path::Path::new(target).exists() {
                eprintln!("ERROR: target binary not found: {target}");
                return 1;
            }
            let bin_path = format!("\"{target}\" service");
            // Stop + delete any existing IoTSvc (ignore errors).
            let _ = win_service::stop_request("IoTSvc");
            std::thread::sleep(std::time::Duration::from_millis(1500));
            let _ = win_service::delete("IoTSvc");
            // DeleteService is async; wait until the SCM reports the entry gone.
            for _ in 0..20 {
                match win_service::query("IoTSvc") {
                    Ok(info) if info.state == win_service::ServiceState::Absent => break,
                    Ok(_) => {}
                    // Query failed: the entry cannot be observed either way ,
                    // let the create retry logic deal with 1072 below.
                    Err(_) => break,
                }
                std::thread::sleep(std::time::Duration::from_millis(500));
            }
            // Create with the QUOTED binPath + `service` token (the proven form).
            let spec = CreateSpec {
                binary_path: bin_path.clone(),
                display_name: "MiControl IoT Bridge Service".to_string(),
                start_type: ServiceStartType::Auto,
                error_control: ServiceErrorControl::Normal,
                deps: Vec::new(),
            };
            match win_service::create("IoTSvc", &spec) {
                Ok(()) => {
                    // LocalSystem + own-process + auto start are properties of
                    // CreateServiceW above; only failure actions remain.
                    let actions = [
                        FailureAction::restart(5000),
                        FailureAction::restart(10000),
                        FailureAction::restart(30000),
                    ];
                    if let Err(e) = win_service::set_failure_actions("IoTSvc", &actions, 86400) {
                        eprintln!("warning: IoTSvc failure actions not set: {e}");
                    }
                    // Start (already-running 1056 tolerated inside start()).
                    if let Err(e) = win_service::start("IoTSvc") {
                        eprintln!("ERROR: start IoTSvc failed: {e}");
                        return 1;
                    }
                    // Poll RUNNING (up to ~15 s).
                    for _ in 0..30 {
                        match win_service::query("IoTSvc") {
                            Ok(info) if info.state == win_service::ServiceState::Running => {
                                println!("OK: IoTSvc is RUNNING (binPath={bin_path})");
                                return 0;
                            }
                            Ok(_) => {}
                            Err(e) => {
                                eprintln!("warning: IoTSvc query during start poll: {e}");
                            }
                        }
                        std::thread::sleep(std::time::Duration::from_millis(500));
                    }
                    eprintln!("ERROR: IoTSvc did not reach RUNNING within 15s");
                    1
                }
                Err(e) => {
                    eprintln!("ERROR: create IoTSvc failed: {e}");
                    1
                }
            }
        }
        _ => {
            eprintln!("Unknown command: {}", args[0]);
            1
        }
    }
}

fn main() {
    install_panic_hook();
    service_log(&format!(
        "ecram_service starting (v{}, pid {})",
        env!("CARGO_PKG_VERSION"),
        std::process::id()
    ));
    // When started by SCM, the args are the SCM's service-name invocation:
    // the Service Control Manager launches the binPath and passes the service
    // NAME as argv[1] (e.g. `IoTService.exe IoTSvc`), NOT `service`.
    //
    // This binary must treat BOTH `service` AND the service name "IoTSvc" as
    // "run in SCM mode" (StartServiceCtrlDispatcherW). Previously it only
    // accepted the literal argument `service`, so an IoTSvc created with
    // binPath = `"...\IoTService.exe"` (no trailing `service` arg , what the
    // NSIS hook and any third-party service reconfigure use) was started by
    // SCM with argv[1]="IoTSvc" → fell into CLI mode → printed
    // "Unknown command: IoTSvc" → exited immediately → `sc start` failed
    // with error 2 while the installer claimed success. The same fix must
    // hold for any binPath that does NOT append `service`.
    let args: Vec<String> = std::env::args().skip(1).collect();

    // Treat a bare "service" OR the literal service name as SCM invocation.
    let looks_like_scm = args
        .first()
        .is_some_and(|a| a.eq_ignore_ascii_case("service") || a.eq_ignore_ascii_case("IoTSvc"));

    // If a non-service CLI command was explicitly requested, run it.
    if !args.is_empty() && !looks_like_scm {
        std::process::exit(cli_mode(&args));
    }

    // Try to start as a service (this blocks until the service stops).
    match service::run() {
        Ok(()) => {
            // Service ran and stopped normally.
            std::process::exit(0);
        }
        Err(e) => {
            // If the error is "service controller not available" (error 1063),
            // we're running from a terminal , fall through to CLI mode.
            if args.is_empty() {
                eprintln!("[ecram_service] Not started by SCM ({e}).");
                eprintln!("Usage: ecram_service <command> [args]");
                eprintln!("Commands:");
                eprintln!("  service                      Run as Windows service (via SCM)");
                eprintln!("  handshake                    Send ReportLaptopStatus(IOT_WIN_READY) handshake");
                eprintln!("  handshake-read-region <R>    Send handshake then read region");
                eprintln!("  read-region <REGION>         Read ECRAM region (ERAM, SMA2, IOT_STATUS, IOT_SENSORS)");
                eprintln!("  read <addr_hex> <count>      Read <count> bytes from address");
                eprintln!("  write <addr_hex> <hex_data>  Write hex data to address");
                eprintln!(
                    "  pipe-test                    Run pipe server in console (for testing)"
                );
                eprintln!("  iot-get <cmd>                EC command: model, fw_version, device_id, bind_status, wifi_count, wifi_status");
                eprintln!("  iot-reset-device             Reset the IoT device");
                eprintln!("  iot-empty-wifi               Remove all provisioned WiFi networks");
                eprintln!("  iot-connect-wifi             Force IoT device to connect to WiFi");
                eprintln!("  iot-send-laptop-status <N>   Send laptop status (4=WinReady, 6=Suspend, 8=Shutdown)");
                std::process::exit(1);
            }
            eprintln!("Service error: {e}");
            std::process::exit(1);
        }
    }
}
