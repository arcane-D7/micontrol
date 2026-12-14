//! ECRAM (Embedded Controller RAM) reader via IoTDriver.sys.
//!
//! Communicates with the kernel driver through IOCTL codes to read
//! and write physical memory regions of the Embedded Controller.
//!
//! ═══════════════════════════════════════════════════════════════════════════
//! WORKING FORM , REVERSE ENGINEERING FINDINGS (DO NOT MODIFY)
//! ═══════════════════════════════════════════════════════════════════════════
//!
//! IoTDriver.sys Security Check (confirmed by RE + live testing):
//!   1. IoGetCurrentProcess() → gets calling process EPROCESS
//!   2. SeLocateProcessImageName() → gets full NT path of process image
//!   3. Resolves NT path to DOS path (iterates C: through Z: symbolic links)
//!   4. RtlPrefixUnicodeString → checks path starts with driver's DriverStore dir
//!   5. RtlCompareUnicodeString → checks filename == "IoTService.exe"
//!
//! IoTDriver.sys Allowed Physical Address Ranges (hardcoded at offset 0x140004370):
//!   Range 1: 0xFE0B0F00, size 0x80  (128 bytes) , IoTDriver status + sensors
//!   Range 2: 0xFE0B0AB8, size 0x08  (8 bytes)   , small status region
//!   Range 3: 0xFE0B0E00, size 0x100 (256 bytes) , ECRAM sensor block
//!
//! NOT ACCESSIBLE VIA IoTDriver (returns STATUS_ACCESS_DENIED 0xC0000022):
//!   ❌ ERAM (0xFE0B0300, 256 bytes) , contains ADPW, battery data
//!   ❌ SMA2 (0xFE0B0A00, 256 bytes)
//!   Note: AC adapter wattage (ADPW) IS available via WMI (ACPI WMAA method),
//!   not through the driver. See wmi_ec::read_adapter_power().
//!
//! Custom IoTService.exe (ecram_service.rs):
//!   - Named "IoTService.exe" and placed in DriverStore dir → passes security check
//!   - Provides named pipe IPC at \\.\pipe\ecram_service
//!   - Can read/write all 3 allowed ranges
//!   - CANNOT read ERAM/SMA2 (driver blocks these addresses)
//!
//! MiControl Strategy:
//!   - Most features work via WMI (MICommonInterface) , no IoTDriver needed
//!   - ECRAM sensor data available via custom IoTService.exe pipe
//!   - ERAM data (ADPW, battery details) NOT available through IoTDriver,
//!     but AC adapter wattage IS available via WMI (wmi_ec::read_adapter_power)
//!
//! ---------------------------------------------------------------------------

/// ECRAM (Embedded Controller RAM) reader via IoTDriver.sys
///
/// IoTDriver.sys exposes physical ECRAM memory via two IOCTL codes:
///   0x22E000 , READ:  input {phys_addr:u64, byte_count:u64, zeros[0x100]}
///                     output {zeros[0x10], data[byte_count], zeros[...]}
///   0x22E004 , WRITE: same layout, driver writes data into EC RAM
///
/// The driver device is enumerated with GUID {AB7924A1-3162-4010-B33B-837E87E25FBC}.
/// Access requires both an elevated process (SeTokenIsAdmin) AND the calling
/// process to be named "IoTService.exe" located in the DriverStore path.
///
/// Known physical memory regions (discovered via DSDT + IoTService.exe RE):
///   0xFE0B0300 [0x100 bytes] , ACPI ERAM (SystemMemory OperationRegion) , ❌ NOT ACCESSIBLE
///     Field map (subset of 219 total fields):
///       +0x80 bit0: ACIN  , AC adapter connected bit
///       +0x81:      ADPW  , AC adapter wattage (1 byte, in whole Watts, e.g. 65)
///       +0x8C:      BTCT  , Battery current (u16 LE, mA)
///       +0x8E:      BTPR  , Battery remaining capacity (u16 LE, mAh)
///       +0x90:      BTVT  , Battery voltage (u16 LE, mV)
///   0xFE0B0A00 [0x100 bytes] , ACPI SMA2 region , ❌ NOT ACCESSIBLE VIA IoTDriver
///   0xFE0B0F00 [8 bytes]     , IoTDriver status block , ✅ ACCESSIBLE (allowed range 1)
///   0xFE0B0F08 [0x78 bytes]  , IoTDevice state block , ✅ ACCESSIBLE (allowed range 1)
///   0xFE0B0E00 [0x100 bytes] , ECRAM sensor block , ✅ ACCESSIBLE (allowed range 3)
///
/// AC adapter wattage (ADPW) is at physical address 0xFE0B0381 (ERAM + 0x81).
/// Reading requires satisfying the IoTDriver security check (process name = IoTService.exe).
/// Even with the security check passed, ERAM (0xFE0B0300) is NOT in the driver's
/// allowed address ranges, so ADPW CANNOT be read through IoTDriver.
/// However, AC adapter wattage IS available via WMI (ACPI WMAA method) ,
/// see `wmi_ec::read_adapter_power()`. This is the primary path used by MiControl.
use crate::hw::errors::{HardwareError, HardwareResult, RegionBlockKind};
use anyhow::Context;
use std::path::PathBuf;
use std::sync::OnceLock;

/// Fallback physical base address of the ACPI ERAM region (SystemMemory at 0xFE0B0300, size 0x100).
/// Used when DSDT-based auto-discovery fails.
pub const ERAM_BASE_FALLBACK: u64 = 0xFE0B0300;
/// Backward-compatibility alias for `ERAM_BASE_FALLBACK`. External callers should
/// use `get_eram_base()` instead to benefit from DSDT auto-discovery.
/// Still used in test code for constructing test addresses.
#[allow(dead_code)]
pub const ERAM_BASE: u64 = ERAM_BASE_FALLBACK;
/// Size of the ACPI ERAM region.
pub const ERAM_SIZE: usize = 0x100;
/// Byte offset within ERAM of the ADPW field (AC adapter wattage, 1 byte, in whole Watts).
pub const ERAM_ADPW_OFFSET: usize = 0x81;

/// Physical base of the IoTDevice state block (WiFi/bind status , not power data).
pub const IOT_STATUS_BASE: u64 = 0xFE0B0F00;
/// Physical base of the ACPI SMA2 region.
pub const SMA2_BASE: u64 = 0xFE0B0A00;
/// Size of the SMA2 region.
pub const SMA2_SIZE: usize = 0x100;
/// Size of the 8-byte IoTDriver status block.
pub const IOT_STATUS_SIZE: usize = 0x08;
/// Physical address of the 0x78-byte IoTDevice state block.
pub const ECRAM_SENSOR_BLOCK: u64 = 0xFE0B0F08;
/// Size of the IoTDevice state block.
pub const ECRAM_SENSOR_SIZE: usize = 0x78;
/// IOCTL code for ECRAM read.
const IOCTL_ECRAM_READ: u32 = 0x22E000;
/// IOCTL code for ECRAM write.
const IOCTL_ECRAM_WRITE: u32 = 0x22E004;
/// IoT driver device interface GUID: {AB7924A1-3162-4010-B33B-837E87E25FBC}
#[cfg(windows)]
const IOT_GUID: windows::core::GUID = windows::core::GUID {
    data1: 0xAB7924A1,
    data2: 0x3162,
    data3: 0x4010,
    data4: [0xB3, 0x3B, 0x83, 0x7E, 0x87, 0xE2, 0x5F, 0xBC],
};

/// Maximum valid byte index within the ACPI ERAM region.
/// The ERAM is 0x100 bytes (indices 0x00..=0xFF).
///
/// Public API: exposed for external consumers that need to validate ERAM offsets.
#[allow(dead_code)]
pub const ECRAM_MAX_INDEX: usize = 0xFF;

/// Total IOCTL buffer size (driver requires exactly 0x110 bytes for both in and out).
const IOCTL_BUF_SIZE: usize = 0x110;

/// IOCTL buffer layout: matches the driver's expected input/output format.
///   Bytes  0–7:   physical_address (u64 LE)
///   Bytes  8–15:  byte_count (u64 LE)
///   Bytes 16–271: on input: zeros (padding); on output: EC data starting at byte 16
#[repr(C)]
struct EcramBuf {
    physical_address: u64,
    byte_count: u64,
    data: [u8; 0x100],
}

const _: () = {
    assert!(std::mem::size_of::<EcramBuf>() == IOCTL_BUF_SIZE);
};

// ── ERAM base address: DSDT auto-discovery with hardcoded fallback ──────────

/// Get the ERAM base address, trying DSDT-based auto-discovery first.
///
/// The result is cached in a `OnceLock` after the first successful discovery
/// or the first fallback, so repeated calls are cheap.
pub fn get_eram_base() -> u64 {
    static CACHED: OnceLock<u64> = OnceLock::new();
    *CACHED.get_or_init(|| {
        // Try DSDT-based discovery first
        if let Some(addr) = discover_eram_base_from_dsdt() {
            log::info!(
                target: "hw::ecram",
                "ERAM base address discovered from DSDT: 0x{addr:08X}",
            );
            return addr;
        }
        // Fall back to hardcoded address
        log::info!(
            target: "hw::ecram",
            "ERAM base address using hardcoded fallback: 0x{:08X}",
            ERAM_BASE_FALLBACK,
        );
        ERAM_BASE_FALLBACK
    })
}

/// Discover the ERAM base address from the ACPI DSDT table.
///
/// This reads the DSDT (Differentiated System Description Table) from the
/// Windows registry to find the EC (Embedded Controller) region base address.
/// If discovery fails, returns `None` , the caller should use the hardcoded
/// fallback.
fn discover_eram_base_from_dsdt() -> Option<u64> {
    log::info!(target: "hw::ecram", "Attempting DSDT-based ERAM address discovery...");

    // Try registry first
    if let Some(addr) = discover_from_registry() {
        log::info!(target: "hw::ecram", "ERAM address discovered from registry: 0x{addr:04X}");
        if validate_eram_address(addr as u64).is_ok() {
            return Some(addr as u64);
        }
        log::warn!(target: "hw::ecram", "ERAM address from registry failed validation: 0x{addr:04X}");
    }

    // Try WMI
    if let Some(addr) = discover_from_wmi() {
        log::info!(target: "hw::ecram", "ERAM address discovered from WMI: 0x{addr:04X}");
        if validate_eram_address(addr as u64).is_ok() {
            return Some(addr as u64);
        }
        log::warn!(target: "hw::ecram", "ERAM address from WMI failed validation: 0x{addr:04X}");
    }

    log::warn!(target: "hw::ecram", "DSDT-based ERAM discovery failed, using hardcoded fallback");
    None
}

