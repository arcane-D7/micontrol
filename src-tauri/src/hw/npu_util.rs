//! Attributed NPU utilization from the Windows GPU Engine performance counter.
use serde::Serialize;

fn is_stale(timestamp_ms: u64, now_ms: u64) -> bool {
    now_ms.saturating_sub(timestamp_ms) > 5_000
}

#[derive(Debug, Clone, Serialize)]
pub struct NpuUtilization {
    pub status: &'static str,
    pub utilization_percent: Option<f64>,
    pub source: &'static str,
    pub timestamp: Option<u64>,
    pub stale: bool,
    pub entity: Option<String>,
    pub pid: Option<u32>,
}

impl NpuUtilization {
    fn unknown() -> Self {
        Self {
            status: "unknown",
            utilization_percent: None,
            source: "PDH GPU Engine engtype_neural",
            timestamp: None,
            stale: false,
            entity: None,
            pid: None,
        }
    }
}

/// Accept only explicitly neural/NPU counter instances, never a generic GPU engine.
fn is_npu_instance(instance: &str) -> bool {
    let lower = instance.to_ascii_lowercase();
    lower.contains("engtype_neural") || lower.contains("npu")
}

fn parse_pid(instance: &str) -> Option<u32> {
    let marker = "pid_";
    let lower = instance.to_ascii_lowercase();
    let start = lower.find(marker)? + marker.len();
    let digits: String = lower[start..]
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse().ok()
}

#[cfg(windows)]
mod pdh {
    use super::{is_npu_instance, is_stale, parse_pid, NpuUtilization};
    use std::{
        mem::size_of,
        ptr,
        sync::{Mutex, OnceLock},
        time::{SystemTime, UNIX_EPOCH},
    };

    type Hquery = isize;
    type Hcounter = isize;
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct Value {
        status: u32,
        value: ValueUnion,
    }
    #[repr(C)]
    #[derive(Clone, Copy)]
    union ValueUnion {
        long_value: i32,
        double_value: f64,
        large_value: i64,
        pointer: *const u16,
    }
    impl Default for ValueUnion {
        fn default() -> Self {
            Self { large_value: 0 }
        }
    }
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct Item {
        name: *mut u16,
        value: Value,
    }
    struct Query {
        query: Hquery,
        counter: Hcounter,
        sampled: bool,
        last_good: Option<NpuUtilization>,
    }
    unsafe impl Send for Query {}
    impl Drop for Query {
        fn drop(&mut self) {
            unsafe {
                PdhCloseQuery(self.query);
            }
        }
    }

    #[link(name = "pdh")]
    unsafe extern "system" {
        fn PdhOpenQueryW(source: *const u16, data: usize, query: *mut Hquery) -> u32;
        fn PdhAddEnglishCounterW(
            query: Hquery,
            path: *const u16,
            data: usize,
            counter: *mut Hcounter,
        ) -> u32;
        fn PdhCollectQueryData(query: Hquery) -> u32;
        fn PdhGetFormattedCounterArrayW(
            counter: Hcounter,
            format: u32,
            size: *mut u32,
            count: *mut u32,
            items: *mut Item,
        ) -> u32;
        fn PdhCloseQuery(query: Hquery) -> u32;
    }

    static QUERY: OnceLock<Mutex<Option<Query>>> = OnceLock::new();
    const PDH_MORE_DATA: u32 = 0x8000_07D2;
    const PDH_FMT_DOUBLE: u32 = 0x0000_0200;
    const PDH_CSTATUS_VALID_DATA: u32 = 0;
    const PDH_CSTATUS_NEW_DATA: u32 = 1;

    fn cached(q: &Query) -> NpuUtilization {
        let Some(mut reading) = q.last_good.clone() else {
            return NpuUtilization::unknown();
        };
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()
            .map(|duration| duration.as_millis() as u64);
        reading.stale = now
            .zip(reading.timestamp)
            .is_none_or(|(now, then)| is_stale(then, now));
        if reading.stale {
            reading.status = "unknown";
            reading.utilization_percent = None;
        }
        reading
    }

    fn query() -> Option<Query> {
        let path: Vec<u16> = "\\GPU Engine(*)\\Utilization Percentage\0"
            .encode_utf16()
            .collect();
        let mut query = 0;
        let mut counter = 0;
        unsafe {
            if PdhOpenQueryW(ptr::null(), 0, &mut query) != 0 {
                return None;
            }
            if PdhAddEnglishCounterW(query, path.as_ptr(), 0, &mut counter) != 0 {
                PdhCloseQuery(query);
                return None;
            }
        }
        Some(Query {
            query,
            counter,
            sampled: false,
            last_good: None,
        })
    }

