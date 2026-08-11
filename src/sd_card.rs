//! Read-only SPI SD/FAT access for the Adafruit Fruit Jam experiment.
//!
//! The first milestone consumes the card once during boot, before core 1 and
//! the timing-sensitive PIO USB host start. A block-device wrapper rejects all
//! sector writes, including FAT32 FSInfo maintenance performed on close.

use core::fmt;
#[cfg(feature = "fruit-jam-sd-apps")]
use core::fmt::Write as _;
use core::sync::atomic::{AtomicU32, Ordering};

use defmt::Format;
#[cfg(feature = "fruit-jam-sd-apps")]
use embassy_net::tcp::{Error as TcpError, TcpSocket};
use embassy_rp::Peri;
use embassy_rp::gpio::{Input, Level, Output, Pull};
use embassy_rp::peripherals::{PIN_33, PIN_34, PIN_35, PIN_36, PIN_39, SPI0};
use embassy_rp::spi::{Blocking, Config as SpiConfig, Spi};
#[cfg(feature = "fruit-jam-sd-apps")]
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
#[cfg(feature = "fruit-jam-sd-apps")]
use embassy_sync::mutex::Mutex;
#[cfg(feature = "fruit-jam-sd-apps")]
use embassy_sync::once_lock::OnceLock;
use embedded_hal_bus::spi::ExclusiveDevice;
#[cfg(any(feature = "fruit-jam-sd-apps", feature = "fruit-jam-sd-wasm-smoke"))]
use embedded_sdmmc::Mode;
use embedded_sdmmc::{
    Block, BlockCount, BlockDevice, BlockIdx, Error as FatError, SdCard, TimeSource, Timestamp,
    VolumeIdx, VolumeManager,
};
#[cfg(feature = "fruit-jam-sd-apps")]
use embedded_sdmmc::{RawDirectory, RawFile, RawVolume};
#[cfg(feature = "fruit-jam-sd-wasm-smoke")]
use static_cell::StaticCell;

const SD_IDENTIFICATION_HZ: u32 = 400_000;
const SD_TRANSFER_HZ: u32 = 16_000_000;
const SD_STARTUP_CLOCK_BYTES: usize = 10;
#[cfg(feature = "fruit-jam-sd-wasm-smoke")]
const MAX_WASM_BYTES: usize = 4 * 1024;
#[cfg(feature = "fruit-jam-sd-apps")]
const WEB_ASSET_CHUNK_BYTES: usize = 512;
#[cfg(feature = "fruit-jam-sd-apps")]
const WEB_HEADER_BYTES: usize = 768;

#[cfg(feature = "fruit-jam-sd-wasm-smoke")]
#[unsafe(link_section = ".wasm_heap.input")]
static SD_WASM_BUFFER: StaticCell<[u8; MAX_WASM_BYTES]> = StaticCell::new();

#[unsafe(link_section = ".wasm_heap.input")]
static SD_BOOT_STATUS: AtomicU32 = AtomicU32::new(STATE_NOT_RUN as u32);

