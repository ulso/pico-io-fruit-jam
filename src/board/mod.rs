use embassy_rp::Peri;
use embassy_rp::gpio::{Level, Output, Pin};

#[cfg(not(feature = "board-adafruit-fruit-jam"))]
compile_error!("pico-io-fruit-jam requires the board-adafruit-fruit-jam feature");

mod adafruit_fruit_jam;
pub(crate) use adafruit_fruit_jam::*;

pub(crate) fn rp_config() -> embassy_rp::config::Config {
    const SYS_CLOCK_HZ: u32 = 120_000_000;
    let clocks = embassy_rp::clocks::ClockConfig::system_freq(SYS_CLOCK_HZ)
        .expect("valid 120 MHz PLL setup");
    embassy_rp::config::Config::new(clocks)
}

pub(crate) struct StatusIndicator {
    output: Output<'static>,
}

impl StatusIndicator {
    pub(crate) fn active_high<P: Pin>(pin: Peri<'static, P>) -> Self {
        Self {
            output: Output::new(pin, Level::High),
        }
    }

    pub(crate) fn set_busy(&mut self) {
        self.output.set_high();
    }

    pub(crate) fn set_ready(&mut self) {
        self.output.set_low();
    }
}
