//! Read-only SPI SD/FAT access for the Adafruit Fruit Jam experiment.
//!
//! The first milestone consumes the card once during boot, before core 1 and
//! the timing-sensitive PIO USB host start. A block-device wrapper rejects all
//! sector writes, including FAT32 FSInfo maintenance performed on close.

use core::fmt;
use core::sync::atomic::{AtomicU32, Ordering};

use defmt::Format;
use embassy_rp::Peri;
use embassy_rp::gpio::{Input, Level, Output, Pull};
use embassy_rp::peripherals::{PIN_33, PIN_34, PIN_35, PIN_36, PIN_39, SPI0};
use embassy_rp::spi::{Blocking, Config as SpiConfig, Spi};
use embedded_hal_bus::spi::ExclusiveDevice;
#[cfg(feature = "fruit-jam-sd-wasm-smoke")]
use embedded_sdmmc::Mode;
use embedded_sdmmc::{
    Block, BlockCount, BlockDevice, BlockIdx, Error as FatError, SdCard, TimeSource, Timestamp,
    VolumeIdx, VolumeManager,
};
#[cfg(feature = "fruit-jam-sd-wasm-smoke")]
use static_cell::StaticCell;

const SD_IDENTIFICATION_HZ: u32 = 400_000;
const SD_TRANSFER_HZ: u32 = 16_000_000;
const SD_STARTUP_CLOCK_BYTES: usize = 10;
#[cfg(feature = "fruit-jam-sd-wasm-smoke")]
const MAX_WASM_BYTES: usize = 4 * 1024;

#[cfg(feature = "fruit-jam-sd-wasm-smoke")]
#[unsafe(link_section = ".wasm_heap.input")]
static SD_WASM_BUFFER: StaticCell<[u8; MAX_WASM_BYTES]> = StaticCell::new();

#[unsafe(link_section = ".wasm_heap.input")]
static SD_BOOT_STATUS: AtomicU32 = AtomicU32::new(STATE_NOT_RUN as u32);

const STATE_MASK: u32 = 0xff;
const DETECT_SAMPLED: u32 = 1 << 8;
const DETECT_HIGH: u32 = 1 << 9;
const DETECT_MASK: u32 = DETECT_SAMPLED | DETECT_HIGH;
const STATE_NOT_RUN: u8 = 0;
const STATE_PROBING: u8 = 1;
const STATE_FAT_READY: u8 = 2;
#[cfg(feature = "fruit-jam-sd-wasm-smoke")]
const STATE_WASM_LOADED: u8 = 3;
#[cfg(feature = "fruit-jam-sd-wasm-smoke")]
const STATE_WASM_PASSED: u8 = 4;
#[cfg(feature = "fruit-jam-sd-wasm-smoke")]
const STATE_WASM_FAILED: u8 = 5;
const STATE_ERROR_BASE: u8 = 0x20;

pub(crate) struct BootStatus {
    pub(crate) detect_high: bool,
    pub(crate) state: &'static str,
}

pub(crate) fn boot_status() -> BootStatus {
    let raw = SD_BOOT_STATUS.load(Ordering::Acquire);
    BootStatus {
        detect_high: raw & DETECT_HIGH != 0,
        state: state_label((raw & STATE_MASK) as u8),
    }
}

fn record_state(state: u8) {
    let detect = SD_BOOT_STATUS.load(Ordering::Relaxed) & DETECT_MASK;
    SD_BOOT_STATUS.store(detect | u32::from(state), Ordering::Release);
}

#[cfg(feature = "fruit-jam-sd-wasm-smoke")]
pub(crate) fn record_wasm_result(passed: bool) {
    let state = if passed {
        STATE_WASM_PASSED
    } else {
        STATE_WASM_FAILED
    };
    record_state(state);
}

pub(crate) struct Hardware {
    spi: Peri<'static, SPI0>,
    sck: Peri<'static, PIN_34>,
    mosi: Peri<'static, PIN_35>,
    miso: Peri<'static, PIN_36>,
    cs: Peri<'static, PIN_39>,
    detect: Peri<'static, PIN_33>,
}

impl Hardware {
    pub(crate) fn new(
        spi: Peri<'static, SPI0>,
        sck: Peri<'static, PIN_34>,
        mosi: Peri<'static, PIN_35>,
        miso: Peri<'static, PIN_36>,
        cs: Peri<'static, PIN_39>,
        detect: Peri<'static, PIN_33>,
    ) -> Self {
        Self {
            spi,
            sck,
            mosi,
            miso,
            cs,
            detect,
        }
    }
}

pub(crate) enum BootOutcome {
    #[cfg(not(feature = "fruit-jam-sd-wasm-smoke"))]
    Mounted { card_bytes: u64 },
    #[cfg(feature = "fruit-jam-sd-wasm-smoke")]
    WasmModule {
        card_bytes: u64,
        module: &'static [u8],
    },
}

