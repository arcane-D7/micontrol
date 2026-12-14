use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SensorReading {
    pub name: &'static str,
    pub status: &'static str,
    pub reason: Option<String>,
    pub value: Option<serde_json::Value>,
    pub timestamp: Option<u64>,
    pub source: &'static str,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IshDiagnostics {
    pub consent: bool,
    pub sensors: Vec<SensorReading>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, Default, PartialEq, Eq)]
pub struct IshConsentState {
    pub enabled: bool,
}

pub fn consent_store(
) -> Result<crate::util::state_store::Store<IshConsentState>, crate::util::state_store::StoreError>
{
    use crate::util::state_store::{
        AclPolicy, Store, StoreRegistry, StoreRoot, DEFAULT_STATE_MAX_BYTES,
    };
    Ok(Store::new(StoreRegistry::spec(
        StoreRoot::User,
        "ish_consent",
        1,
        AclPolicy::User,
        DEFAULT_STATE_MAX_BYTES,
    )?))
}

pub fn set_consent(enabled: bool) -> Result<IshDiagnostics, crate::hw::errors::HardwareError> {
    let store = consent_store()
        .map_err(|error| crate::hw::errors::HardwareError::Other(error.to_string()))?;
    store
        .save(&IshConsentState { enabled })
        .map_err(|error| crate::hw::errors::HardwareError::Other(error.to_string()))?;
    if enabled {
        read_diagnostics()
    } else {
        Ok(IshDiagnostics {
            consent: false,
            sensors: Vec::new(),
        })
    }
}

pub fn read_diagnostics() -> Result<IshDiagnostics, crate::hw::errors::HardwareError> {
    let enabled = consent_store()
        .map_err(|error| crate::hw::errors::HardwareError::Other(error.to_string()))?
        .load()
        .map_err(|error| crate::hw::errors::HardwareError::Other(error.to_string()))?
        .unwrap_or_default()
        .enabled;
    if !enabled {
        return Ok(IshDiagnostics {
            consent: false,
            sensors: Vec::new(),
        });
    }
    #[cfg(windows)]
    {
        Ok(read_winrt())
    }
    #[cfg(not(windows))]
    {
        Ok(IshDiagnostics {
            consent: true,
            sensors: unavailable_all("WinRT disponível apenas no Windows"),
        })
    }
}

/// A WinRT reading older than this is not a current measurement: the sensor
/// collection on this platform hands back the last report it received, so a
/// stale timestamp means the stack stopped delivering, not that the value is
/// live. Two days of silence must never render as "available".
const STALE_AFTER_MS: u64 = 60_000;

fn apply_freshness(mut reading: SensorReading, now_ms: u64) -> SensorReading {
    if reading.status != "available" {
        return reading;
    }
    let Some(timestamp) = reading.timestamp else {
        // A value without a timestamp cannot be proven current.
        reading.status = "stale";
        reading.reason =
            Some("Leitura sem timestamp; não é possível provar que é atual".to_owned());
        return reading;
    };
    if now_ms.saturating_sub(timestamp) > STALE_AFTER_MS {
        let age_seconds = now_ms.saturating_sub(timestamp) / 1000;
        reading.status = "stale";
        reading.reason = Some(format!(
            "Última leitura há {age_seconds} s; o sensor existe mas não está a entregar valores novos"
        ));
    }
    reading
}

fn unavailable_all(reason: &str) -> Vec<SensorReading> {
    [
        "Accelerometer",
        "Gyrometer",
        "AmbientLightSensor",
        "Pedometer",
    ]
    .into_iter()
    .map(|name| SensorReading {
        name,
        status: "unavailable",
        reason: Some(reason.to_owned()),
        value: None,
        timestamp: None,
        source: "Windows.Devices.Sensors",
    })
    .collect()
}