    pub(super) fn read() -> NpuUtilization {
        let lock = QUERY.get_or_init(|| Mutex::new(None));
        let Ok(mut guard) = lock.lock() else {
            return NpuUtilization::unknown();
        };
        if guard.is_none() {
            *guard = query();
        }
        let Some(q) = guard.as_mut() else {
            return NpuUtilization::unknown();
        };
        if unsafe { PdhCollectQueryData(q.query) } != 0 {
            return cached(q);
        }
        if !q.sampled {
            q.sampled = true;
            return cached(q);
        }

        let mut bytes = 0;
        let mut count = 0;
        let first = unsafe {
            PdhGetFormattedCounterArrayW(
                q.counter,
                PDH_FMT_DOUBLE,
                &mut bytes,
                &mut count,
                ptr::null_mut(),
            )
        };
        if first != PDH_MORE_DATA || count == 0 {
            return cached(q);
        }
        let mut items = vec![Item::default(); bytes as usize / size_of::<Item>() + 2];
        if unsafe {
            PdhGetFormattedCounterArrayW(
                q.counter,
                PDH_FMT_DOUBLE,
                &mut bytes,
                &mut count,
                items.as_mut_ptr(),
            )
        } != 0
        {
            return cached(q);
        }
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()
            .map(|d| d.as_millis() as u64);
        let mut result = NpuUtilization::unknown();
        for item in items.iter().take(count as usize) {
            if item.name.is_null() || !is_npu_instance(&unsafe { wide_string(item.name) }) {
                continue;
            }
            if item.value.status != PDH_CSTATUS_VALID_DATA
                && item.value.status != PDH_CSTATUS_NEW_DATA
            {
                continue;
            }
            let name = unsafe { wide_string(item.name) };
            let value = unsafe { item.value.value.double_value };
            if !value.is_finite() || !(0.0..=100.0).contains(&value) {
                continue;
            }
            result = NpuUtilization {
                status: "available",
                utilization_percent: Some(value),
                source: "PDH GPU Engine engtype_neural",
                timestamp: now,
                stale: false,
                pid: parse_pid(&name),
                entity: Some(name),
            };
            break;
        }
        if result.status == "available" {
            q.last_good = Some(result.clone());
            result
        } else {
            cached(q)
        }
    }
    unsafe fn wide_string(ptr: *const u16) -> String {
        let mut len = 0;
        while *ptr.add(len) != 0 {
            len += 1;
        }
        String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len))
    }
    #[allow(dead_code)]
    fn _assert_pdh_item_size() {
        let _ = size_of::<Item>();
    }
}

#[cfg(windows)]
pub fn read_npu_utilization() -> NpuUtilization {
    pdh::read()
}

#[cfg(not(windows))]
pub fn read_npu_utilization() -> NpuUtilization {
    NpuUtilization::unknown()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_attributed_instances_are_accepted() {
        assert!(is_npu_instance(
            "pid_123_luid_0x00000000_0x00000000_phys_0_eng_0_engtype_neural"
        ));
        assert!(is_npu_instance("Intel NPU"));
        assert!(!is_npu_instance("pid_123_luid_0x1_phys_0_eng_0_engtype_3D"));
    }

    #[test]
    fn parses_pid_from_gpu_engine_instance() {
        assert_eq!(parse_pid("pid_4242_luid_a_engtype_neural"), Some(4242));
        assert_eq!(parse_pid("engtype_neural"), None);
    }

    #[test]
    fn stale_threshold_is_bounded_and_clock_safe() {
        assert!(!is_stale(10_000, 15_000));
        assert!(is_stale(10_000, 15_001));
        assert!(!is_stale(15_001, 15_000));
    }

    #[test]
    fn unavailable_is_honestly_unknown() {
        let value = NpuUtilization::unknown();
        assert_eq!(value.status, "unknown");
        assert_eq!(value.utilization_percent, None);
        assert_eq!(value.timestamp, None);
        assert_eq!(value.entity, None);
        assert_eq!(value.pid, None);
        assert_eq!(value.source, "PDH GPU Engine engtype_neural");
    }

    #[cfg(windows)]
    #[test]
    fn live_read_is_attributed_or_unknown() {
        let _initial = read_npu_utilization();
        std::thread::sleep(std::time::Duration::from_millis(100));
        let reading = read_npu_utilization();
        println!("live NPU sample: {reading:?}");
        if reading.status == "available" {
            assert!(reading.entity.as_deref().is_some_and(is_npu_instance));
            assert!(reading.utilization_percent.is_some());
        } else {
            assert_eq!(reading.status, "unknown");
        }
    }
}
