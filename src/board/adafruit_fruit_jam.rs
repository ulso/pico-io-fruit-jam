use core::ptr::addr_of_mut;

use embassy_executor::{Executor, Spawner};
use embassy_rp::bind_interrupts;
use embassy_rp::i2c::{Config as I2cConfig, I2c, InterruptHandler};
use embassy_rp::multicore::{self, Stack};
use embassy_rp::peripherals::{CORE1, FLASH, I2C0, USB};
use embassy_rp::uart::{Blocking, Config as UartConfig, UartTx};
use embassy_rp::{Peri, Peripherals};
use static_cell::StaticCell;

use super::StatusIndicator;
use crate::{i2c, scpi, usb_host};

pub(crate) const BOARD_NAME: &str = "Adafruit Fruit Jam";
pub(crate) const USB_PRODUCT: &str = "Pico I/O Bridge - Adafruit Fruit Jam";
pub(crate) const MDNS_HOST_LABEL: &str = "pico-io-fruit-jam";
pub(crate) const MDNS_SERVICE_INSTANCE: &str = "Pico I/O Bridge - Adafruit Fruit Jam";
pub(crate) const INTERFACE_STARTUP_LOG: &[u8] =
    b"I2C task starting, I2C0 SCL GP21 SDA GP20 at 400 kHz\r\n\
PIO USB host starting, D+ GP1 D- GP2 through onboard CH334F hub, VBUS enable GP11\r\n\
Raw USB serial bridge starting, TCP port 7000\r\n\
USBTMC SCPI bridge starting, TCP port 5026\r\n\
SCPI server starting, ADC A0-A3 on GP40-GP43, TCP port 5025\r\n\
Fruit Jam hub milestone supports downstream full-speed enumeration\r\n";

bind_interrupts!(struct I2cIrqs {
    I2C0_IRQ => InterruptHandler<I2C0>;
});

const CORE1_STACK_SIZE: usize = 16 * 1024;
static mut CORE1_STACK: Stack<CORE1_STACK_SIZE> = Stack::new();
static CORE1_EXECUTOR: StaticCell<Executor> = StaticCell::new();

pub(crate) struct Board {
    pub(crate) flash: Peri<'static, FLASH>,
    pub(crate) usb: Peri<'static, USB>,
    pub(crate) core1: Peri<'static, CORE1>,
    #[cfg(feature = "fruit-jam-sd")]
    pub(crate) sd: crate::sd_card::Hardware,
    pub(crate) uart: UartTx<'static, Blocking>,
    pub(crate) status: StatusIndicator,
    pub(crate) interfaces: Interfaces,
}

pub(crate) struct Interfaces {
    i2c: I2c<'static, I2C0, embassy_rp::i2c::Async>,
    scpi: scpi::Hardware,
    usb_host: usb_host::Hardware,
}

impl Interfaces {
    pub(crate) fn spawn(
        self,
        spawner: Spawner,
        stack: embassy_net::Stack<'static>,
        serial: &'static str,
        core1: Peri<'static, CORE1>,
    ) {
        let Self {
            i2c,
            scpi,
            usb_host,
        } = self;

        multicore::spawn_core1(
            core1,
            unsafe { &mut *addr_of_mut!(CORE1_STACK) },
            move || {
                let executor = CORE1_EXECUTOR.init(Executor::new());
                executor.run(|spawner| {
                    spawner.spawn(usb_host::usb_host_task(usb_host).unwrap());
                })
            },
        );

        spawner.spawn(i2c::i2c0_task(i2c).unwrap());
        spawner.spawn(usb_host::usb_serial_task(stack).unwrap());
        spawner.spawn(usb_host::usbtmc_task(stack).unwrap());
        scpi.spawn(spawner, stack, serial);
    }
}

pub(crate) fn init(p: Peripherals) -> Board {
    let mut i2c_config = I2cConfig::default();
    i2c_config.frequency = i2c::I2C_FREQUENCY;

    Board {
        flash: p.FLASH,
        usb: p.USB,
        core1: p.CORE1,
        #[cfg(feature = "fruit-jam-sd")]
        sd: crate::sd_card::Hardware::new(p.SPI0, p.PIN_34, p.PIN_35, p.PIN_36, p.PIN_39, p.PIN_33),
        // Analog pin A4 (GP44) is otherwise unused by this initial profile.
        // Keeping diagnostics here avoids sending startup text to the
        // ESP32-C6 on GP8/GP9.
        uart: UartTx::new_blocking(p.UART0, p.PIN_44, UartConfig::default()),
        // The red LED is active-low and shares GP29 with the IR receiver.
        status: StatusIndicator::active_high(p.PIN_29),
        interfaces: Interfaces {
            i2c: I2c::new_async(p.I2C0, p.PIN_21, p.PIN_20, I2cIrqs, i2c_config),
            scpi: scpi::Hardware::new(
                p.ADC,
                p.ADC_TEMP_SENSOR,
                p.PIN_40,
                p.PIN_41,
                p.PIN_42,
                p.PIN_43,
            ),
            usb_host: usb_host::Hardware::new(
                p.PIO0,
                p.PIO1,
                p.DMA_CH0,
                p.PIN_1,
                p.PIN_2,
                #[cfg(feature = "fruit-jam-pio-trace")]
                p.PIN_6,
                p.PIN_11,
            ),
        },
    }
}