#[cfg(feature = "fruit-jam-sd-apps")]
#[derive(Clone, Copy)]
pub(crate) enum WebAsset<'a> {
    Index,
    Manifest,
    Stylesheet,
    Icon,
    JavaScript(&'a str),
    Wasm(&'a str),
}

#[cfg(feature = "fruit-jam-sd-apps")]
impl<'a> WebAsset<'a> {
    pub(crate) fn parse(relative_path: &'a str) -> Option<Self> {
        match relative_path {
            "" | "index.html" => Some(Self::Index),
            "APP.JSON" => Some(Self::Manifest),
            "STYLE.CSS" => Some(Self::Stylesheet),
            "ICON01.ICO" => Some(Self::Icon),
            path => {
                let name = path.strip_prefix("assets/")?;
                if !valid_hashed_asset_name(name) {
                    return None;
                }
                if name.starts_with("pico-io-hibouair-panel-") && name.ends_with(".js") {
                    Some(Self::JavaScript(name))
                } else if name.starts_with("pico-io-hibouair-panel_bg-") && name.ends_with(".wasm")
                {
                    Some(Self::Wasm(name))
                } else {
                    None
                }
            }
        }
    }

    fn file_name(self) -> &'a str {
        match self {
            Self::Index => "index.html",
            Self::Manifest => "APP.JSON",
            Self::Stylesheet => "STYLE.CSS",
            Self::Icon => "ICON01.ICO",
            Self::JavaScript(name) | Self::Wasm(name) => name,
        }
    }

    fn is_immutable(self) -> bool {
        matches!(self, Self::Icon | Self::Wasm(_))
    }

    fn is_html(self) -> bool {
        matches!(self, Self::Index)
    }

    fn in_assets_directory(self) -> bool {
        matches!(self, Self::JavaScript(_) | Self::Wasm(_))
    }

    fn uses_short_file_name(self) -> bool {
        matches!(self, Self::Stylesheet | Self::Icon)
    }

    fn content_type(self) -> &'static str {
        match self {
            Self::Index => "text/html; charset=utf-8",
            Self::Manifest => "application/json",
            Self::Stylesheet => "text/css; charset=utf-8",
            Self::Icon => "image/x-icon",
            Self::JavaScript(_) => "text/javascript; charset=utf-8",
            Self::Wasm(_) => "application/wasm",
        }
    }
}

#[cfg(feature = "fruit-jam-sd-apps")]
fn valid_hashed_asset_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 96
        && !name.starts_with('.')
        && !name.contains("..")
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
}

#[cfg(feature = "fruit-jam-sd-apps")]
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum WebAssetResult {
    Served,
    Unavailable,
    NotFound,
    StorageError,
}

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
    pub(crate) web_assets: bool,
}