/// Try to discover the ERAM base address from the Windows registry.
///
/// Queries `HKLM\HARDWARE\DESCRIPTION\System\BIOS` for an `ECBaseAddress`
/// REG_DWORD value. This key is populated by certain ACPI BIOS implementations
/// to expose the Embedded Controller region base I/O address.
fn discover_from_registry() -> Option<u32> {
    use windows::Win32::System::Registry::HKEY_LOCAL_MACHINE;

    let key = crate::util::registry::RegKeyGuard::open_read(
        HKEY_LOCAL_MACHINE,
        r"HARDWARE\DESCRIPTION\System\BIOS",
    )
    .ok()??;

    key.read_u32("ECBaseAddress").ok()?
}

/// Try to discover the ERAM base address from WMI.
///
/// Queries the ACPI BIOS via WMI to find the Embedded Controller device
/// (PNP0C09) and attempts to extract its I/O port base address from
/// the resource descriptor. Falls back to None gracefully if WMI is
/// unavailable or no matching device is found.
fn discover_from_wmi() -> Option<u32> {
    use std::collections::HashMap;

    log::debug!(target: "hw::ecram", "Attempting WMI-based ERAM discovery");

    // Query for the ACPI Embedded Controller device (PNP0C09)
    let results = crate::hw::wmi_cache::with_cimv2(|wmi| {
        let query = "SELECT * FROM Win32_PnPEntity WHERE PNPDeviceID LIKE '%PNP0C09%'";
        match wmi.raw_query::<HashMap<String, wmi::Variant>>(query) {
            Ok(r) => Ok(r),
            Err(e) => {
                log::debug!(target: "hw::ecram", "Win32_PnPEntity raw_query error: {e}");
                Err(anyhow::Error::from(e))
            }
        }
    });

    let entities = match results {
        Ok(entities) => entities,
        Err(e) => {
            log::debug!(target: "hw::ecram", "WMI connection failed: {e}");
            return None;
        }
    };

    if entities.is_empty() {
        log::debug!(target: "hw::ecram", "No ACPI EC device (PNP0C09) found via WMI");
        return None;
    }

    for entity in &entities {
        // Log the device ID for diagnostics
        if let Some(wmi::Variant::String(device_id)) = entity.get("DeviceID") {
            log::debug!(target: "hw::ecram", "Found ACPI EC device: {device_id}");
        }

        // The Win32_PnPEntity class does not directly expose I/O port resources,
        // but we can check the ConfigManagerErrorCode and Status to confirm
        // the device is active. The actual EC base address is typically found
        // in the ACPI DSDT table, not via WMI.
        //
        // On some systems, the EC base is exposed via the registry under
        // HKLM\HARDWARE\DESCRIPTION\System\BIOS (handled by discover_from_registry).
        // WMI discovery here serves as a confirmation that the EC device exists.
    }

    log::debug!(
        target: "hw::ecram",
        "WMI confirmed {} ACPI EC device(s) but I/O base not exposed via WMI; falling back to registry/hardcoded",
        entities.len()
    );
    None
}

/// Validate that an ERAM address is within the valid EC region range.
///
/// EC I/O regions on x86 are typically in the range 0x60–0xFF or 0x800–0xFFFF
/// for extended regions. Physical memory-mapped EC regions (like the known
/// 0xFE0B0300) are validated against a reasonable MMIO range.
fn validate_eram_address(addr: u64) -> HardwareResult<()> {
    // Two valid ranges: I/O space (0x60–0xFFFF) and MMIO high (> 0x80000000)
    let valid = (0x60..=0xFFFF).contains(&addr) || (0x8000_0000..=0xFFFF_FFFF).contains(&addr);
    if !valid {
        return Err(HardwareError::Ecram(format!(
            "ERAM address 0x{addr:08X} is out of valid range (expected I/O 0x60–0xFFFF or MMIO 0x80000000–0xFFFFFFFF)"
        )));
    }
    Ok(())
}

/// Read `byte_count` bytes from ECRAM at `phys_addr`.
///
/// Returns a `Vec<u8>` of length `byte_count` on success.
/// Requires the process to be running as administrator.
///
/// # Errors
/// Returns an error if the device cannot be opened (driver not loaded,
/// insufficient privileges) or if the IOCTL fails.
pub fn read_ecram(phys_addr: u64, byte_count: usize) -> HardwareResult<Vec<u8>> {
    if byte_count > 0x100 {
        return Err(HardwareError::Ecram(format!(
            "byte_count {byte_count} exceeds driver limit (0x100)"
        )));
    }

    #[cfg(windows)]
    {
        let device_path = find_iot_device_path()
            .context("IoT driver device not found (is IoTDriver.sys loaded?)")?;
        Ok(read_ecram_inner(&device_path, phys_addr, byte_count)?)
    }

    #[cfg(not(windows))]
    {
        let _ = (phys_addr, byte_count);
        return Err(HardwareError::Ecram(format!(
            "ECRAM read is only supported on Windows"
        )));
    }
}

/// Try to extract AC adapter input power (in milliwatts) from ECRAM.
///
/// Reads ADPW (byte +0x81 of the ACPI ERAM) via direct IoTDriver
/// IOCTL access.  Returns `None` if the driver is unavailable (not loaded,
/// insufficient privileges) or the ADPW value is outside the plausible range
/// (1–300 W).
pub fn try_get_ac_power_mw() -> Option<i32> {
    let eram = read_ecram(get_eram_base(), ERAM_SIZE).ok()?;
    let adpw = eram[ERAM_ADPW_OFFSET] as i32;
    if adpw > 0 && adpw <= 300 {
        Some(adpw * 1000)
    } else {
        None
    }
}

/// Return a hex dump string of all known ECRAM bytes for debugging.
/// Dumps both the ACPI ERAM (0xFE0B0300, 256 bytes, includes ADPW at +0x81)
/// and the IoTDevice state block (0xFE0B0F08, 0x78 bytes).
/// Format: "0xADDR: XX XX XX XX ..."
pub fn debug_ecram_hex() -> HardwareResult<String> {
    let eram_base = get_eram_base();
    let mut out = String::new();

    out.push_str(&format!(
        "=== ACPI ERAM (0x{eram_base:08X}, 256 bytes) ===\n"
    ));
    match read_ecram(eram_base, 0x100) {
        Ok(eram) => {
            for (i, chunk) in eram.chunks(16).enumerate() {
                let addr = eram_base + (i * 16) as u64;
                let hex: Vec<String> = chunk.iter().map(|b| format!("{b:02X}")).collect();
                out.push_str(&format!("0x{addr:08X}: {}\n", hex.join(" ")));
            }
            out.push_str(&format!(
                "ADPW (AC wattage) @ +0x81 = 0x{:02X} = {} W\n",
                eram[ERAM_ADPW_OFFSET], eram[ERAM_ADPW_OFFSET]
            ));
        }
        Err(e) => out.push_str(&format!("Error reading ERAM: {e}\n")),
    }

    out.push_str("\n=== IoTDevice state block (0xFE0B0F08, 0x78 bytes) ===\n");
    match read_ecram(ECRAM_SENSOR_BLOCK, ECRAM_SENSOR_SIZE) {
        Ok(blk) => {
            for (i, chunk) in blk.chunks(16).enumerate() {
                let addr = ECRAM_SENSOR_BLOCK + (i * 16) as u64;
                let hex: Vec<String> = chunk.iter().map(|b| format!("{b:02X}")).collect();
                out.push_str(&format!("0x{addr:08X}: {}\n", hex.join(" ")));
            }
        }
        Err(e) => out.push_str(&format!("Error reading IoTDevice block: {e}\n")),
    }

    Ok(out)
}

// ── Windows implementation ────────────────────────────────────────────────────

#[cfg(windows)]
fn find_iot_device_path() -> anyhow::Result<String> {
    use windows::Win32::Devices::DeviceAndDriverInstallation::{
        SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInterfaces, SetupDiGetClassDevsW,
        SetupDiGetDeviceInterfaceDetailW, DIGCF_DEVICEINTERFACE, DIGCF_PRESENT,
        SP_DEVICE_INTERFACE_DATA, SP_DEVICE_INTERFACE_DETAIL_DATA_W,
    };

    // SAFETY: SetupDiGetClassDevsW returns a valid HDEVINFO or fails with an error we check. SP_DEVICE_INTERFACE_DATA is zero-initialized via zeroed() and then cbSize is set , the standard pattern for SetupAPI structs. All pointer casts to SP_DEVICE_INTERFACE_DETAIL_DATA_W follow the documented two-call pattern (query size, allocate, fill).
    unsafe {
        let dev_info = SetupDiGetClassDevsW(
            Some(&IOT_GUID),
            None,
            None,
            DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
        )
        .context("SetupDiGetClassDevsW for IoT GUID")?;

        let mut iface = SP_DEVICE_INTERFACE_DATA {
            cbSize: std::mem::size_of::<SP_DEVICE_INTERFACE_DATA>() as u32,
            ..std::mem::zeroed()
        };

        let enum_result = SetupDiEnumDeviceInterfaces(dev_info, None, &IOT_GUID, 0, &mut iface);
        if enum_result.is_err() {
            let _ = SetupDiDestroyDeviceInfoList(dev_info);
            anyhow::bail!("No IoT device interface found (GUID {{AB7924A1-...}})");
        }

        // First call: get required buffer size
        let mut required = 0u32;
        let _ =
            SetupDiGetDeviceInterfaceDetailW(dev_info, &iface, None, 0, Some(&mut required), None);

        if required == 0 || required > 4096 {
            let _ = SetupDiDestroyDeviceInfoList(dev_info);
            anyhow::bail!("Invalid required size {required} for IoT device path");
        }

        // Second call: get the device path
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
        detail_result.context("SetupDiGetDeviceInterfaceDetailW")?;

        // SAFETY: SetupAPI stores the device path as a null-terminated UTF-16 string at byte offset 4 in the SP_DEVICE_INTERFACE_DETAIL_DATA_W buffer. The buffer was allocated with `required` bytes from the SetupDiGetDeviceInterfaceDetailW size query, so the pointer arithmetic is valid. The slice length is bounded by the buffer size.
        let path_offset = 4usize;
        let wide_slice = std::slice::from_raw_parts(
            buf.as_ptr().add(path_offset) as *const u16,
            (required as usize - path_offset) / 2,
        );
        let null_pos = wide_slice
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(wide_slice.len());
        let path =
            String::from_utf16(&wide_slice[..null_pos]).context("Invalid UTF-16 device path")?;

        Ok(path)
    }
}

