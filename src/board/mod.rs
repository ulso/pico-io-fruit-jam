use embassy_rp::Peri;
use embassy_rp::gpio::Output;
use embassy_rp::gpio::{Level, Pin};


#[cfg(feature = "can")]
compile_error!("the Fruit Jam profile does not define CAN hardware");

mod adafruit_fruit_jam;
pub(crate) use adafruit_fruit_jam::*;

pub(crate) fn rp_config() -> embassy_rp::config::Config {
    #[cfg(feature = "pio-usb-host")]
    {
        const SYS_CLOCK_HZ: u32 = 120_000_000;
        let clocks = embassy_rp::clocks::ClockConfig::system_freq(SYS_CLOCK_HZ)
            .expect("valid 120 MHz PLL setup");
        embassy_rp::config::Config::new(clocks)
    }

    #[cfg(not(feature = "pio-usb-host"))]
    {
        Default::default()
    }
}

/// What the status indicator is showing, readable from the host. The red LED
/// already says whether the board finished starting up, but only to someone
/// looking at it; a boot series needs to know before it resets the board again.
#[cfg(feature = "link-measure")]
pub(crate) static READY: portable_atomic::AtomicBool = portable_atomic::AtomicBool::new(false);

pub(crate) struct StatusIndicator {
    output: Option<Output<'static>>,

}

impl StatusIndicator {
    pub(crate) fn active_high<P: Pin>(pin: Peri<'static, P>) -> Self {
        Self {
            output: Some(Output::new(pin, Level::High)),
        }
    }


    pub(crate) fn set_busy(&mut self) {
        #[cfg(feature = "link-measure")]
        READY.store(false, portable_atomic::Ordering::Relaxed);
        if let Some(output) = self.output.as_mut() {
            output.set_high();
        }

    }

    pub(crate) fn set_ready(&mut self) {
        #[cfg(feature = "link-measure")]
        READY.store(true, portable_atomic::Ordering::Relaxed);
        if let Some(output) = self.output.as_mut() {
            output.set_low();
        }

    }
}
