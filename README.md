# Pico I/O Fruit Jam

Rust firmware for the [Adafruit Fruit Jam](https://www.adafruit.com/product/6200).
It combines the RP2350B, Fruit Jam's onboard CH334F USB hub, native USB
CDC-NCM networking, STEMMA QT I2C, ADC/SCPI, the microSD socket and small
WebAssembly experiments in one board-specific project.

This repository deliberately targets Fruit Jam only. The original multi-board
firmware remains available as
[pico-io-bridge](https://github.com/ulso/pico-io-bridge), so existing RP2040 and
RP2350 projects and links keep their established build instructions and API.

## Current capabilities

- Native USB CDC-NCM network interface with an onboard DHCP server.
- A UID-derived `10.x.y.0/24` point-to-point subnet, stable MAC addresses and a
  UID-suffixed `pico-io-fruit-jam-<uid6>.local` hostname.
- HTTP status pages and JSON APIs, plus mDNS/DNS-SD discovery.
- SCPI-RAW server on TCP port 5025.
- Four external 12-bit ADC inputs on A0-A3 and the RP2350 temperature sensor.
- STEMMA QT I2C at 400 kHz, with browser and WebSocket access and SCPI drivers
  for the supported sensors.
- PIO USB host on core 1 through Fruit Jam's onboard CH334F hub.
- Managed BleuIO scanning and HibouAir sensor decoding.
- Read-only SD/FAT16/FAT32 access for a reviewed Wasmi guest and SD-hosted web
  applications.
- A Dioxus browser-WASM HibouAir panel served from the SD card.

The Fruit Jam firmware retains the existing Pico I/O Bridge wire protocols and
paths. Moving the board into this repository does not rename `/api/status`,
`/api/usb-host/status`, `/i2c`, `/audio`, `/apps/hibouair/` or the TCP services.

## Hardware map

| Function | Fruit Jam resource |
| --- | --- |
| MCU | RP2350B, Cortex-M33 target |
| Native USB | CDC-NCM device/network link |
| PIO USB host | D+ GP1, D− GP2, VBUS enable GP11 |
| Onboard USB hub | CH334F |
| STEMMA QT | I2C0, SDA GP20, SCL GP21, 400 kHz |
| ADC A0-A3 | GP40-GP43 |
| microSD | SPI0: SCK GP34, MOSI GP35, MISO GP36, CS GP39 |
| SD card detect | GP33, HIGH means inserted |
| Diagnostic UART TX | GP44 |
| Status LED | GP29 |

The PIO host reserves both PIO instances and DMA channel 0 and runs its
executor, enumeration and class transport on core 1. Core 0 runs CDC-NCM,
DHCP/mDNS, HTTP, SCPI, I2C and the optional Wasmi runtime. The hub milestone is
currently designed and tested with exactly one full-speed downstream BleuIO
device; it is not a general multi-device hub manager yet. The generic
CDC-ACM, FTDI, USBTMC, HID/Wi-Spy and UAC1 class implementations remain in the
source and compatibility API as future building blocks, but external devices
using those classes are not hardware-supported by the current one-BleuIO hub
policy.

## Build

The checked-in toolchain pins Rust 1.96.0 and the
`thumbv8m.main-none-eabihf` target. The Fruit Jam board profile is the default,
so the base firmware can be built with:

```console
cargo build --locked --release
```

The equivalent explicit command is:

```console
cargo build --locked --release --no-default-features \
  --target thumbv8m.main-none-eabihf \
  --features board-adafruit-fruit-jam,fruit-jam-pio-trace
```

The complete hardware-tested experimental configuration enables the PIO trace,
read-only SD/FAT access, the SD-loaded Wasmi smoke guest and SD-hosted browser
applications:

```console
cargo build --locked --release --no-default-features \
  --target thumbv8m.main-none-eabihf \
  --features board-adafruit-fruit-jam,fruit-jam-pio-trace,fruit-jam-sd-wasm-smoke,fruit-jam-sd-apps
```

The ELF is written to:

```text
target/thumbv8m.main-none-eabihf/release/pico-io-fruit-jam
```

Create an RP2350 ARM Secure UF2 with `picotool`:

```console
picotool uf2 convert \
  target/thumbv8m.main-none-eabihf/release/pico-io-fruit-jam -t elf \
  pico-io-fruit-jam.uf2 -t uf2 \
  --family rp2350-arm-s --abs-block
```

Hold BOOT/BOOTSEL while connecting or resetting the board, then copy the UF2 to
the mounted `RP2350` drive. `cargo run` uses `scripts/cargo-runner.sh` to make
the same conversion and invoke `picotool load`.

The default baseline includes `fruit-jam-pio-trace`, which selects the
hardware-tested ACK/edge-trace host path on GP6. Omitting it changes the USB
host execution path and requires a new hardware regression test; it is not the
normal known-good build.

## Network use

Connect Fruit Jam's native USB device port to the computer. After CDC-NCM and
DHCP have settled, open the UID-suffixed hostname reported by mDNS, for example:

```text
http://pico-io-fruit-jam-cc6d4f.local/
```

Useful endpoints are:

| Endpoint | Purpose |
| --- | --- |
| `/` | I2C console |
| `/usb-host.html` | USB host and managed BleuIO status |
| `/scpi.html` | SCPI identity and command reference |
| `/api/status` | Firmware, board and interface status JSON |
| `/api/usb-host/status` | USB host and HibouAir status JSON |
| `/apps/hibouair/` | SD-hosted Dioxus HibouAir panel |

TCP services are:

| Port | Protocol |
| ---: | --- |
| 5025 | SCPI-RAW commands handled by Fruit Jam |
| 5026 | Retained generic SCPI-RAW USBTMC bridge endpoint |
| 7000 | Raw serial access to the active BleuIO CDC-ACM device |

Ports and APIs inherited from Pico I/O Bridge remain stable, but their
presence does not override the current one-BleuIO onboard-hub policy. In
particular, attaching an external USBTMC, FTDI, Wi-Spy, HID or audio device is
not a supported Fruit Jam configuration yet.

The DHCP reply intentionally advertises neither a router nor a DNS server.
This keeps the CDC-NCM link local instead of trying to become the computer's
default route. `.local` discovery uses mDNS directly.

The current startup/recovery path still expects a CDC-NCM host to establish the
native USB network link. Reliable charger-only operation, where I2C sensor
collection or a future display keeps running without a network host, is a planned
follow-up and is intentionally separate from this repository cleanup.

## I2C, ADC and SCPI

The I2C WebSocket endpoint remains `/i2c` and supports status, scan, read,
write and write-read requests. `examples/i2c_ws.py` is a minimal client.

SCPI clients connect to the board on port 5025. With PyVISA, use a raw socket
resource and select newline termination:

```python
import pyvisa

rm = pyvisa.ResourceManager("@py")
instrument = rm.open_resource(
    "TCPIP0::pico-io-fruit-jam-cc6d4f.local::5025::SOCKET",
    read_termination="\n",
    write_termination="\n",
)
print(instrument.query("*IDN?"))
```

The examples directory contains active clients for the ADC, supported I2C
sensors and BleuIO/HibouAir. It also retains generic USB serial, USBTMC and
P8055 clients from Pico I/O Bridge as development aids; those do not expand the
current Fruit Jam one-BleuIO support policy.

## SD/FAT32 and the two WASM environments

There are two deliberately separate kinds of WebAssembly in this project:

1. **Device Wasmi guest.** `assets/wasm/pico_io_v1_guest.wasm` is a tiny,
   reviewed `wasm32v1-none` Rust module interpreted by Wasmi on the RP2350. The
   smoke firmware accepts only the byte-identical checked-in module.
2. **Dioxus browser app.** `web-apps/hibouair-panel/src/main.rs` is ordinary
   Rust source compiled to `wasm32-unknown-unknown`. Its generated WebAssembly
   runs in Safari, Edge or another browser, not in the RP2350 Wasmi runtime.

### Build the device guest

```console
cd wasm-apps/hello-rust
env RUSTC_BOOTSTRAP=1 \
  cargo build --locked --release --target wasm32v1-none -Z build-std=core
```

The checked-in module is copied to the SD card as:

```text
/PICOIO/SMOKE.WASM
```

### Build the Dioxus panel

Install Dioxus CLI 0.7.3, then build the panel:

```console
rustup target add wasm32-unknown-unknown --toolchain 1.96.0
cargo install dioxus-cli --version 0.7.3 --locked
cd web-apps/hibouair-panel
dx build --web --release --debug-symbols false --locked
```

Copy the complete contents of
`target/dx/pico-io-hibouair-panel/release/web/public` to the SD card without
flattening the `assets` directory:

```text
/PICOIO/APPS/HIBOUAIR/
  index.html
  APP.JSON
  STYLE.CSS
  ICON01.ICO
  assets/
    pico-io-hibouair-panel-*.js
    pico-io-hibouair-panel_bg-*.wasm
```

The firmware exposes those files read-only at `/apps/hibouair/`. The SD block
wrapper rejects all writes, including FAT32 FSInfo maintenance, so app updates
are made by removing the card and copying files on a computer.

See [the Dioxus panel README](web-apps/hibouair-panel/README.md) and
[the Wasmi experiment notes](docs/WASM_RUNTIME_EXPERIMENT.md) for the exact ABI,
memory and cache details. The historical
[known-good Fruit Jam checkpoint](docs/FRUIT_JAM_KNOWN_GOOD_2026-08-11.md) is
kept unchanged as an audit record from before the repository split.

## Development checks

```console
cargo fmt --all -- --check
cargo build --locked --release
cargo build --locked --release --no-default-features \
  --target thumbv8m.main-none-eabihf \
  --features board-adafruit-fruit-jam,fruit-jam-pio-trace,fruit-jam-sd-wasm-smoke,fruit-jam-sd-apps
export HOST_TARGET="$(rustc -vV | sed -n 's/^host: //p')"
cargo test --manifest-path web-apps/hibouair-panel/Cargo.toml --locked \
  --target "$HOST_TARGET"
```

Hardware changes to the PIO host, core 1 state, Wasmi heap or linker layout
need a real Fruit Jam regression test. The accepted baseline is successful
CH334F and BleuIO enumeration, zero USB errors and a continuously updating
HibouAir panel.

## Safety and scope

- The Wasmi smoke milestone is not an arbitrary app-upload system. It exposes
  only the reviewed `pico_io_v1` ABI and enforces bounded memory and fuel.
- Third-party SD web apps are not trusted or sandboxed yet. The current Dioxus
  panel is project-owned and same-origin.
- RP2350 GPIO and ADC inputs are 3.3 V devices and are not 5 V tolerant.
- USB host class support is descriptor-driven but limited to the tested paths;
  it is not a general desktop USB stack.

## License

MIT