#[cfg(windows)]
fn read_ecram_inner(
    // leak-check: audited , every exit path closes the handle explicitly (S67).
    device_path: &str,
    phys_addr: u64,
    byte_count: usize,
) -> anyhow::Result<Vec<u8>> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows::{
        core::PCWSTR,
        Win32::{
            Foundation::{CloseHandle, GENERIC_READ, GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE},
            Storage::FileSystem::{
                CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE,
                OPEN_EXISTING,
            },
            System::IO::DeviceIoControl,
        },
    };

    let path_w: Vec<u16> = OsStr::new(device_path)
        .encode_wide()
        .chain(Some(0))
        .collect();

    // SAFETY: All FFI calls (CreateFileW, DeviceIoControl, CloseHandle) use properly constructed parameters: path_w is a valid null-terminated wide string, access/mode flags are correct for driver device access. EcramBuf is #[repr(C)] with a compile-time size assertion for IOCTL_BUF_SIZE. handle is checked for INVALID_HANDLE_VALUE and closed after use.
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
        .context("Open IoT driver device")?;

        if handle == INVALID_HANDLE_VALUE {
            anyhow::bail!("INVALID_HANDLE_VALUE opening IoT driver device");
        }

        // Build input buffer
        let in_buf = EcramBuf {
            physical_address: phys_addr,
            byte_count: byte_count as u64,
            data: [0u8; 0x100],
        };

        // Output buffer (driver writes EC data at byte offset 0x10)
        let mut out_buf = EcramBuf {
            physical_address: 0,
            byte_count: 0,
            data: [0u8; 0x100],
        };

        let mut bytes_returned = 0u32;
        // SAFETY: DeviceIoControl with IOCTL_ECRAM_READ sends a properly sized input buffer and receives output into a properly sized buffer. Both buffers are stack-allocated EcramBufs whose size matches IOCTL_BUF_SIZE per the compile-time assertion. &raw const/&raw mut ensure no aliasing violations.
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
        result.context("DeviceIoControl IOCTL_ECRAM_READ")?;

        // Validate that the driver actually returned enough data.
        check_bytes_returned(bytes_returned, byte_count)
            .context("IOCTL_ECRAM_READ returned fewer bytes than expected")?;

        // EC data starts at offset 0x10 in output (= out_buf.data[0..byte_count])
        // out_buf layout: [physical_address:8][byte_count:8][data:0x100]
        // The driver fills at out_buf+0x10 which corresponds to out_buf.data[0..byte_count]
        let ec_bytes = out_buf.data[..byte_count].to_vec();
        Ok(ec_bytes)
    }
}

/// Validate that `bytes_returned` from an IOCTL read is at least `expected_size`.
///
/// If the driver returned fewer bytes than requested, the output buffer may
/// contain stale or uninitialized data , reject rather than returning garbage.
fn check_bytes_returned(bytes_returned: u32, expected_size: usize) -> HardwareResult<()> {
    if (bytes_returned as usize) >= expected_size {
        return Ok(());
    }
    log::warn!(
        target: "hw::ecram",
        "Short read: expected {expected_size} bytes, got {bytes_returned} , rejecting",
    );
    Err(HardwareError::Ecram(format!(
        "EC RAM short read: expected {expected_size}, got {bytes_returned}",
    )))
}

/// Validate that `index` is a valid byte offset within the ACPI ERAM region.
///
/// Returns an error if `index > ECRAM_MAX_INDEX`.
#[cfg(test)]
fn validate_eram_index(index: usize) -> HardwareResult<()> {
    if index <= ECRAM_MAX_INDEX {
        return Ok(());
    }
    log::warn!(
        target: "hw::ecram",
        "ERAM index 0x{index:X} exceeds maximum 0x{ECRAM_MAX_INDEX:X} , rejecting",
    );
    Err(HardwareError::Ecram(format!(
        "ERAM index 0x{index:X} out of range (max 0x{ECRAM_MAX_INDEX:X})",
    )))
}

#[cfg(windows)]
fn write_ecram_inner(device_path: &str, phys_addr: u64, data: &[u8]) -> anyhow::Result<()> {
    // leak-check: audited , every exit path closes the handle explicitly (S67).
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows::{
        core::PCWSTR,
        Win32::{
            Foundation::{CloseHandle, GENERIC_READ, GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE},
            Storage::FileSystem::{
                CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE,
                OPEN_EXISTING,
            },
            System::IO::DeviceIoControl,
        },
    };

    let path_w: Vec<u16> = OsStr::new(device_path)
        .encode_wide()
        .chain(Some(0))
        .collect();

    // SAFETY: Same as read_ecram_inner , path_w is a valid null-terminated wide string; CreateFileW opens the device handle; DeviceIoControl sends a properly sized EcramBuf with the write IOCTL. In-buffer data is copied from the caller's bounded &[u8] (validated ≤ 0x100 bytes). The handle is closed after use.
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
        .context("Open IoT driver device")?;

        if handle == INVALID_HANDLE_VALUE {
            anyhow::bail!("INVALID_HANDLE_VALUE opening IoT driver device");
        }

        let mut in_buf = EcramBuf {
            physical_address: phys_addr,
            byte_count: data.len() as u64,
            data: [0u8; 0x100],
        };
        in_buf.data[..data.len()].copy_from_slice(data);

        let result = DeviceIoControl(
            handle,
            IOCTL_ECRAM_WRITE,
            Some((&raw const in_buf).cast()),
            IOCTL_BUF_SIZE as u32,
            None,
            0,
            None,
            None,
        );

        CloseHandle(handle).ok();
        result.context("DeviceIoControl IOCTL_ECRAM_WRITE")?;
        Ok(())
    }
}

// ── Write allowlist (defense-in-depth) ────────────────────────────────────────
//
// The caller in `commands/hardware.rs` already gates writes behind an env var
// and an ERAM-range check.  This allowlist is a SECOND layer of defense at the
// hardware-access level: even if a future caller bypasses the command layer,
// only known-safe single-byte offsets within the ACPI ERAM region are accepted
// without the explicit raw-write override flag.
//
// The offsets are loaded from `scripts/ecram-safe-writes.json` at first use
// and cached in a `OnceLock`.  If the config file is missing or unreadable,
// the hardcoded defaults below are used instead.
//
// These offsets correspond to harmless configuration bytes discovered via DSDT
// and SvrCModule.dll analysis:
//   0x1B , MISC flags (AILM, LBLM)
//   0x40, 0x42 , touchpad config
//   0x4A, 0x4B , Smart Mode Type/Data
//   0x68 , QFAN mode
//   0x96, 0xAE, 0xB2 , other config bytes
const DEFAULT_SAFE_WRITE_OFFSETS: [u8; 11] = [
    0x1B, 0x40, 0x42, 0x4A, 0x4B, 0x68, 0x96, 0xA4, 0xA7, 0xAE, 0xB2,
];

/// Cached safe-write offsets loaded from `scripts/ecram-safe-writes.json`.
/// Falls back to `DEFAULT_SAFE_WRITE_OFFSETS` if the file is missing or invalid.
static SAFE_WRITE_OFFSETS: OnceLock<Vec<u8>> = OnceLock::new();

/// Return the ERAM offsets that are safe for single-byte writes without the
/// raw-write override env var.
///
/// The offsets are loaded once from `scripts/ecram-safe-writes.json` (searched
/// relative to the executable and current working directory).  If the file is
/// missing, unreadable, or contains invalid data, the hardcoded defaults are
/// used instead.
pub fn get_safe_write_offsets() -> &'static [u8] {
    SAFE_WRITE_OFFSETS.get_or_init(|| match load_safe_write_offsets_from_config() {
        Some(offsets) if !offsets.is_empty() => {
            log::info!(
                target: "hw::ecram",
                "Loaded {} safe-write offsets from ecram-safe-writes.json",
                offsets.len(),
            );
            offsets
        }
        _ => {
            log::info!(
                target: "hw::ecram",
                "Using hardcoded default safe-write offsets \
                 (ecram-safe-writes.json not found or invalid)",
            );
            DEFAULT_SAFE_WRITE_OFFSETS.to_vec()
        }
    })
}

/// Try to load safe-write offsets from `scripts/ecram-safe-writes.json`.
fn load_safe_write_offsets_from_config() -> Option<Vec<u8>> {
    for path in config_file_candidates() {
        if let Ok(text) = std::fs::read_to_string(&path) {
            log::debug!(
                target: "hw::ecram",
                "Reading safe-write config from {}",
                path.display(),
            );
            return parse_safe_writes_json(&text);
        }
    }
    None
}

/// Build a list of candidate paths for `ecram-safe-writes.json`.
fn config_file_candidates() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    let filename = "ecram-safe-writes.json";

    // 1. Relative to the current working directory.
    paths.push(PathBuf::from("scripts").join(filename));

    // 2. Walk up from the executable directory looking for scripts/<filename>.
    //    This covers dev builds (exe in src-tauri/target/<profile>/) and
    //    installed builds where scripts/ may sit next to the executable.
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let mut current = dir.to_path_buf();
            for _ in 0..5 {
                paths.push(current.join("scripts").join(filename));
                if !current.pop() {
                    break;
                }
            }
        }
    }

    paths
}

/// Parse the JSON config and extract offsets as bytes.
///
/// Expected format: `{ "offsets": ["0x1B", "0x40", ...] }`
fn parse_safe_writes_json(text: &str) -> Option<Vec<u8>> {
    let val: serde_json::Value = serde_json::from_str(text).ok()?;
    let arr = val.get("offsets")?.as_array()?;
    let mut result = Vec::with_capacity(arr.len());
    for item in arr {
        let s = item.as_str()?.trim();
        let hex = s
            .strip_prefix("0x")
            .or_else(|| s.strip_prefix("0X"))
            .unwrap_or(s);
        result.push(u8::from_str_radix(hex, 16).ok()?);
    }
    Some(result)
}

/// Environment variable that must be set to `1` to allow writes outside the
/// safe single-byte allowlist.  This mirrors the check in `commands/hardware.rs`
/// so that both layers agree on the override mechanism.
const RAW_ECRAM_WRITE_ENABLE_ENV: &str = "MICONTROL_ENABLE_RAW_ECRAM_WRITE";

