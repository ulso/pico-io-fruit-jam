use dioxus::prelude::*;
use gloo_net::http::Request;
use gloo_timers::future::TimeoutFuture;
use pico_io_hibouair_panel::{
    BleuioStatus, Metric, Sensor, UsbHostStatus, grouped, scanner_summary, seen_label,
    sensor_metrics,
};

const POLL_INTERVAL_MS: u32 = 2_000;
const STATUS_URL: &str = match option_env!("PICO_IO_STATUS_URL") {
    Some(url) => url,
    None => "/api/usb-host/status",
};

fn main() {
    dioxus::launch(App);
}

#[derive(Clone, Default, PartialEq)]
struct PanelState {
    status: Option<UsbHostStatus>,
    error: Option<String>,
}

#[component]
fn App() -> Element {
    let mut panel_state = use_signal(PanelState::default);

    use_future(move || async move {
        loop {
            match load_status().await {
                Ok(status) => panel_state.set(PanelState {
                    status: Some(status),
                    error: None,
                }),
                Err(error) => panel_state.with_mut(|state| state.error = Some(error)),
            }
            TimeoutFuture::new(POLL_INTERVAL_MS).await;
        }
    });

    let state = panel_state.read().clone();
    let status = state.status;
    let bleuio = status.as_ref().and_then(|status| status.bleuio.clone());
    let bridge_connected = status
        .as_ref()
        .is_some_and(|status| status.serial_bridge.client_connected);

    rsx! {
        link { rel: "stylesheet", href: "/apps/hibouair/STYLE.CSS" }
        main { class: "page",
            header { class: "pageHeader",
                div {
                    p { class: "eyebrow", "Pico I/O Fruit Jam app" }
                    h1 { "HibouAir Sensors" }
                }
                p { class: "statusDetail", "Dioxus · updates every 2 seconds" }
            }

            if let Some(error) = state.error {
                p { class: "notice error", "Status update failed: {error}" }
            }

            match bleuio {
                Some(data) => rsx! {
                    HibouAirPanel { data, bridge_connected }
                },
                None if status.is_some() => rsx! {
                    p { class: "notice", "No BleuIO dongle is currently available." }
                },
                None => rsx! {
                    p { class: "notice", "Loading Pico I/O Fruit Jam status…" }
                },
            }
        }
    }
}

#[component]
fn HibouAirPanel(data: BleuioStatus, bridge_connected: bool) -> Element {
    let online = data.available && data.scanning;
    let summary = scanner_summary(&data, bridge_connected);
    let sensor_count = data.sensors.len();
    let count_label = if sensor_count == 1 {
        "1 sensor discovered".to_string()
    } else {
        format!("{sensor_count} sensors discovered")
    };

    rsx! {
        section { class: "panel",
            div { class: "statusRow",
                h2 {
                    span { class: if online { "statusDot online" } else { "statusDot" } }
                    "BleuIO · HibouAir"
                }
                span { class: "statusDetail", "Update #{data.update_count}" }
            }
            div { class: "panelMeta",
                span { "{summary}" }
                span { "{count_label}" }
            }

            if data.sensors.is_empty() {
                p { class: "notice", "Waiting for HibouAir advertisements." }
            } else {
                div { class: "sensorGrid",
                    for sensor in data.sensors {
                        SensorCard {
                            key: "{sensor.id}",
                            sensor,
                            now_ms: data.now_ms,
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn SensorCard(sensor: Sensor, now_ms: u64) -> Element {
    let metrics = sensor_metrics(&sensor);
    let seen = seen_label(now_ms, sensor.last_seen_ms);
    let reports = grouped(sensor.reports);

    rsx! {
        article { class: "sensorCard",
            div { class: "sensorHead",
                strong { "{sensor.sensor_type}" }
                span { "#{sensor.id}" }
            }
            div { class: "sensorValues",
                for metric in metrics {
                    SensorMetric { metric }
                }
            }
            div { class: "sensorMeta", "{seen} · {reports} reports" }
        }
    }
}

#[component]
fn SensorMetric(metric: Metric) -> Element {
    rsx! {
        div { class: "sensorValue",
            span { "{metric.label}" }
            strong {
                "{metric.value}"
                if !metric.unit.is_empty() {
                    " {metric.unit}"
                }
            }
        }
    }
}

async fn load_status() -> Result<UsbHostStatus, String> {
    let response = Request::get(STATUS_URL)
        .header("Cache-Control", "no-cache")
        .send()
        .await
        .map_err(|error| error.to_string())?;
    if !response.ok() {
        return Err(format!("HTTP {}", response.status()));
    }
    response
        .json::<UsbHostStatus>()
        .await
        .map_err(|error| error.to_string())
}