pub(crate) fn boot_status() -> BootStatus {
    let raw = SD_BOOT_STATUS.load(Ordering::Acquire);
    BootStatus {
        detect_high: raw & DETECT_HIGH != 0,
        state: state_label((raw & STATE_MASK) as u8),
        #[cfg(feature = "fruit-jam-sd-apps")]
        web_assets: SD_WEB_ASSET_STORE.try_get().is_some(),
        #[cfg(not(feature = "fruit-jam-sd-apps"))]
        web_assets: false,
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
    #[cfg(feature = "fruit-jam-sd-apps")]
    AssetStoreInit,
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
        #[cfg(feature = "fruit-jam-sd-apps")]
        value if value == STATE_ERROR_BASE + Stage::AssetStoreInit as u8 => {
            "ASSET_STORE_INIT_ERROR"
        }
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

type SdSpi = Spi<'static, SPI0, Blocking>;
type SdBusDevice = ExclusiveDevice<SdSpi, Output<'static>, embassy_time::Delay>;
type Card = SdCard<SdBusDevice, embassy_time::Delay>;
type ReadOnlyCard = ReadOnlyDevice<Card>;
type CardManager = VolumeManager<ReadOnlyCard, FixedTime, 2, 1, 1>;
#[cfg(feature = "fruit-jam-sd-apps")]
type CardError = FatError<<ReadOnlyCard as BlockDevice>::Error>;

#[cfg(feature = "fruit-jam-sd-apps")]
struct AssetStore {
    manager: CardManager,
    volume: RawVolume,
    stream: [u8; WEB_ASSET_CHUNK_BYTES],
    header: [u8; WEB_HEADER_BYTES],
}

#[cfg(feature = "fruit-jam-sd-apps")]
type AssetStoreMutex = Mutex<CriticalSectionRawMutex, AssetStore>;

#[cfg(feature = "fruit-jam-sd-apps")]
#[used]
#[unsafe(link_section = ".wasm_heap.sd_assets")]
static SD_WEB_ASSET_STORE: OnceLock<AssetStoreMutex> = OnceLock::new();

#[cfg(feature = "fruit-jam-sd-apps")]
fn install_web_asset_store(manager: CardManager, volume: RawVolume) -> Result<(), ()> {
    SD_WEB_ASSET_STORE
        .init(Mutex::new(AssetStore {
            manager,
            volume,
            stream: [0; WEB_ASSET_CHUNK_BYTES],
            header: [0; WEB_HEADER_BYTES],
        }))
        .map_err(|_| ())
}

#[cfg(feature = "fruit-jam-sd-apps")]
fn descend_directory(
    manager: &CardManager,
    directory: RawDirectory,
    name: &str,
) -> Result<RawDirectory, CardError> {
    match manager.open_dir(directory, name) {
        Ok(child) => match manager.close_dir(directory) {
            Ok(()) => Ok(child),
            Err(error) => {
                let _ = manager.close_dir(child);
                Err(error)
            }
        },
        Err(error) => {
            let _ = manager.close_dir(directory);
            Err(error)
        }
    }
}

#[cfg(feature = "fruit-jam-sd-apps")]
fn open_web_asset_file(
    manager: &CardManager,
    volume: RawVolume,
    asset: WebAsset<'_>,
) -> Result<RawFile, CardError> {
    let root = manager.open_root_dir(volume)?;
    let picoio = descend_directory(manager, root, "PICOIO")?;
    let apps = descend_directory(manager, picoio, "APPS")?;
    let hibouair = descend_directory(manager, apps, "HIBOUAIR")?;
    let directory = if asset.in_assets_directory() {
        descend_directory(manager, hibouair, "ASSETS")?
    } else {
        hibouair
    };
    let opened = if asset.uses_short_file_name() {
        manager.open_file_in_dir(directory, asset.file_name(), Mode::ReadOnly)
    } else {
        manager.open_long_name_file_in_dir(directory, asset.file_name(), Mode::ReadOnly)
    };
    match opened {
        Ok(raw_file) => {
            if let Err(error) = manager.close_dir(directory) {
                let _ = manager.close_file(raw_file);
                return Err(error);
            }
            Ok(raw_file)
        }
        Err(error) => {
            let _ = manager.close_dir(directory);
            Err(error)
        }
    }
}

#[cfg(feature = "fruit-jam-sd-apps")]
struct SliceWriter<'a> {
    bytes: &'a mut [u8],
    len: usize,
}

#[cfg(feature = "fruit-jam-sd-apps")]
impl<'a> SliceWriter<'a> {
    fn new(bytes: &'a mut [u8]) -> Self {
        Self { bytes, len: 0 }
    }
}

#[cfg(feature = "fruit-jam-sd-apps")]
impl fmt::Write for SliceWriter<'_> {
    fn write_str(&mut self, value: &str) -> fmt::Result {
        let end = self.len.checked_add(value.len()).ok_or(fmt::Error)?;
        let output = self.bytes.get_mut(self.len..end).ok_or(fmt::Error)?;
        output.copy_from_slice(value.as_bytes());
        self.len = end;
        Ok(())
    }
}

#[cfg(feature = "fruit-jam-sd-apps")]
async fn socket_write_all(socket: &mut TcpSocket<'_>, mut bytes: &[u8]) -> Result<(), TcpError> {
    while !bytes.is_empty() {
        let written = socket.write(bytes).await?;
        if written == 0 {
            return Err(TcpError::ConnectionReset);
        }
        bytes = &bytes[written..];
    }
    Ok(())
}

#[cfg(feature = "fruit-jam-sd-apps")]
fn write_web_asset_header(
    output: &mut [u8],
    asset: WebAsset<'_>,
    content_length: u32,
) -> Result<usize, fmt::Error> {
    let mut header = SliceWriter::new(output);
    write!(
        header,
        "HTTP/1.1 200 OK\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\nX-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\nCross-Origin-Resource-Policy: same-origin\r\n",
        asset.content_type(),
        content_length
    )?;
    if asset.is_immutable() {
        header.write_str("Cache-Control: public, max-age=31536000, immutable\r\n")?;
    } else {
        header.write_str("Cache-Control: no-store\r\n")?;
    }
    if asset.is_html() {
        header.write_str(
            "Content-Security-Policy: default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; connect-src 'self'; style-src 'self'; img-src 'self' data:; font-src 'self'; object-src 'none'; base-uri 'none'; form-action 'none'; frame-ancestors 'self'; worker-src 'none'; manifest-src 'none'\r\nX-Frame-Options: SAMEORIGIN\r\n",
        )?;
    }
    header.write_str("\r\n")?;
    Ok(header.len)
}