/// Validate a write request against the defense-in-depth allowlist.
///
/// Returns `Ok(())` if the write is allowed, or an error describing why it was
/// rejected.  A write is allowed if EITHER:
///   1. It is a single byte to a known-safe ERAM offset, OR
///   2. The `MICONTROL_ENABLE_RAW_ECRAM_WRITE=1` env var is set AND the target
///      address falls within the ACPI ERAM region.
fn validate_write(phys_addr: u64, data: &[u8]) -> HardwareResult<()> {
    let eram_base = get_eram_base();

    // Check 1: known-safe single-byte write within ERAM
    let is_safe_single_byte =
        data.len() == 1 && phys_addr >= eram_base && phys_addr < eram_base + ERAM_SIZE as u64 && {
            let offset = (phys_addr - eram_base) as usize;
            get_safe_write_offsets().contains(&(offset as u8))
        };
    if is_safe_single_byte {
        return Ok(());
    }

    // Check 2: raw-write override enabled and address is within ERAM
    let raw_enabled = std::env::var(RAW_ECRAM_WRITE_ENABLE_ENV)
        .map(|v| {
            let v = v.trim().to_ascii_lowercase();
            v == "1" || v == "true" || v == "yes" || v == "on"
        })
        .unwrap_or(false);

    if !raw_enabled {
        return Err(HardwareError::Ecram(format!(
            "ECRAM write to 0x{phys_addr:08X} ({} bytes) rejected: not in safe allowlist \
             and {RAW_ECRAM_WRITE_ENABLE_ENV}=1 is not set",
            data.len()
        )));
    }

    // Even with the override, restrict to the ERAM region to prevent writes to
    // the IoT status/sensor blocks (0xFE0B0F00+) which control device state.
    let write_end = phys_addr.saturating_add(data.len() as u64);
    let in_eram = phys_addr >= eram_base && write_end <= eram_base + ERAM_SIZE as u64;
    if !in_eram {
        return Err(HardwareError::Ecram(format!(
            "ECRAM write to 0x{phys_addr:08X} rejected: address outside ERAM region \
             (0x{eram_base:08X}..0x{:08X}) even with raw-write override",
            eram_base + ERAM_SIZE as u64
        )));
    }

    Ok(())
}

// ── Direct ECRAM write ────────────────────────────────────────────────────────

/// Write `data` bytes into ECRAM at `phys_addr` via direct IoTDriver IOCTL.
///
/// Requires the process to be running as administrator and the IoTDriver
/// security check to pass (calling process must reside in the DriverStore
/// directory of `IoTDriver.sys`).
///
/// # Safety considerations
/// Writing to EC RAM can cause unpredictable hardware behaviour if the wrong
/// addresses or values are used.  Callers must validate inputs carefully.
pub fn write_ecram(phys_addr: u64, data: &[u8]) -> HardwareResult<()> {
    if data.is_empty() {
        return Err(HardwareError::Ecram(
            "data must not be empty (1..=0x100 bytes)".to_string(),
        ));
    }
    if data.len() > 0x100 {
        return Err(HardwareError::Ecram(format!(
            "data length {} exceeds driver limit (0x100)",
            data.len()
        )));
    }

    // Defense-in-depth: validate the address against the allowlist before
    // touching hardware.  This is a second layer on top of the command-layer
    // checks in `commands/hardware.rs`.
    validate_write(phys_addr, data).context("ECRAM write rejected by allowlist")?;

    // Audit log: record every write for diagnostics and security review.
    let hex: String = data.iter().map(|b| format!("{b:02X}")).collect();
    log::warn!(
        target: "hw::ecram::write",
        "ECRAM WRITE: addr=0x{phys_addr:08X} len={} data=[{hex}]",
        data.len()
    );

    #[cfg(windows)]
    {
        let device_path = find_iot_device_path()
            .context("IoT driver device not found (is IoTDriver.sys loaded?)")?;
        write_ecram_inner(&device_path, phys_addr, data)?;
        Ok(())
    }

    #[cfg(not(windows))]
    {
        let _ = (phys_addr, data);
        return Err(HardwareError::Ecram(format!(
            "ECRAM write is only supported on Windows"
        )));
    }
}

/// Read a named ECRAM region.
///
/// Tries direct IoTDriver IOCTL first, then falls back to the custom
/// IoTService.exe named-pipe broker. The driver blocks direct access to
/// ERAM/SMA2 from unpackaged processes, so the pipe broker is required for
/// those regions.
///
/// Supported regions: `ERAM`, `SMA2`, `IOT_STATUS`, `IOT_SENSORS`.
pub fn read_named_region(region: &str) -> HardwareResult<Vec<u8>> {
    let (addr, size) = match region.to_ascii_uppercase().as_str() {
        "ERAM" => (get_eram_base(), ERAM_SIZE),
        "SMA2" => (SMA2_BASE, SMA2_SIZE),
        "IOT_STATUS" => (IOT_STATUS_BASE, IOT_STATUS_SIZE),
        "IOT_SENSORS" => (ECRAM_SENSOR_BLOCK, ECRAM_SENSOR_SIZE),
        _ => {
            return Err(HardwareError::Ecram(format!(
                "Unknown ECRAM region: {region}. Supported: ERAM, SMA2, IOT_STATUS, IOT_SENSORS"
            )))
        }
    };

    // Direct driver access works for IOT_STATUS/IOT_SENSORS and may work for
    // ERAM/SMA2 on some configurations. If it fails, fall back to the pipe
    // broker, and report the region as blocked , returning zeros made the UI
    // display "0 °C / 0 RPM / 0 mAh" as if they were real readings (the driver
    // returns 0x80070005 for ERAM/SMA2 even to SYSTEM).
    //
    // The two failures are NOT equivalent and must never be merged into one
    // sentence: the app process is refused when it opens the device (message
    // "Open IoT driver device") simply because the driver only admits its own
    // DriverStore IoTService.exe , that is expected. The service's own answer
    // is the ground truth, so it is the one that classifies the failure.
    let direct_err = match read_ecram(addr, size) {
        Ok(bytes) => return Ok(bytes),
        Err(e) => e,
    };

    match read_ecram_via_pipe_result(addr, size) {
        Ok(data) => {
            log::debug!(
                target: "hw::ecram",
                "Pipe broker read {region}: {len} bytes",
                len = data.len()
            );
            Ok(data)
        }
        Err(pipe_err) => {
            let kind = classify_region_block(&pipe_err);
            log_region_blocked_once(
                region,
                kind,
                &format!("ecram_service: {pipe_err} | direct IOCTL: {direct_err}"),
            );
            Err(HardwareError::EcramBlocked {
                region: region.to_ascii_uppercase(),
                kind,
                detail: format!(
                    "{region} could not be read: ecram_service answered \"{pipe_err}\" \
                     (the app's own direct IOCTL is refused by the driver's process check: {direct_err})"
                ),
            })
        }
    }
}

/// Classify a failed region read from the error text of the authoritative
/// source (`ecram_service`).
///
/// `0x80070005` / "Access is denied" from `DeviceIoControl ECRAM_READ` means
/// the service **did** open the driver device and the driver refused the
/// *address* , the expected state for ERAM/SMA2 on this platform. A dead or
/// busy pipe is a genuine fault that the UI must surface as an error.
pub fn classify_region_block(reason: &str) -> RegionBlockKind {
    let lower = reason.to_ascii_lowercase();
    if lower.contains("0x80070005") || lower.contains("access is denied") {
        RegionBlockKind::DriverBlocked
    } else if lower.contains("open pipe")
        || lower.contains("no response from pipe")
        || lower.contains("pipe refuses")
        || lower.contains("pipe client only supported")
    {
        RegionBlockKind::ServiceUnavailable
    } else {
        RegionBlockKind::Unknown
    }
}

/// Emit the "region blocked" diagnostic **once per process per region**.
///
/// P2-5 (recheck 2026-11-11): `Region ERAM unavailable (DriverBlocked)` was
/// logged at WARN on every map read , the frontend polls every ~4 s, so an
/// *expected* platform condition (`IoTDriver.sys` refuses ERAM/SMA2 even for
/// SYSTEM) produced 1 line/4 s of warning noise and pushed real warnings out
/// of the tail. The first occurrence keeps the full explanation at INFO; later
/// ones go to DEBUG. A *new* kind for the same region (e.g. `DriverBlocked` →
/// `ServiceUnavailable`) is a real fault and logs again.
fn log_region_blocked_once(region: &str, kind: RegionBlockKind, detail: &str) {
    static SEEN: OnceLock<std::sync::Mutex<Vec<(String, RegionBlockKind)>>> = OnceLock::new();
    let seen = SEEN.get_or_init(|| std::sync::Mutex::new(Vec::new()));

    let first = {
        let mut guard = match seen.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        if guard.iter().any(|(r, k)| r == region && *k == kind) {
            false
        } else {
            guard.push((region.to_string(), kind));
            true
        }
    };

    if first {
        log::info!(
            target: "hw::ecram",
            "Region {region} unavailable ({kind:?}) , expected on this platform for ERAM/SMA2 \
             (IoTDriver refuses the address even for SYSTEM); further occurrences at DEBUG: {detail}"
        );
    } else {
        log::debug!(target: "hw::ecram", "Region {region} unavailable ({kind:?}): {detail}");
    }
}

/// Returns `true` when the current process token is elevated (administrator).
#[cfg(windows)]
pub fn is_process_elevated() -> bool {
    use windows::Win32::UI::Shell::IsUserAnAdmin;
    // SAFETY: IsUserAnAdmin() is a simple Win32 check with no safety invariants , it always succeeds and returns a BOOL.
    unsafe { IsUserAnAdmin().as_bool() }
}

#[cfg(not(windows))]
pub fn is_process_elevated() -> bool {
    false
}