#[cfg(windows)]
fn read_winrt() -> IshDiagnostics {
    use windows::Devices::Sensors::{
        Accelerometer, Gyrometer, LightSensor, Pedometer, PedometerStepKind,
    };
    fn timestamp_ms(value: windows::Foundation::DateTime) -> Option<u64> {
        let unix_ticks = value.UniversalTime - 116_444_736_000_000_000;
        u64::try_from(unix_ticks / 10_000).ok()
    }
    let mut sensors = Vec::new();
    match Accelerometer::GetDefault() {
        Ok(sensor) => match sensor.GetCurrentReading() {
            Ok(reading) => sensors.push(SensorReading { name: "Accelerometer", status: "available", reason: None,
                value: Some(serde_json::json!({"x": reading.AccelerationX().ok(), "y": reading.AccelerationY().ok(), "z": reading.AccelerationZ().ok()})), timestamp: reading.Timestamp().ok().and_then(timestamp_ms), source: "Windows.Devices.Sensors" }),
            _ => sensors.push(unknown("Accelerometer", "A leitura WinRT ainda não está disponível")),
        },
        _ => sensors.push(unavailable("Accelerometer", "O dispositivo não expõe este sensor")),
    }
    match Gyrometer::GetDefault() {
        Ok(sensor) => match sensor.GetCurrentReading() {
            Ok(reading) => sensors.push(SensorReading { name: "Gyrometer", status: "available", reason: None,
                value: Some(serde_json::json!({"x": reading.AngularVelocityX().ok(), "y": reading.AngularVelocityY().ok(), "z": reading.AngularVelocityZ().ok()})), timestamp: reading.Timestamp().ok().and_then(timestamp_ms), source: "Windows.Devices.Sensors" }),
            _ => sensors.push(unknown("Gyrometer", "A leitura WinRT ainda não está disponível")),
        },
        _ => sensors.push(unavailable("Gyrometer", "O dispositivo não expõe este sensor")),
    }
    match LightSensor::GetDefault() {
        Ok(sensor) => match sensor.GetCurrentReading() {
            Ok(reading) => sensors.push(SensorReading {
                name: "AmbientLightSensor",
                status: "available",
                reason: None,
                value: Some(serde_json::json!({"illuminanceLux": reading.IlluminanceInLux().ok()})),
                timestamp: reading.Timestamp().ok().and_then(timestamp_ms),
                source: "Windows.Devices.Sensors",
            }),
            _ => sensors.push(unknown(
                "AmbientLightSensor",
                "A leitura WinRT ainda não está disponível",
            )),
        },
        _ => sensors.push(unavailable(
            "AmbientLightSensor",
            "O dispositivo não expõe este sensor",
        )),
    }
    match Pedometer::GetDefaultAsync().and_then(|operation| operation.get()) {
        Ok(sensor) => match sensor
            .GetCurrentReadings()
            .and_then(|readings| readings.Lookup(PedometerStepKind::Walking))
        {
            Ok(reading) => sensors.push(SensorReading {
                name: "Pedometer",
                status: "available",
                reason: None,
                value: Some(serde_json::json!({"walkingSteps": reading.CumulativeSteps().ok()})),
                timestamp: reading.Timestamp().ok().and_then(timestamp_ms),
                source: "Windows.Devices.Sensors",
            }),
            Err(_) => sensors.push(unknown(
                "Pedometer",
                "O pedómetro existe, mas ainda não forneceu uma leitura",
            )),
        },
        Err(_) => sensors.push(unavailable(
            "Pedometer",
            "O dispositivo não expõe este sensor",
        )),
    }
    if sensors.is_empty() {
        return IshDiagnostics {
            consent: true,
            sensors: unavailable_all("Nenhum sensor ISH respondeu"),
        };
    }
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let sensors = sensors
        .into_iter()
        .map(|reading| apply_freshness(reading, now_ms))
        .collect();
    IshDiagnostics {
        consent: true,
        sensors,
    }
}

fn unknown(name: &'static str, reason: &str) -> SensorReading {
    SensorReading {
        name,
        status: "unknown",
        reason: Some(reason.to_owned()),
        value: None,
        timestamp: None,
        source: "Windows.Devices.Sensors",
    }
}
fn unavailable(name: &'static str, reason: &str) -> SensorReading {
    SensorReading {
        name,
        status: "unavailable",
        reason: Some(reason.to_owned()),
        value: None,
        timestamp: None,
        source: "Windows.Devices.Sensors",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unavailable_never_invents_zero_values() {
        for reading in unavailable_all("ausente") {
            assert_eq!(reading.status, "unavailable");
            assert_eq!(reading.value, None);
            assert_eq!(reading.timestamp, None);
        }
    }

    #[test]
    fn consent_defaults_off() {
        assert!(!IshConsentState::default().enabled);
    }

    #[test]
    fn old_or_untimestamped_readings_are_not_available() {
        let reading = SensorReading {
            name: "AmbientLightSensor",
            status: "available",
            reason: None,
            value: Some(serde_json::json!({"illuminanceLux": 0})),
            timestamp: Some(1_000),
            source: "Windows.Devices.Sensors",
        };
        let stale = apply_freshness(reading, 1_000 + STALE_AFTER_MS + 1);
        assert_eq!(stale.status, "stale");
        assert!(stale.reason.is_some());

        let no_timestamp = apply_freshness(
            SensorReading {
                name: "Accelerometer",
                status: "available",
                reason: None,
                value: None,
                timestamp: None,
                source: "Windows.Devices.Sensors",
            },
            5_000,
        );
        assert_eq!(no_timestamp.status, "stale");

        let fresh = apply_freshness(
            SensorReading {
                name: "Accelerometer",
                status: "available",
                reason: None,
                value: None,
                timestamp: Some(5_000),
                source: "Windows.Devices.Sensors",
            },
            5_000 + STALE_AFTER_MS,
        );
        assert_eq!(fresh.status, "available");
    }
}
