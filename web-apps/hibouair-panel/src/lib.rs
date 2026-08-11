use serde::Deserialize;

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UsbHostStatus {
    #[serde(default)]
    pub phase: String,
    #[serde(default)]
    pub serial_bridge: SerialBridge,
    pub bleuio: Option<BleuioStatus>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SerialBridge {
    #[serde(default)]
    pub client_connected: bool,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct BleuioStatus {
    #[serde(default)]
    pub available: bool,
    #[serde(default)]
    pub scanning: bool,
    #[serde(default)]
    pub update_count: u64,
    #[serde(default)]
    pub now_ms: u64,
    #[serde(default)]
    pub filter_all: bool,
    #[serde(default)]
    pub filter: Vec<String>,
    #[serde(default)]
    pub sensors: Vec<Sensor>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Sensor {
    #[serde(default)]
    pub id: String,
    #[serde(default, rename = "type")]
    pub sensor_type: String,
    #[serde(default)]
    pub last_seen_ms: u64,
    #[serde(default)]
    pub reports: u64,
    #[serde(default)]
    pub ambient_light: u32,
    #[serde(default)]
    pub noise_db_spl: u32,
    #[serde(default)]
    pub pressure_tenths_hpa: u32,
    #[serde(default)]
    pub temperature_tenths_c: i32,
    #[serde(default)]
    pub humidity_tenths_percent: u32,
    #[serde(default)]
    pub voc_raw: u32,
    #[serde(default)]
    pub voc_type: u8,
    #[serde(default)]
    pub pm1_tenths: u32,
    #[serde(default)]
    pub pm25_tenths: u32,
    #[serde(default)]
    pub pm10_tenths: u32,
    #[serde(default)]
    pub co2_ppm: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Metric {
    pub label: &'static str,
    pub value: String,
    pub unit: &'static str,
}

impl Metric {
    fn new(label: &'static str, value: String, unit: &'static str) -> Self {
        Self { label, value, unit }
    }
}

pub fn scanner_summary(data: &BleuioStatus, bridge_connected: bool) -> String {
    if data.scanning {
        if data.filter_all {
            "Managed HibouAir scan active".into()
        } else {
            let filter = data
                .filter
                .iter()
                .map(|id| format!("#{id}"))
                .collect::<Vec<_>>()
                .join(", ");
            format!("Managed scan · whitelist: {filter}")
        }
    } else if bridge_connected {
        "Managed scan paused · raw TCP client owns BleuIO".into()
    } else {
        "Scanner unavailable".into()
    }
}

pub fn sensor_metrics(sensor: &Sensor) -> Vec<Metric> {
    let mut metrics = vec![
        Metric::new(
            "Temperature",
            format_signed_tenths(sensor.temperature_tenths_c),
            "°C",
        ),
        Metric::new(
            "Humidity",
            format_tenths(sensor.humidity_tenths_percent),
            "%",
        ),
    ];

    if sensor.co2_ppm > 0 || sensor.sensor_type.contains("CO2") {
        metrics.push(Metric::new("CO₂", grouped(sensor.co2_ppm.into()), "ppm"));
    }
    if sensor.pressure_tenths_hpa > 0 {
        metrics.push(Metric::new(
            "Pressure",
            format_tenths(sensor.pressure_tenths_hpa),
            "hPa",
        ));
    }
    if sensor.voc_raw > 0 {
        let (label, value, unit) = match sensor.voc_type {
            0 | 1 => ("VOC raw", grouped(sensor.voc_raw.into()), ""),
            2 => ("VOC", format_hundredths(sensor.voc_raw), "ppm"),
            3 => ("VOC", grouped(sensor.voc_raw.into()), "IAQ"),
            _ => ("VOC", grouped(sensor.voc_raw.into()), ""),
        };
        metrics.push(Metric::new(label, value, unit));
    }
    if sensor.pm1_tenths > 0 || sensor.sensor_type.contains("Particulate") {
        metrics.push(Metric::new(
            "PM1",
            format_tenths(sensor.pm1_tenths),
            "µg/m³",
        ));
        metrics.push(Metric::new(
            "PM2.5",
            format_tenths(sensor.pm25_tenths),
            "µg/m³",
        ));
        metrics.push(Metric::new(
            "PM10",
            format_tenths(sensor.pm10_tenths),
            "µg/m³",
        ));
    }
    if sensor.sensor_type.contains("noise") {
        metrics.push(Metric::new(
            "Noise",
            grouped(sensor.noise_db_spl.into()),
            "dB SPL",
        ));
    }
    if sensor.ambient_light > 0 && !sensor.sensor_type.contains("noise") {
        metrics.push(Metric::new(
            "Ambient light",
            grouped(sensor.ambient_light.into()),
            "lx",
        ));
    }

    metrics
}

pub fn seen_label(now_ms: u64, last_seen_ms: u64) -> String {
    let age_ms = now_ms.saturating_sub(last_seen_ms);
    if age_ms < 1_500 {
        "Seen just now".into()
    } else {
        format!("Seen {} s ago", (age_ms + 500) / 1_000)
    }
}

pub fn grouped(value: u64) -> String {
    let digits = value.to_string();
    let first = digits.len() % 3;
    let mut result = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, byte) in digits.bytes().enumerate() {
        if index != 0 && (index == first || (index > first && (index - first).is_multiple_of(3))) {
            result.push(',');
        }
        result.push(char::from(byte));
    }
    result
}

fn format_signed_tenths(value: i32) -> String {
    let sign = if value < 0 { "-" } else { "" };
    let magnitude = value.unsigned_abs();
    format!("{sign}{}.{:01}", magnitude / 10, magnitude % 10)
}

fn format_tenths(value: u32) -> String {
    format!("{}.{:01}", value / 10, value % 10)
}

fn format_hundredths(value: u32) -> String {
    format!("{}.{:02}", value / 100, value % 100)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_existing_co2_display_rules() {
        let sensor = Sensor {
            sensor_type: "CO2".into(),
            temperature_tenths_c: 185,
            humidity_tenths_percent: 381,
            pressure_tenths_hpa: 10_072,
            co2_ppm: 420,
            voc_raw: 460,
            ambient_light: 88,
            ..Sensor::default()
        };
        let metrics = sensor_metrics(&sensor);
        let labels = metrics
            .iter()
            .map(|metric| metric.label)
            .collect::<Vec<_>>();

        assert_eq!(
            labels,
            [
                "Temperature",
                "Humidity",
                "CO₂",
                "Pressure",
                "VOC raw",
                "Ambient light"
            ]
        );
        assert_eq!(metrics[0].value, "18.5");
        assert_eq!(metrics[3].value, "1007.2");
    }

    #[test]
    fn reports_particulate_zeroes_and_rounds_age() {
        let sensor = Sensor {
            sensor_type: "Particulate matter".into(),
            ..Sensor::default()
        };
        let metrics = sensor_metrics(&sensor);

        assert_eq!(metrics.len(), 5);
        assert_eq!(metrics[2].value, "0.0");
        assert_eq!(seen_label(10_000, 8_501), "Seen just now");
        assert_eq!(seen_label(10_000, 8_500), "Seen 2 s ago");
    }

    #[test]
    fn groups_large_counters() {
        assert_eq!(grouped(0), "0");
        assert_eq!(grouped(999), "999");
        assert_eq!(grouped(1_234), "1,234");
        assert_eq!(grouped(48_157_108), "48,157,108");
    }

    #[test]
    fn parses_the_current_usb_host_contract() {
        let status: UsbHostStatus =
            serde_json::from_str(include_str!("../fixtures/usb-host-status.json")).unwrap();
        let bleuio = status.bleuio.unwrap();

        assert_eq!(status.phase, "BLEUIO_READY");
        assert!(bleuio.scanning);
        assert_eq!(bleuio.sensors.len(), 4);
        assert_eq!(bleuio.sensors[0].id, "22005A");
        assert_eq!(bleuio.sensors[3].pm25_tenths, 0);
    }
}