/// Structured decode of all known ACPI ERAM fields.
///
/// Decoded from DSDT `ERAM` SystemMemory OperationRegion at `0xFE0B0300`
/// and `SvrCModule.dll` string analysis.  Field names match ACPI DSDT names.
#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub struct EramMap {
    // ── Byte +0x00 , Miscellaneous flags 0 ───────────────────────────────────
    /// Raw byte at offset 0x00 (MISC flags byte 0)
    pub misc0: u8,
    // ── Byte +0x01 , Miscellaneous flags 1 ───────────────────────────────────
    pub misc1: u8,
    /// Raw control byte at offset 0x1B.
    pub control_flags_1b: u8,
    /// AILM flag (`0x1B bit 2`) from AML decode.
    pub ai_limit_enabled: bool,
    /// LBLM flag (`0x1B bit 3`) from AML decode.
    pub long_battery_limit_enabled: bool,

    // ── Thermal / Fan ────────────────────────────────────────────────────────
    /// CPU temperature sensor (°C, offset +0x03)
    pub cpu_temp_c: u8,
    /// Fan speed RPM (u16 LE, offset +0x04..+0x05)
    pub fan_rpm: u16,
    /// Fan 2 speed RPM (u16 LE, offset +0x06..+0x07), 0 if single-fan model
    pub fan2_rpm: u16,
    /// CPU power (Watts, 1 byte, offset +0x0A)
    pub cpu_power_w: u8,
    /// SMMT , Smart Mode Type byte (offset +0x4A)
    pub smart_mode_type: u8,
    /// SMMD , Smart Mode Data byte (offset +0x4B)
    pub smart_mode_data: u8,
    /// Derived human-readable meaning for the SMMT/SMMD pair when recognized.
    pub smart_mode_profile: Option<String>,
    /// QFAN , fan/smart profile byte (offset +0x68)
    pub qfan_mode: u8,

    // ── Performance mode ─────────────────────────────────────────────────────
    /// Performance profile byte (offset +0x40): 0x00=Balanced, 0x01=Performance, 0x02=Silent
    pub perf_profile: u8,
    /// TDP override byte (offset +0x42, Watts)
    pub tdp_w: u8,

    // ── AC / Battery ─────────────────────────────────────────────────────────
    /// Byte +0x80: bit 0 = ACIN (AC adapter present)
    pub ac_flags: u8,
    /// ACIN bit derived from ac_flags
    pub ac_connected: bool,
    /// ADPW , AC adapter rated wattage (Watts, 1 byte, offset +0x81)
    pub ac_adapter_w: u8,
    /// BTCT , Battery charge/discharge current (mA, i16 LE, offset +0x8C)
    /// Positive = charging, negative = discharging
    pub battery_current_ma: i16,
    /// BTPR , Battery remaining capacity (mAh, u16 LE, offset +0x8E)
    pub battery_capacity_mah: u16,
    /// BTVT , Battery voltage (mV, u16 LE, offset +0x90)
    pub battery_voltage_mv: u16,
    /// Charging threshold setting (%, offset +0x96)
    pub charge_threshold_pct: u8,
    /// Battery temperature (°C, 1 byte, offset +0x97)
    pub battery_temp_c: u8,
    /// DBLL , display brightness level (7-bit, offset +0xAE)
    pub display_brightness_level: u8,
    /// KBLL , keyboard backlight level (7-bit, offset +0xB2)
    pub keyboard_backlight_level: u8,

    /// Raw full 256-byte ERAM dump (hex string, for debugging unmapped fields)
    pub raw_hex: String,

    /// `false` when the ERAM block could not be read at all (the IoT driver
    /// blocks 0xFE0B0300 with 0x80070005, even for SYSTEM). The numeric
    /// fields above are then placeholders , never measured values.
    pub available: bool,
    /// Regions that could not be read for this map (e.g. `["ERAM", "SMA2"]`).
    pub blocked_regions: Vec<String>,
    /// Human-readable reason from the driver/pipe when `available == false`.
    pub blocked_reason: Option<String>,
    /// Why the ERAM block is unreadable, classified for the UI:
    /// `driver_blocked` is this platform's EXPECTED state (render a calm ","
    /// with a hint), `service_unavailable`/`unknown` are real faults (error
    /// banner). `None` while `available == true`.
    pub blocked_kind: Option<RegionBlockKind>,
    /// True when `perf_profile` came from WMI (ACPI MICommonInterface) instead
    /// of ERAM , i.e. it is a real reading even while `available == false`.
    #[serde(default)]
    pub perf_profile_from_wmi: bool,
}

/// Read the ACPI ERAM block and decode all known fields.
///
/// Tries direct IoTDriver access first, then falls back to the custom
/// IoTService.exe named-pipe broker. The IoT driver rejects ERAM/SMA2 with
/// `0x80070005` even for SYSTEM, so on this platform both paths fail.
///
/// When that happens the returned map carries `available: false` plus
/// `blocked_regions`/`blocked_reason`, and only the fields that can be
/// obtained independently (AC adapter power and performance mode via WMI)
/// are populated. The remaining fields are zero **placeholders**; callers
/// must check `available` before presenting them as readings.
pub fn read_eram_map() -> HardwareResult<EramMap> {
    // `read_named_region` already merges the direct IOCTL and the
    // ecram_service pipe and classifies the failure (`EcramBlocked`), so the
    // map never has to guess which side refused and why.
    match read_named_region("ERAM") {
        Ok(bytes) if bytes.len() >= 0x100 => decode_eram_map(&bytes),
        Ok(bytes) => Err(HardwareError::Ecram(format!(
            "Short ERAM read: {} bytes",
            bytes.len()
        ))),
        Err(HardwareError::EcramBlocked { kind, detail, .. }) => {
            log_region_blocked_once("ERAM", kind, &detail);
            Ok(partial_eram_map_from_wmi(kind, &detail))
        }
        Err(other) => {
            log_region_blocked_once("ERAM", RegionBlockKind::Unknown, &other.to_string());
            Ok(partial_eram_map_from_wmi(
                RegionBlockKind::Unknown,
                &other.to_string(),
            ))
        }
    }
}

/// Decode a full 256-byte ERAM buffer into an `EramMap`.
fn decode_eram_map(eram: &[u8]) -> HardwareResult<EramMap> {
    if eram.len() < 0x100 {
        return Err(HardwareError::Ecram(format!(
            "Short ERAM read: {} bytes",
            eram.len()
        )));
    }

    let raw_hex: String = eram.iter().map(|b| format!("{b:02x}")).collect();
    let control_flags_1b = eram[0x1B];
    let smart_mode_type = eram[0x4A];
    let smart_mode_data = eram[0x4B];
    let smart_mode_profile = match (smart_mode_type, smart_mode_data) {
        (0, 5) => Some("FUN3=5 -> NTDP profile 5".to_string()),
        (0, 6) => Some("FUN3=6 -> NTDP profile 6".to_string()),
        (7, 0) => Some("FUN3=7 -> Smart Mode Type 7 (inverted)".to_string()),
        (8, 0) => Some("FUN3=8 -> Smart Mode Type 8 (inverted)".to_string()),
        (0, 0) => Some("Cleared SMMT/SMMD (FUN3=9 or FUN3=10 path)".to_string()),
        _ => None,
    };

    Ok(EramMap {
        misc0: eram[0x00],
        misc1: eram[0x01],
        control_flags_1b,
        ai_limit_enabled: (control_flags_1b & 0b0000_0100) != 0,
        long_battery_limit_enabled: (control_flags_1b & 0b0000_1000) != 0,
        cpu_temp_c: eram[0x03],
        fan_rpm: u16::from_le_bytes([eram[0x04], eram[0x05]]),
        fan2_rpm: u16::from_le_bytes([eram[0x06], eram[0x07]]),
        cpu_power_w: eram[0x0A],
        smart_mode_type,
        smart_mode_data,
        smart_mode_profile,
        qfan_mode: eram[0x68],
        perf_profile: eram[0x40],
        tdp_w: eram[0x42],
        ac_flags: eram[0x80],
        ac_connected: (eram[0x80] & 0x01) != 0,
        ac_adapter_w: eram[0x81],
        battery_current_ma: i16::from_le_bytes([eram[0x8C], eram[0x8D]]),
        battery_capacity_mah: u16::from_le_bytes([eram[0x8E], eram[0x8F]]),
        battery_voltage_mv: u16::from_le_bytes([eram[0x90], eram[0x91]]),
        charge_threshold_pct: eram[0x96],
        battery_temp_c: eram[0x97],
        display_brightness_level: eram[0xAE] & 0x7F,
        keyboard_backlight_level: eram[0xB2] & 0x7F,
        raw_hex,
        available: true,
        blocked_regions: Vec::new(),
        blocked_reason: None,
        blocked_kind: None,
        perf_profile_from_wmi: false,
    })
}

/// ERAM map for the "region blocked" case: every ERAM-derived field is a
/// zero placeholder and `available` is `false`. Split out so the honesty
/// contract is unit-testable without touching WMI or the driver.
fn unavailable_eram_map(kind: RegionBlockKind, reason: &str) -> EramMap {
    EramMap {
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
        smart_mode_profile: None,
        qfan_mode: 0,
        perf_profile: 0,
        tdp_w: 0,
        ac_flags: 0,
        ac_connected: false,
        ac_adapter_w: 0,
        battery_current_ma: 0,
        battery_capacity_mah: 0,
        battery_voltage_mv: 0,
        charge_threshold_pct: 0,
        battery_temp_c: 0,
        display_brightness_level: 0,
        keyboard_backlight_level: 0,
        raw_hex: "UNAVAILABLE".to_string(),
        available: false,
        blocked_regions: vec!["ERAM".to_string(), "SMA2".to_string()],
        blocked_reason: Some(reason.to_string()),
        blocked_kind: Some(kind),
        perf_profile_from_wmi: false,
    }
}

/// Build a partial `EramMap` from data sources that do not require direct
/// ERAM access. Used when the IoTDriver blocks both direct and pipe-broker
/// reads of the ERAM region.
///
/// The result is explicitly flagged `available: false`: the zeroed fields are
/// placeholders, not measurements. Only AC adapter power and performance mode
/// (WMI, no ERAM involved) carry real values.
fn partial_eram_map_from_wmi(kind: RegionBlockKind, reason: &str) -> EramMap {
    let mut map = unavailable_eram_map(kind, reason);

    if let Ok(sensor) = crate::hw::wmi_ec::read_sensor_data() {
        map.ac_connected = sensor.adapter_power > 0;
        map.ac_adapter_w = sensor.adapter_power.clamp(0, 255) as u8;
    }

    if let Ok(mode) = crate::hw::wmi_ec::get_performance_mode() {
        map.perf_profile = mode as u8;
        map.perf_profile_from_wmi = true;
    }

    map
}

// ── Pipe client for custom IoTService.exe ────────────────────────────────────
//
// WORKING FORM , This module communicates with our custom IoTService.exe
// (built from ecram_service.rs) via named pipe IPC.
//
// The custom IoTService.exe is placed in the driver's DriverStore directory
// and named "IoTService.exe" to pass the driver's security check.
// It provides JSON-over-named-pipe IPC at \\.\pipe\ecram_service.
//
// This allows MiControl to read/write the ALLOWED ECRAM ranges:
//   ✅ IOT_STATUS (0xFE0B0F00, 8 bytes)
//   ✅ IOT_SENSORS (0xFE0B0F08, 120 bytes)
//   ✅ ECRAM sensor block (0xFE0B0E00, 256 bytes)
//   ❌ ERAM (0xFE0B0300) , blocked by driver's address range check
//   ❌ SMA2 (0xFE0B0A00) , blocked by driver's address range check

/// Named pipe path for our custom IoTService.exe IPC broker.
///
/// This pipe speaks **JSON** (`{"op":"read",...}`), not the binary MCPI frame
/// protocol. `hw::iotservice` checks this constant before it sends an MCPI
/// header so the two protocols can never be mixed on the same pipe.
#[cfg(windows)]
pub const ECRAM_PIPE_NAME: &str = r"\\.\pipe\ecram_service";

/// How the client side of the EC pipe ended up configured after
/// `SetNamedPipeHandleState`.
#[cfg(windows)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PipeReadMode {
    /// `PIPE_READMODE_MESSAGE` was accepted (server created a message pipe).
    Message,
    /// The server pipe is byte-mode; `MESSAGE` was rejected with
    /// `ERROR_INVALID_PARAMETER` (87) and the client kept byte mode.
    Byte,
    /// Neither MESSAGE nor non-blocking byte mode was accepted. Reads stay
    /// blocking; callers must not use this mode when a server response may
    /// never arrive.
    Blocking,
}