#[cfg(feature = "fruit-jam-sd-apps")]
fn classify_open_error(error: CardError) -> WebAssetResult {
    if matches!(error, FatError::NotFound) {
        WebAssetResult::NotFound
    } else {
        WebAssetResult::StorageError
    }
}

#[cfg(feature = "fruit-jam-sd-apps")]
pub(crate) async fn serve_web_asset(
    socket: &mut TcpSocket<'_>,
    asset: WebAsset<'_>,
    head_only: bool,
) -> Result<WebAssetResult, TcpError> {
    let Some(store) = SD_WEB_ASSET_STORE.try_get() else {
        return Ok(WebAssetResult::Unavailable);
    };
    let mut store = store.lock().await;
    let AssetStore {
        manager,
        volume,
        stream,
        header,
    } = &mut *store;
    let file = match open_web_asset_file(manager, *volume, asset) {
        Ok(file) => file,
        Err(error) => return Ok(classify_open_error(error)),
    };
    let content_length = match manager.file_length(file) {
        Ok(length) => length,
        Err(_) => {
            let _ = manager.close_file(file);
            return Ok(WebAssetResult::StorageError);
        }
    };

    let mut first_len = 0usize;
    if !head_only && content_length != 0 {
        first_len = match manager.read(file, stream) {
            Ok(0) | Err(_) => {
                let _ = manager.close_file(file);
                return Ok(WebAssetResult::StorageError);
            }
            Ok(length) => length,
        };
    }

    let header_len = match write_web_asset_header(header, asset, content_length) {
        Ok(length) => length,
        Err(_) => {
            let _ = manager.close_file(file);
            return Ok(WebAssetResult::StorageError);
        }
    };
    if let Err(error) = socket_write_all(socket, &header[..header_len]).await {
        let _ = manager.close_file(file);
        return Err(error);
    }
    if head_only {
        let _ = manager.close_file(file);
        return Ok(WebAssetResult::Served);
    }

    let mut sent = first_len as u32;
    if first_len != 0 {
        if let Err(error) = socket_write_all(socket, &stream[..first_len]).await {
            let _ = manager.close_file(file);
            return Err(error);
        }
    }
    while sent < content_length {
        embassy_futures::yield_now().await;
        let remaining = usize::try_from(content_length - sent).unwrap_or(usize::MAX);
        let requested = remaining.min(stream.len());
        let length = match manager.read(file, &mut stream[..requested]) {
            Ok(0) | Err(_) => {
                let _ = manager.close_file(file);
                socket.abort();
                return Err(TcpError::ConnectionReset);
            }
            Ok(length) => length,
        };
        sent = sent.saturating_add(length as u32);
        if let Err(error) = socket_write_all(socket, &stream[..length]).await {
            let _ = manager.close_file(file);
            return Err(error);
        }
    }
    if sent != content_length {
        let _ = manager.close_file(file);
        socket.abort();
        return Err(TcpError::ConnectionReset);
    }
    if manager.close_file(file).is_err() {
        socket.abort();
        return Err(TcpError::ConnectionReset);
    }
    Ok(WebAssetResult::Served)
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

    let manager = CardManager::new_with_limits(ReadOnlyDevice(sd_card), FixedTime, 5000);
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

    #[cfg(feature = "fruit-jam-sd-apps")]
    {
        let raw_volume = volume.to_raw_volume();
        install_web_asset_store(manager, raw_volume)
            .map_err(|_| record_error(Stage::AssetStoreInit))?;
    }

    #[cfg(not(feature = "fruit-jam-sd-apps"))]
    {
        // embedded-sdmmc updates FAT32's FSInfo sector on volume close, even
        // for read-only file handles. The wrapper rejects that optional
        // maintenance write; all other close errors remain failures.
        match volume.close() {
            Ok(()) | Err(FatError::DeviceError(ReadOnlyError::WriteBlocked)) => {}
            Err(_) => return Err(record_error(Stage::VolumeClose)),
        }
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