#[derive(Clone, Copy, Format)]
#[repr(u8)]
pub(crate) enum Stage {
    StartupClocks,
    CardInit,
    VolumeOpen,
    RootOpen,
    #[cfg(feature = "fruit-jam-sd-wasm-smoke")]
    AppDirectoryOpen,
    #[cfg(feature = "fruit-jam-sd-wasm-smoke")]
    WasmFileOpen,
    #[cfg(feature = "fruit-jam-sd-wasm-smoke")]
    WasmFileSize,
    #[cfg(feature = "fruit-jam-sd-wasm-smoke")]
    WasmFileRead,
    #[cfg(feature = "fruit-jam-sd-wasm-smoke")]
    WasmFileClose,
    #[cfg(feature = "fruit-jam-sd-wasm-smoke")]
    AppDirectoryClose,
    RootClose,
    VolumeClose,
}

fn state_label(state: u8) -> &'static str {
    match state {
        STATE_NOT_RUN => "NOT_RUN",
        STATE_PROBING => "PROBING",
        STATE_FAT_READY => "FAT_READY",
        #[cfg(feature = "fruit-jam-sd-wasm-smoke")]
        STATE_WASM_LOADED => "WASM_LOADED",
        #[cfg(feature = "fruit-jam-sd-wasm-smoke")]
        STATE_WASM_PASSED => "WASM_PASSED",
        #[cfg(feature = "fruit-jam-sd-wasm-smoke")]
        STATE_WASM_FAILED => "WASM_FAILED",
        value if value == STATE_ERROR_BASE + Stage::StartupClocks as u8 => "STARTUP_CLOCKS_ERROR",
        value if value == STATE_ERROR_BASE + Stage::CardInit as u8 => "CARD_INIT_ERROR",
        value if value == STATE_ERROR_BASE + Stage::VolumeOpen as u8 => "VOLUME_OPEN_ERROR",
        value if value == STATE_ERROR_BASE + Stage::RootOpen as u8 => "ROOT_OPEN_ERROR",
        #[cfg(feature = "fruit-jam-sd-wasm-smoke")]
        value if value == STATE_ERROR_BASE + Stage::AppDirectoryOpen as u8 => {
            "APP_DIRECTORY_OPEN_ERROR"
        }
        #[cfg(feature = "fruit-jam-sd-wasm-smoke")]
        value if value == STATE_ERROR_BASE + Stage::WasmFileOpen as u8 => "WASM_FILE_OPEN_ERROR",
        #[cfg(feature = "fruit-jam-sd-wasm-smoke")]
        value if value == STATE_ERROR_BASE + Stage::WasmFileSize as u8 => "WASM_FILE_SIZE_ERROR",
        #[cfg(feature = "fruit-jam-sd-wasm-smoke")]
        value if value == STATE_ERROR_BASE + Stage::WasmFileRead as u8 => "WASM_FILE_READ_ERROR",
        #[cfg(feature = "fruit-jam-sd-wasm-smoke")]
        value if value == STATE_ERROR_BASE + Stage::WasmFileClose as u8 => "WASM_FILE_CLOSE_ERROR",
        #[cfg(feature = "fruit-jam-sd-wasm-smoke")]
        value if value == STATE_ERROR_BASE + Stage::AppDirectoryClose as u8 => {
            "APP_DIRECTORY_CLOSE_ERROR"
        }
        value if value == STATE_ERROR_BASE + Stage::RootClose as u8 => "ROOT_CLOSE_ERROR",
        value if value == STATE_ERROR_BASE + Stage::VolumeClose as u8 => "VOLUME_CLOSE_ERROR",
        _ => "UNKNOWN",
    }
}

fn record_error(stage: Stage) -> Stage {
    record_state(STATE_ERROR_BASE + stage as u8);
    stage
}

#[derive(Debug)]
enum ReadOnlyError<E> {
    Device(E),
    WriteBlocked,
}

impl<E: fmt::Display> fmt::Display for ReadOnlyError<E> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Device(error) => write!(formatter, "{error}"),
            Self::WriteBlocked => formatter.write_str("read-only block device"),
        }
    }
}

impl<E: core::error::Error + 'static> core::error::Error for ReadOnlyError<E> {}

struct ReadOnlyDevice<D>(D);

impl<D> BlockDevice for ReadOnlyDevice<D>
where
    D: BlockDevice,
{
    type Error = ReadOnlyError<D::Error>;

    fn read(&self, blocks: &mut [Block], start_block_idx: BlockIdx) -> Result<(), Self::Error> {
        self.0
            .read(blocks, start_block_idx)
            .map_err(ReadOnlyError::Device)
    }

    fn write(&self, _blocks: &[Block], _start_block_idx: BlockIdx) -> Result<(), Self::Error> {
        Err(ReadOnlyError::WriteBlocked)
    }

    fn num_blocks(&self) -> Result<BlockCount, Self::Error> {
        self.0.num_blocks().map_err(ReadOnlyError::Device)
    }
}