/// Configure the client end of the EC pipe for bounded reads.
///
/// The EC pipe server (`bin/ecram_service.rs`) historically creates the pipe
/// with `PIPE_TYPE_BYTE | PIPE_READMODE_BYTE`. Asking a byte-mode pipe for
/// `PIPE_READMODE_MESSAGE` fails with `ERROR_INVALID_PARAMETER (0x80070057)`
/// , treating that as fatal broke **every** IoT query for months (the chip
/// was answering the whole time). The correct sequence is:
///
/// 1. try `PIPE_READMODE_MESSAGE | PIPE_NOWAIT` (message-mode servers),
/// 2. on failure, retry with `PIPE_NOWAIT` only , legal on byte-mode pipes
///    and enough to enforce our own deadline,
/// 3. only if that also fails, leave the pipe in its default blocking mode.
///
/// This mirrors the tolerant pattern already used by
/// `hw/iotservice.rs::send_ipc_message`.
#[cfg(windows)]
pub fn configure_pipe_read_mode(handle: windows::Win32::Foundation::HANDLE) -> PipeReadMode {
    use windows::Win32::Foundation::ERROR_INVALID_PARAMETER;
    use windows::Win32::System::Pipes::{
        SetNamedPipeHandleState, PIPE_NOWAIT, PIPE_READMODE_MESSAGE,
    };

    let message_mode = PIPE_READMODE_MESSAGE | PIPE_NOWAIT;
    // SAFETY: `handle` is an open pipe handle owned by the caller; the mode
    // pointer is a valid NAMED_PIPE_MODE for the duration of the call.
    match unsafe { SetNamedPipeHandleState(handle, Some(&message_mode as *const _), None, None) } {
        Ok(()) => return PipeReadMode::Message,
        Err(e) => {
            if e.code() == ERROR_INVALID_PARAMETER.to_hresult() {
                log::debug!(
                    target: "hw::ecram::pipe",
                    "EC pipe is BYTE-mode (MESSAGE rejected with 0x80070057); continuing in BYTE mode"
                );
            } else {
                log::warn!(
                    target: "hw::ecram::pipe",
                    "SetNamedPipeHandleState(MESSAGE) failed ({e}); continuing in BYTE mode"
                );
            }
        }
    }

    let byte_mode = PIPE_NOWAIT;
    // SAFETY: same handle and same valid pointer as above.
    match unsafe { SetNamedPipeHandleState(handle, Some(&byte_mode as *const _), None, None) } {
        Ok(()) => PipeReadMode::Byte,
        Err(e) => {
            log::warn!(
                target: "hw::ecram::pipe",
                "SetNamedPipeHandleState(NOWAIT) failed ({e}); pipe stays blocking"
            );
            PipeReadMode::Blocking
        }
    }
}

/// Response from the custom IoTService.exe pipe server.
#[derive(Debug, serde::Deserialize)]
struct PipeResponse {
    ok: bool,
    #[serde(default)]
    data: Option<String>,
    #[serde(default)]
    error: Option<String>,
}

/// Retry budget for opening the EC pipe.
///
/// `CreateFileW` fails with `ERROR_PIPE_BUSY` (0xE7) while every instance the
/// service has created so far is connected to a client, and with
/// `ERROR_FILE_NOT_FOUND` (0x2) in the window where the serve thread has just
/// closed the previous instance and `ecram_service::run_pipe_server` has not
/// created the next one yet (it creates ONE instance per accept-loop
/// iteration , `PIPE_UNLIMITED_INSTANCES` only lifts the cap, it does not
/// pre-create instances). Both errors are transient: the listener is back
/// within milliseconds.
///
/// The elevated bridge pipe has had exactly this bounded retry since S32-005c /
/// S55 FIX 22 (`elev_bridge`); the EC client never got it, so one unlucky
/// millisecond turned into a hard failure:
///
/// ```text
/// [iot] EC command get_fw_version failed: Open pipe: All pipe instances are
/// busy. (0x800700E7)
/// ```
///
/// , logged in the middle of a single `get_iot_device_info` run whose other
/// five queries succeeded. The aggregate appeared healthy because it falls
/// back to the cached model / registry values; the deprecated single-field
/// wrappers propagated the error, which is why they measured 0/4 while the
/// aggregate measured 2/2. External probes never lost a race because process
/// startup spaces their opens milliseconds apart.
const PIPE_OPEN_RETRIES: u32 = 20;
/// Wait between open attempts (20 × 50 ms = 1 s worst case).
const PIPE_OPEN_BACKOFF_MS: u64 = 50;
/// Shorter budget for liveness probes , a BUSY pipe still proves the service
/// is running, only the accept-loop gap needs covering.
#[cfg(windows)]
const PIPE_PROBE_RETRIES: u32 = 4;

/// Open the EC pipe, retrying the two transient accept-loop errors.
///
/// Returns the raw handle on success; ownership passes to the caller.
#[cfg(windows)]
fn open_ecram_pipe_with_retry(
    path_w: &[u16],
    retries: u32,
) -> HardwareResult<windows::Win32::Foundation::HANDLE> {
    use windows::Win32::Foundation::{HANDLE, INVALID_HANDLE_VALUE};
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };

    // leak-check: the opened handle is handed to the caller on success ,
    // `send_pipe_request` adopts it into `OwnedHandle`, `is_pipe_broker_available`
    // closes it explicitly. No path here drops an open handle.
    for attempt in 0..=retries {
        let opened = unsafe {
            CreateFileW(
                windows::core::PCWSTR(path_w.as_ptr()),
                (windows::Win32::Foundation::GENERIC_READ
                    | windows::Win32::Foundation::GENERIC_WRITE)
                    .0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                HANDLE::default(),
            )
        };

        match opened {
            Ok(h) if h != INVALID_HANDLE_VALUE => return Ok(h),
            Ok(_) => {
                return Err(HardwareError::Other(
                    "INVALID_HANDLE_VALUE opening pipe".to_string(),
                ))
            }
            Err(e) => {
                let code = e.code();
                let busy = code == windows::core::HRESULT(0x8007_00E7_u32 as i32);
                let transient_absent = code == windows::core::HRESULT(0x8007_0002_u32 as i32);
                if (!busy && !transient_absent) || attempt == retries {
                    return Err(HardwareError::Other(format!("Open pipe: {e}")));
                }
                log::debug!(
                    target: "hw::ecram::pipe",
                    "EC pipe transiently unavailable ({e}) , retry {}/{} in {PIPE_OPEN_BACKOFF_MS} ms",
                    attempt + 1,
                    retries
                );
                std::thread::sleep(std::time::Duration::from_millis(PIPE_OPEN_BACKOFF_MS));
            }
        }
    }

    Err(HardwareError::Other(
        "Open pipe: retry budget exhausted".to_string(),
    ))
}

/// Send a JSON request to the custom IoTService.exe pipe server and return
/// the raw JSON response string.
///
/// This is the generic pipe client used by EC command protocol queries.
/// Returns `Err` if the pipe is not available or the request fails.
#[cfg(windows)]
pub fn send_pipe_request(request: &str) -> HardwareResult<String> {
    use std::os::windows::ffi::OsStrExt;
    use std::time::{Duration, Instant};
    use windows::Win32::Foundation::{ERROR_NO_DATA, ERROR_PIPE_LISTENING};

    let path_w: Vec<u16> = std::ffi::OsStr::new(ECRAM_PIPE_NAME)
        .encode_wide()
        .chain(Some(0))
        .collect();

    let handle = open_ecram_pipe_with_retry(&path_w, PIPE_OPEN_RETRIES)?;

    // S67: RAII , this function had three separate manual CloseHandle sites and
    // the `WriteFile(...).map_err(...)?` in the middle leaked the pipe handle on
    // every write failure. Owned by the guard now: closed on every exit path.
    let _pipe_guard = crate::util::win_handle::OwnedHandle::new(handle);

    // The service pipe can remain open but stop servicing requests after
    // resume. Non-wait mode lets us enforce a deadline instead of blocking
    // forever in ReadFile. A byte-mode server rejects PIPE_READMODE_MESSAGE
    // with 0x80070057 , that is NOT fatal (see configure_pipe_read_mode).
    // Only a pipe that refuses even NOWAIT must be rejected, otherwise a
    // missing response would hang the blocking task forever.
    if configure_pipe_read_mode(handle) == PipeReadMode::Blocking {
        return Err(HardwareError::Other(
            "EC pipe refuses non-blocking mode; refusing an unbounded ReadFile".to_string(),
        ));
    }

    // Write request
    let req_bytes = request.as_bytes();
    let mut written = 0u32;
    unsafe {
        windows::Win32::Storage::FileSystem::WriteFile(
            handle,
            Some(req_bytes),
            Some(&mut written),
            None,
        )
        .map_err(|e| HardwareError::Other(format!("WriteFile: {e}")))?;
    }

    // Read response with a bounded wait. Partial reads are handled until the
    // JSON object is complete.
    let mut response_buf = [0u8; 4096];
    let mut total_read = 0usize;
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if total_read >= response_buf.len() {
            break;
        }
        let mut bytes_read = 0u32;
        let result = unsafe {
            windows::Win32::Storage::FileSystem::ReadFile(
                handle,
                Some(&mut response_buf[total_read..]),
                Some(&mut bytes_read),
                None,
            )
        };
        if let Err(e) = result {
            let no_data = e.code() == ERROR_NO_DATA.to_hresult()
                || e.code() == ERROR_PIPE_LISTENING.to_hresult();
            if no_data && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(10));
                continue;
            }
            return Err(HardwareError::Other(if no_data {
                "ReadFile timeout waiting for ecram_service response".to_string()
            } else {
                format!("ReadFile: {e}")
            }));
        }
        if bytes_read == 0 {
            // PIPE_NOWAIT byte-mode reads can report success with zero bytes
            // while the server is still processing the EC command. Only a
            // closed pipe (an error above) is EOF , retry until the deadline.
            if Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(10));
                continue;
            }
            break;
        }
        total_read += bytes_read as usize;
        let s = String::from_utf8_lossy(&response_buf[..total_read]);
        if s.trim_end().ends_with('}') {
            break;
        }
    }

    // S67: handle closed by `_pipe_guard` on drop.

    if total_read == 0 {
        return Err(HardwareError::Other("No response from pipe".to_string()));
    }

    Ok(String::from_utf8_lossy(&response_buf[..total_read]).to_string())
}

#[cfg(not(windows))]
pub fn send_pipe_request(_request: &str) -> HardwareResult<String> {
    Err(HardwareError::Other(
        "Pipe client only supported on Windows".to_string(),
    ))
}

/// Read ECRAM via the custom IoTService.exe named pipe broker.
///
/// This is the preferred path when the custom IoTService.exe is installed,
/// as it avoids the driver's process-name security check entirely.
///
/// Returns `None` if the pipe server is not running or the request fails.
#[cfg(windows)]
pub fn read_ecram_via_pipe(phys_addr: u64, byte_count: usize) -> Option<Vec<u8>> {
    read_ecram_via_pipe_result(phys_addr, byte_count).ok()
}

