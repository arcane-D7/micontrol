use serde::Serialize;

pub const EC_LOG_RECORD_SIZE: usize = 8;
pub const EC_LOG_CAPACITY: usize = 416;
pub const EC_LOG_SOURCE: &str = "XiaomiEcIo GETCOUNT/READPAGE";
pub const EC_LOG_UNAVAILABLE_REASON: &str =
    "The installed IoTDriver/ecram_service only reads fixed physical ranges; GETCOUNT/READPAGE is not supported. The EC log window is not readable through this driver path.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EcLogChannel {
    FanRpm,
    FanDuty,
    Temperature,
    ThermalState,
    BatteryPercent,
    ChargerState,
    StartupState,
    Unknown(u16),
}

impl EcLogChannel {
    pub fn classify(code: u16) -> Self {
        match code {
            0x1180 => Self::FanRpm,
            0x1280 => Self::FanDuty,
            0x0380 => Self::Temperature,
            0x0381 => Self::ThermalState,
            0x1584 => Self::BatteryPercent,
            0x1684 => Self::ChargerState,
            0x0181 | 0x0281 => Self::StartupState,
            other => Self::Unknown(other),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EcLogRecord {
    pub timestamp: u32,
    pub code: u16,
    pub value: u16,
    pub channel: EcLogChannel,
}

#[derive(Debug, Clone, PartialEq)]
pub struct EcLogAggregate {
    pub latest_timestamp: Option<u32>,
    pub rpm: Option<u16>,
    pub duty_code: Option<u16>,
    pub duty_percent: Option<f32>,
    pub temperature_celsius: Option<f32>,
    pub unknown_codes: Vec<u16>,
    pub stale: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct EcLogDiagnostics {
    pub status: &'static str,
    pub source: &'static str,
    pub timestamp: Option<u32>,
    pub reason: Option<&'static str>,
}

pub fn unavailable_diagnostics() -> EcLogDiagnostics {
    EcLogDiagnostics {
        status: "unavailable",
        source: EC_LOG_SOURCE,
        timestamp: None,
        reason: Some(EC_LOG_UNAVAILABLE_REASON),
    }
}

pub fn page_readable(page_count: u16, readable_pages: usize) -> Result<(), &'static str> {
    if page_count < 2 {
        return Err("The active page is not readable until the log contains at least two pages.");
    }
    if readable_pages == 0 {
        return Err("The log reports pages, but no page was readable.");
    }
    Ok(())
}

pub fn parse_records(bytes: &[u8]) -> Result<Vec<EcLogRecord>, &'static str> {
    if !bytes.len().is_multiple_of(EC_LOG_RECORD_SIZE) {
        return Err("EC log data length is not a multiple of eight bytes.");
    }
    if bytes.len() / EC_LOG_RECORD_SIZE > EC_LOG_CAPACITY {
        return Err("EC log data exceeds the 416-record firmware capacity.");
    }
    Ok(bytes
        .chunks_exact(EC_LOG_RECORD_SIZE)
        .map(|record| {
            let code = u16::from_le_bytes([record[4], record[5]]);
            EcLogRecord {
                timestamp: u32::from_be_bytes([record[0], record[1], record[2], record[3]]),
                code,
                value: u16::from_le_bytes([record[6], record[7]]),
                channel: EcLogChannel::classify(code),
            }
        })
        .collect())
}

/// Aggregates event values; a caller marks an unchanged newest timestamp stale.
/// Duty percentages are shown only when the caller explicitly supplies a calibrated scale.
pub fn aggregate_records(
    records: &[EcLogRecord],
    previous_timestamp: Option<u32>,
    calibrated_duty_period: Option<u16>,
) -> EcLogAggregate {
    let mut result = EcLogAggregate {
        latest_timestamp: records.iter().map(|record| record.timestamp).max(),
        rpm: None,
        duty_code: None,
        duty_percent: None,
        temperature_celsius: None,
        unknown_codes: Vec::new(),
        stale: false,
    };
    for record in records {
        match record.channel {
            EcLogChannel::FanRpm => result.rpm = Some(record.value),
            EcLogChannel::FanDuty => {
                result.duty_code = Some(record.value);
                result.duty_percent = calibrated_duty_period
                    .filter(|period| *period > 0)
                    .filter(|_| record.value != 1)
                    .map(|period| (f32::from(record.value) * 100.0) / f32::from(period));
            }
            EcLogChannel::Temperature => {
                result.temperature_celsius = Some(f32::from(record.value) / 10.0)
            }
            EcLogChannel::Unknown(code) => result.unknown_codes.push(code),
            _ => {}
        }
    }
    result.stale =
        result.latest_timestamp.is_some() && result.latest_timestamp == previous_timestamp;
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(timestamp: u32, code: u16, value: u16) -> [u8; 8] {
        let mut bytes = [0; 8];
        bytes[..4].copy_from_slice(&timestamp.to_be_bytes());
        bytes[4..6].copy_from_slice(&code.to_le_bytes());
        bytes[6..8].copy_from_slice(&value.to_le_bytes());
        bytes
    }

    #[test]
    fn parses_protocol_endianness_and_aggregates_channels() {
        let mut fixture = Vec::new();
        fixture.extend(record(0x0102_0304, 0x1180, 5206));
        fixture.extend(record(0x0102_0305, 0x1280, 1792));
        fixture.extend(record(0x0102_0306, 0x0380, 225));
        fixture.extend(record(0x0102_0307, 0x7788, 42));
        let records = parse_records(&fixture).unwrap();
        let aggregate = aggregate_records(&records, None, Some(2048));
        assert_eq!(records.len(), 4);
        assert_eq!(records[0].timestamp, 0x0102_0304);
        assert_eq!(aggregate.rpm, Some(5206));
        assert_eq!(aggregate.duty_code, Some(1792));
        assert_eq!(aggregate.duty_percent, Some(87.5));
        assert_eq!(aggregate.temperature_celsius, Some(22.5));
        assert_eq!(aggregate.unknown_codes, vec![0x7788]);
    }

    #[test]
    fn duty_is_raw_until_scale_is_calibrated_and_auto_is_not_zero_percent() {
        let bytes = [record(1, 0x1280, 1280), record(2, 0x1280, 1)].concat();
        let records = parse_records(&bytes).unwrap();
        assert_eq!(aggregate_records(&records, None, None).duty_percent, None);
        let calibrated = aggregate_records(&records[..1], None, Some(2048));
        assert_eq!(calibrated.duty_percent, Some(62.5));
        assert_eq!(
            aggregate_records(&records[1..], None, Some(2048)).duty_percent,
            None
        );
    }

    #[test]
    fn active_page_and_single_page_logs_are_unavailable() {
        assert!(page_readable(1, 0).is_err());
        assert!(page_readable(1, 1).is_err());
        assert!(page_readable(2, 0).is_err());
        assert!(page_readable(2, 1).is_ok());
    }

    #[test]
    fn unchanged_snapshot_is_stale_and_unavailable_has_a_reason() {
        let records = parse_records(&record(100, 0x1180, 3429)).unwrap();
        assert!(aggregate_records(&records, Some(100), None).stale);
        assert!(!aggregate_records(&records, Some(99), None).stale);
        let status = unavailable_diagnostics();
        assert_eq!(status.status, "unavailable");
        assert!(status.reason.is_some());
    }

    #[test]
    fn rejects_logs_over_the_firmware_capacity() {
        let within_capacity: Vec<u8> = (0..EC_LOG_CAPACITY)
            .flat_map(|timestamp| record(timestamp as u32, 0x1180, 5206))
            .collect();
        assert_eq!(
            parse_records(&within_capacity).unwrap().len(),
            EC_LOG_CAPACITY
        );

        let bytes: Vec<u8> = (0..=EC_LOG_CAPACITY)
            .flat_map(|timestamp| record(timestamp as u32, 0x1180, 5206))
            .collect();
        assert!(parse_records(&bytes).is_err());
    }

    #[test]
    fn rejects_partial_records() {
        assert!(parse_records(&[0; 7]).is_err());
    }
}