struct FixedTime;

impl TimeSource for FixedTime {
    fn get_timestamp(&self) -> Timestamp {
        Timestamp {
            year_since_1970: 56,
            zero_indexed_month: 0,
            zero_indexed_day: 0,
            hours: 0,
            minutes: 0,
            seconds: 0,
        }
    }
}

#[inline(never)]
pub(crate) fn boot(hardware: Hardware) -> Result<BootOutcome, Stage> {
    let Hardware {
        spi,
        sck,
        mosi,
        miso,
        cs,
        detect,
    } = hardware;

    // Adafruit's board definition uses an internal pull-up and defines HIGH as
    // the inserted level for the Fruit Jam socket's CARD_DETECT contact. Treat
    // this switch as advisory: the SPI card-init response is authoritative.
    let detect = Input::new(detect, Pull::Up);
    let detect_high = detect.is_high();
    let detect = DETECT_SAMPLED | if detect_high { DETECT_HIGH } else { 0 };
    SD_BOOT_STATUS.store(detect | u32::from(STATE_PROBING), Ordering::Release);

    let mut spi_config = SpiConfig::default();
    spi_config.frequency = SD_IDENTIFICATION_HZ;
    let mut spi = Spi::<_, Blocking>::new_blocking(spi, sck, mosi, miso, spi_config);
    let cs = Output::new(cs, Level::High);

    // The SD SPI specification requires at least 74 clocks with CS high before
    // the first command. Ten 0xff bytes provide 80 clocks at 400 kHz.
    spi.blocking_write(&[0xff; SD_STARTUP_CLOCK_BYTES])
        .map_err(|_| record_error(Stage::StartupClocks))?;

    let spi_device = ExclusiveDevice::new(spi, cs, embassy_time::Delay).unwrap();
    let sd_card = SdCard::new(spi_device, embassy_time::Delay);
    let card_bytes = sd_card
        .num_bytes()
        .map_err(|_| record_error(Stage::CardInit))?;
    sd_card.spi(|device| device.bus_mut().set_frequency(SD_TRANSFER_HZ));

    let manager = VolumeManager::new(ReadOnlyDevice(sd_card), FixedTime);
    let volume = manager
        .open_volume(VolumeIdx(0))
        .map_err(|_| record_error(Stage::VolumeOpen))?;
    let root = volume
        .open_root_dir()
        .map_err(|_| record_error(Stage::RootOpen))?;

    #[cfg(feature = "fruit-jam-sd-wasm-smoke")]
    let module = {
        let app_directory = root
            .open_dir("PICOIO")
            .map_err(|_| record_error(Stage::AppDirectoryOpen))?;
        let file = app_directory
            .open_long_name_file_in_dir("SMOKE.WASM", Mode::ReadOnly)
            .map_err(|_| record_error(Stage::WasmFileOpen))?;
        let file_len =
            usize::try_from(file.length()).map_err(|_| record_error(Stage::WasmFileSize))?;
        if file_len == 0 || file_len > MAX_WASM_BYTES {
            return Err(record_error(Stage::WasmFileSize));
        }

        let buffer = SD_WASM_BUFFER.init_with(|| [0; MAX_WASM_BYTES]);
        let mut offset = 0usize;
        while offset < file_len {
            let read = file
                .read(&mut buffer[offset..file_len])
                .map_err(|_| record_error(Stage::WasmFileRead))?;
            if read == 0 {
                return Err(record_error(Stage::WasmFileRead));
            }
            offset = offset
                .checked_add(read)
                .ok_or_else(|| record_error(Stage::WasmFileRead))?;
        }
        if !file.is_eof() {
            return Err(record_error(Stage::WasmFileSize));
        }
        file.close()
            .map_err(|_| record_error(Stage::WasmFileClose))?;
        app_directory
            .close()
            .map_err(|_| record_error(Stage::AppDirectoryClose))?;
        &buffer[..file_len]
    };

    root.close().map_err(|_| record_error(Stage::RootClose))?;

    // embedded-sdmmc updates FAT32's FSInfo sector on volume close, even for
    // read-only file handles. The wrapper rejects that optional maintenance
    // write; all other close errors remain failures.
    match volume.close() {
        Ok(()) | Err(FatError::DeviceError(ReadOnlyError::WriteBlocked)) => {}
        Err(_) => return Err(record_error(Stage::VolumeClose)),
    }

    #[cfg(feature = "fruit-jam-sd-wasm-smoke")]
    {
        record_state(STATE_WASM_LOADED);
        Ok(BootOutcome::WasmModule { card_bytes, module })
    }

    #[cfg(not(feature = "fruit-jam-sd-wasm-smoke"))]
    {
        record_state(STATE_FAT_READY);
        Ok(BootOutcome::Mounted { card_bytes })
    }
}
