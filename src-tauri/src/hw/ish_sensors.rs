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
    fn xyz(
        x: windows::core::Result<f64>,
        y: windows::core::Result<f64>,
        z: windows::core::Result<f64>,
    ) -> Option<serde_json::Value> {
        let values = [x.ok()?, y.ok()?, z.ok()?];
        values
            .iter()
            .all(|value| value.is_finite())
            .then(|| serde_json::json!({"x": values[0], "y": values[1], "z": values[2]}))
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
}