/// Read ECRAM through the `ecram_service` pipe, keeping the service's own
/// error text.
///
/// [`read_ecram_via_pipe`] throws that text away (`Option`), which is how the
/// UI ended up showing the app's *expected* "Open IoT driver device" refusal
/// as if it were the reason a region is blocked. Callers that report to the
/// user must use this variant: the service runs as SYSTEM inside the
/// DriverStore, so its answer is the ground truth.
#[cfg(windows)]
pub fn read_ecram_via_pipe_result(phys_addr: u64, byte_count: usize) -> Result<Vec<u8>, String> {
    // Reuse the hardened generic client: it tolerates byte-mode servers,
    // enforces a 5 s deadline and owns its handle through an RAII guard.
    let request = serde_json::json!({
        "op": "read",
        "addr": format!("0x{phys_addr:08X}"),
        "size": byte_count
    })
    .to_string();

    let response = send_pipe_request(&request).map_err(|e| {
        log::debug!(target: "hw::ecram::pipe", "Pipe read request failed: {e}");
        e
    })?;

    let resp: PipeResponse = serde_json::from_str(response.trim()).map_err(|e| {
        log::warn!(target: "hw::ecram::pipe", "Pipe read returned invalid JSON: {e}");
        format!(
            "invalid JSON from ecram_service: {e} (response: {})",
            response.trim().chars().take(120).collect::<String>()
        )
    })?;

    if !resp.ok {
        let err = resp
            .error
            .unwrap_or_else(|| "ecram_service refused the read without a reason".to_string());
        log::debug!(target: "hw::ecram::pipe", "Pipe read failed: {err}");
        return Err(err);
    }

    // Decode hex data. `get` instead of slicing: a malformed (odd-length or
    // non-ASCII) answer must be an error, not a panic in the UI thread.
    let hex = resp
        .data
        .ok_or_else(|| "ecram_service returned ok without data".to_string())?;
    let data: Vec<u8> = (0..hex.len())
        .step_by(2)
        .filter_map(|i| {
            hex.get(i..i + 2)
                .and_then(|p| u8::from_str_radix(p, 16).ok())
        })
        .collect();

    if data.len() != byte_count {
        log::warn!(
            target: "hw::ecram::pipe",
            "Pipe read returned {} bytes, expected {}",
            data.len(),
            byte_count
        );
    }
    Ok(data)
}

/// Check if the custom IoTService.exe pipe broker is available.
///
/// An `ERROR_PIPE_BUSY` answer means the service IS running (all instances are
/// connected to clients) , the old code reported `false` for that, which sent
/// callers down the MCPI path whose broker does not exist on this install.
/// The probe therefore retries the transient accept-loop window instead of
/// mistaking a busy service for an absent one.
#[cfg(windows)]
pub fn is_pipe_broker_available() -> bool {
    // leak-check: audited , the helper hands back an owned handle and every
    // exit path closes it explicitly.
    use std::os::windows::ffi::OsStrExt;

    let path_w: Vec<u16> = std::ffi::OsStr::new(ECRAM_PIPE_NAME)
        .encode_wide()
        .chain(Some(0))
        .collect();

    match open_ecram_pipe_with_retry(&path_w, PIPE_PROBE_RETRIES) {
        Ok(h) => {
            unsafe {
                windows::Win32::Foundation::CloseHandle(h).ok();
            }
            true
        }
        Err(_) => false,
    }
}

#[cfg(not(windows))]
pub fn read_ecram_via_pipe(_phys_addr: u64, _byte_count: usize) -> Option<Vec<u8>> {
    None
}

#[cfg(not(windows))]
pub fn read_ecram_via_pipe_result(_phys_addr: u64, _byte_count: usize) -> Result<Vec<u8>, String> {
    Err("ecram_service pipe is Windows-only".to_string())
}

#[cfg(not(windows))]
pub fn is_pipe_broker_available() -> bool {
    // leak-check: audited , every exit path closes the handle explicitly (S67).
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ecram_buf_size() {
        assert_eq!(std::mem::size_of::<EcramBuf>(), IOCTL_BUF_SIZE);
    }

    #[test]
    fn ecram_max_index_value() {
        assert_eq!(ECRAM_MAX_INDEX, 0xFF);
        assert_eq!(ECRAM_MAX_INDEX, ERAM_SIZE - 1);
    }

    #[test]
    fn validate_eram_index_ok() {
        assert!(validate_eram_index(0x00).is_ok());
        assert!(validate_eram_index(0x81).is_ok());
        assert!(validate_eram_index(0xFF).is_ok());
    }

    #[test]
    fn validate_eram_index_rejects_out_of_range() {
        let err = validate_eram_index(0x100).unwrap_err();
        let msg = format!("{err:#}");
        assert!(
            msg.contains("0x100"),
            "error should mention the actual index: {msg}"
        );
        assert!(
            msg.contains("0xFF"),
            "error should mention the max index: {msg}"
        );
        assert!(
            err.to_string().contains("out of range"),
            "error should say 'out of range': {msg}"
        );
    }

    #[test]
    fn validate_eram_index_rejects_large() {
        assert!(validate_eram_index(0x1000).is_err());
        assert!(validate_eram_index(usize::MAX).is_err());
    }

    #[test]
    fn check_bytes_returned_ok() {
        // Exact match
        assert!(check_bytes_returned(256, 256).is_ok());
        // More returned than expected (still valid , buffer is large enough)
        assert!(check_bytes_returned(272, 256).is_ok());
    }

    #[test]
    fn check_bytes_returned_short_read_fails() {
        let err = check_bytes_returned(128, 256).unwrap_err();
        let msg = format!("{err:#}");
        assert!(
            msg.contains("128"),
            "error should mention actual bytes: {msg}"
        );
        assert!(
            msg.contains("256"),
            "error should mention expected bytes: {msg}"
        );
        assert!(
            msg.contains("short read") || msg.contains("Short read"),
            "error should mention short read: {msg}"
        );
    }

    #[test]
    fn check_bytes_returned_zero_bytes() {
        // Zero bytes returned when some were expected
        assert!(check_bytes_returned(0, 1).is_err());
        // Zero bytes expected, zero returned (edge case , should pass)
        assert!(check_bytes_returned(0, 0).is_ok());
    }

    #[test]
    fn parse_safe_writes_json_valid() {
        let json = r#"{
            "description": "test",
            "offsets": ["0x1B", "0x40", "0x42", "0x4A", "0x4B", "0x68", "0x96", "0xA4", "0xA7", "0xAE", "0xB2"]
        }"#;
        let offsets = parse_safe_writes_json(json).expect("valid JSON should parse");
        assert_eq!(offsets, DEFAULT_SAFE_WRITE_OFFSETS);
    }

    #[test]
    fn parse_safe_writes_json_uppercase_prefix() {
        let json = r#"{ "offsets": ["0X1B", "0X40"] }"#;
        let offsets = parse_safe_writes_json(json).expect("0X prefix should parse");
        assert_eq!(offsets, vec![0x1B, 0x40]);
    }

    #[test]
    fn parse_safe_writes_json_no_prefix() {
        let json = r#"{ "offsets": ["1B", "40"] }"#;
        let offsets = parse_safe_writes_json(json).expect("no prefix should parse");
        assert_eq!(offsets, vec![0x1B, 0x40]);
    }

    #[test]
    fn parse_safe_writes_json_empty_array() {
        let json = r#"{ "offsets": [] }"#;
        let offsets = parse_safe_writes_json(json);
        assert!(offsets.is_some_and(|v| v.is_empty()));
    }

    #[test]
    fn parse_safe_writes_json_missing_offsets() {
        let json = r#"{ "description": "no offsets key" }"#;
        assert!(parse_safe_writes_json(json).is_none());
    }

    #[test]
    fn parse_safe_writes_json_invalid_hex() {
        let json = r#"{ "offsets": ["0xZZ"] }"#;
        assert!(parse_safe_writes_json(json).is_none());
    }

    #[test]
    fn parse_safe_writes_json_malformed() {
        assert!(parse_safe_writes_json("not json").is_none());
    }

    #[test]
    fn get_safe_write_offsets_returns_defaults_or_config() {
        // The OnceLock may already be initialised from a prior test; either way
        // the result must be non-empty and contain 0x1B.
        let offsets = get_safe_write_offsets();
        assert!(!offsets.is_empty());
        assert!(offsets.contains(&0x1B));
    }

    /// Live smoke test against the installed `ecram_service` (READ-ONLY).
    ///
    /// This is the end-to-end proof of the pipe-mode fix: against the real
    /// byte-mode service it must answer ping and return the IoT sensor block
    /// instead of failing with `SetNamedPipeHandleState: 0x80070057`.
    ///
    /// Requires the installed IoTSvc + IoT driver. Run with:
    /// `cargo test --lib live_ecram_pipe -- --ignored --nocapture`
    #[test]
    #[ignore = "requires the installed ecram_service and the IoT driver"]
    fn live_ecram_pipe_ping_and_sensor_read() {
        if !is_pipe_broker_available() {
            eprintln!("skip: ecram_service pipe not available");
            return;
        }

        let pong = send_pipe_request(r#"{"op":"ping"}"#).expect("ping over EC pipe");
        assert!(
            pong.contains(r#""pong":true"#),
            "unexpected ping reply: {pong}"
        );

        let sensors = read_ecram_via_pipe(ECRAM_SENSOR_BLOCK, 8).expect("sensor read via pipe");
        assert_eq!(sensors.len(), 8);
        eprintln!("IOT_SENSORS = {sensors:02x?}");

        // IOT_STATUS is one of the three ranges the driver exposes.
        let status = read_named_region("IOT_STATUS").expect("IOT_STATUS readable");
        assert_eq!(status.len(), IOT_STATUS_SIZE);

        // ERAM is blocked by the driver: the API must say so, never zeros.
        let eram = read_named_region("ERAM");
        assert!(
            eram.is_err(),
            "ERAM must report a blocked region, got {} bytes of fake data",
            eram.map(|b| b.len()).unwrap_or(0)
        );
        eprintln!("ERAM correctly reported unavailable: {:?}", eram.err());

        // The decoded map must carry the same classification, so the UI can
        // render the calm "," instead of an error banner.
        let map = read_eram_map().expect("map is always returned (partial when blocked)");
        if !map.available {
            assert_eq!(
                map.blocked_kind,
                Some(RegionBlockKind::DriverBlocked),
                "0x80070005 from the service = expected driver block"
            );
            eprintln!(
                "ERAM map blocked_kind = {:?} / regions = {:?}",
                map.blocked_kind, map.blocked_regions
            );
        }
    }

    /// The driver blocks ERAM/SMA2 with 0x80070005. The map must say so
    /// instead of presenting zeros as measurements.
    #[test]
    fn blocked_eram_map_is_flagged_unavailable() {
        let reason = "DeviceIoControl ECRAM_READ: Access is denied. (0x80070005)";
        let map = unavailable_eram_map(classify_region_block(reason), reason);
        assert!(
            !map.available,
            "blocked ERAM map must not claim availability"
        );
        assert_eq!(map.blocked_regions, vec!["ERAM", "SMA2"]);
        assert_eq!(map.raw_hex, "UNAVAILABLE");
        assert!(
            map.blocked_reason
                .as_deref()
                .is_some_and(|r| r.contains("0x80070005")),
            "reason should carry the driver error, got {:?}",
            map.blocked_reason
        );
        assert_eq!(
            map.blocked_kind,
            Some(RegionBlockKind::DriverBlocked),
            "0x80070005 from the service is the platform's expected driver block"
        );
    }

    /// The UI renders `driver_blocked` as a calm "," and everything else as an
    /// error banner, so the classification must follow the *service's* answer.
    #[test]
    fn region_block_classification() {
        assert_eq!(
            classify_region_block("DeviceIoControl ECRAM_READ: Access is denied. (0x80070005)"),
            RegionBlockKind::DriverBlocked
        );
        assert_eq!(
            classify_region_block(
                "Open pipe: The system cannot find the file specified. (0x80070002)"
            ),
            RegionBlockKind::ServiceUnavailable
        );
        assert_eq!(
            classify_region_block("No response from pipe"),
            RegionBlockKind::ServiceUnavailable
        );
        assert_eq!(
            classify_region_block("something unexpected"),
            RegionBlockKind::Unknown
        );
        // The app's own open failure must NOT be read as a driver block: it is
        // expected and says nothing about the region.
        assert_eq!(
            classify_region_block("Hardware error: Open IoT driver device."),
            RegionBlockKind::Unknown
        );
    }

    #[cfg(windows)]
    mod pipe_mode_tests {
        use super::super::*;
        use std::os::windows::ffi::OsStrExt;
        use std::sync::atomic::{AtomicU32, Ordering};
        use windows::Win32::Foundation::{
            CloseHandle, GENERIC_READ, GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE,
        };
        use windows::Win32::Storage::FileSystem::{
            CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
            PIPE_ACCESS_DUPLEX,
        };
        use windows::Win32::System::Pipes::{
            CreateNamedPipeW, DisconnectNamedPipe, NAMED_PIPE_MODE, PIPE_READMODE_MESSAGE,
            PIPE_TYPE_BYTE, PIPE_TYPE_MESSAGE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
        };

        static SEQ: AtomicU32 = AtomicU32::new(0);

        struct PipePair {
            server: HANDLE,
            client: HANDLE,
        }

        impl Drop for PipePair {
            fn drop(&mut self) {
                unsafe {
                    DisconnectNamedPipe(self.server).ok();
                    CloseHandle(self.server).ok();
                    CloseHandle(self.client).ok();
                }
            }
        }

        /// Create a server/client pipe pair with the requested type, exactly
        /// like `ecram_service` (server) + MiControl (client) do.
        // leak-check: both HANDLEs are owned by the returned `PipePair`, whose
        // Drop runs DisconnectNamedPipe(server) + CloseHandle on both. The test
        // helper intentionally hands ownership to the struct (SendHandle-style).
        fn make_pair(tag: &str, pipe_type: NAMED_PIPE_MODE) -> PipePair {
            let name = format!(
                r"\\.\pipe\micontrol_test_{}_{}_{}",
                tag,
                std::process::id(),
                SEQ.fetch_add(1, Ordering::SeqCst)
            );
            let name_w: Vec<u16> = std::ffi::OsStr::new(&name)
                .encode_wide()
                .chain(Some(0))
                .collect();

            let server = unsafe {
                CreateNamedPipeW(
                    windows::core::PCWSTR(name_w.as_ptr()),
                    PIPE_ACCESS_DUPLEX,
                    pipe_type | PIPE_WAIT,
                    PIPE_UNLIMITED_INSTANCES,
                    4096,
                    4096,
                    0,
                    None,
                )
            };
            assert_ne!(
                server,
                INVALID_HANDLE_VALUE,
                "CreateNamedPipeW failed: {}",
                std::io::Error::last_os_error()
            );

            let client = unsafe {
                CreateFileW(
                    windows::core::PCWSTR(name_w.as_ptr()),
                    (GENERIC_READ | GENERIC_WRITE).0,
                    FILE_SHARE_READ | FILE_SHARE_WRITE,
                    None,
                    OPEN_EXISTING,
                    FILE_ATTRIBUTE_NORMAL,
                    HANDLE::default(),
                )
            }
            .expect("open test pipe client");
            assert_ne!(client, INVALID_HANDLE_VALUE);

            PipePair { server, client }
        }

        /// Regression: the OD/audit bug. A BYTE-mode server rejects
        /// PIPE_READMODE_MESSAGE with 0x80070057; the client must fall back to
        /// byte mode instead of failing every query.
        #[test]
        fn byte_mode_server_falls_back_to_byte_reads() {
            let pair = make_pair("byte", PIPE_TYPE_BYTE);
            assert_eq!(
                configure_pipe_read_mode(pair.client),
                PipeReadMode::Byte,
                "MESSAGE on a BYTE pipe must degrade to Byte, never fail"
            );
        }

        #[test]
        fn message_mode_server_keeps_message_reads() {
            let pair = make_pair("msg", PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE);
            assert_eq!(configure_pipe_read_mode(pair.client), PipeReadMode::Message);
        }

        /// Regression for the `0x800700E7` that killed the single-field IoT
        /// wrappers while `get_iot_device_info` "worked" (the aggregate masks
        /// the error with cached model / registry values).
        ///
        /// `ecram_service::run_pipe_server` creates ONE instance per accept-loop
        /// iteration. A one-instance server reproduces that gap exactly: while
        /// the only instance is connected to a client, the next `CreateFileW`
        /// fails with ERROR_PIPE_BUSY. The client must wait for the listener to
        /// be recreated (as `elev_bridge` already does for the bridge pipe)
        /// instead of failing the whole command on the first attempt.
        #[test]
        fn pipe_open_retries_while_all_instances_are_busy() {
            // leak-check: test-only. `server` is closed by the recycler thread,
            // `first_client` and the successfully retried handle are closed at
            // the end of the test, and the second CreateFileW is expected to
            // fail (that failure is the point of the test).
            use std::time::{Duration, Instant};

            let name = format!(
                r"\\.\pipe\micontrol_test_busy_{}_{}",
                std::process::id(),
                SEQ.fetch_add(1, Ordering::SeqCst)
            );
            let name_w: Vec<u16> = std::ffi::OsStr::new(&name)
                .encode_wide()
                .chain(Some(0))
                .collect();

            // nMaxInstances = 1: the accept loop has not created the next
            // instance yet.
            let server = unsafe {
                CreateNamedPipeW(
                    windows::core::PCWSTR(name_w.as_ptr()),
                    PIPE_ACCESS_DUPLEX,
                    PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE | PIPE_WAIT,
                    1,
                    4096,
                    4096,
                    0,
                    None,
                )
            };
            assert_ne!(
                server,
                INVALID_HANDLE_VALUE,
                "CreateNamedPipeW failed: {}",
                std::io::Error::last_os_error()
            );

            let first_client = unsafe {
                CreateFileW(
                    windows::core::PCWSTR(name_w.as_ptr()),
                    (GENERIC_READ | GENERIC_WRITE).0,
                    FILE_SHARE_READ | FILE_SHARE_WRITE,
                    None,
                    OPEN_EXISTING,
                    FILE_ATTRIBUTE_NORMAL,
                    HANDLE::default(),
                )
            }
            .expect("the first client must connect to the only instance");

            // Pre-condition: this is the live failure, reproduced hermetically.
            let busy = unsafe {
                CreateFileW(
                    windows::core::PCWSTR(name_w.as_ptr()),
                    (GENERIC_READ | GENERIC_WRITE).0,
                    FILE_SHARE_READ | FILE_SHARE_WRITE,
                    None,
                    OPEN_EXISTING,
                    FILE_ATTRIBUTE_NORMAL,
                    HANDLE::default(),
                )
            };
            assert_eq!(
                busy.err().map(|e| e.code()),
                Some(windows::core::HRESULT(0x8007_00E7_u32 as i32)),
                "expected ERROR_PIPE_BUSY (0x800700E7) while the only instance is connected"
            );

            // Accept loop: recycle the instance after 150 ms and keep the pipe
            // name listening long enough for the retry to land.
            let server_raw = server.0 as isize;
            let name_for_thread = name_w.clone();
            let recycler = std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(150));
                unsafe {
                    CloseHandle(HANDLE(server_raw as *mut core::ffi::c_void)).ok();
                }
                let next = unsafe {
                    CreateNamedPipeW(
                        windows::core::PCWSTR(name_for_thread.as_ptr()),
                        PIPE_ACCESS_DUPLEX,
                        PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE | PIPE_WAIT,
                        1,
                        4096,
                        4096,
                        0,
                        None,
                    )
                };
                std::thread::sleep(Duration::from_millis(500));
                unsafe {
                    CloseHandle(next).ok();
                }
            });

            let started = Instant::now();
            let opened = open_ecram_pipe_with_retry(&name_w, PIPE_OPEN_RETRIES);
            let elapsed = started.elapsed();

            assert!(
                opened.is_ok(),
                "client must retry the transient busy, got {:?}",
                opened.err()
            );
            assert!(
                elapsed >= Duration::from_millis(100),
                "the client must actually wait for the listener, took {elapsed:?}"
            );

            unsafe {
                CloseHandle(opened.unwrap()).ok();
                CloseHandle(first_client).ok();
            }
            recycler.join().expect("recycler thread panicked");
        }

        /// Empirical companion to the hermetic test above: hammer the real
        /// `ecram_service` pipe with back-to-back opens and require every one
        /// to succeed. Pre-fix this failed with `All pipe instances are busy`
        /// often enough to kill the single-field IoT wrappers (0/4 live) while
        /// `get_iot_device_info` masked the same error behind its cache.
        ///
        /// Read-only: `iot_get` → model string. Run with:
        /// `cargo test --features face live_pipe_requests -- --ignored --nocapture`
        #[test]
        #[ignore = "requires the installed ecram_service (read-only iot_get)"]
        fn live_pipe_requests_never_fail_with_error_pipe_busy() {
            const REQUESTS: usize = 100;
            let mut failures = Vec::new();
            for i in 0..REQUESTS {
                if let Err(e) = send_pipe_request(r#"{"op":"iot_get","cmd":"model"}"#) {
                    failures.push(format!("#{i}: {e}"));
                }
            }
            assert!(
                failures.is_empty(),
                "{}/{REQUESTS} pipe requests failed (first 5: {:?})",
                failures.len(),
                &failures[..failures.len().min(5)]
            );
        }
    }
}
