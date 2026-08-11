# HibouAir Dioxus panel

This is the first browser-Wasm panel experiment for Pico I/O Fruit Jam. It is a
client-only Dioxus 0.7.3 application which polls the existing read-only
`/api/usb-host/status` endpoint every two seconds and reproduces the current
HibouAir sensor cards.

It does not run under Wasmi on Fruit Jam. The generated WebAssembly executes in
Safari, Edge or another browser. The firmware's device-side Wasmi guest remains
a separate `wasm32v1-none` module and ABI.

## Build

Install the pinned target and build a release bundle:

```console
rustup target add wasm32-unknown-unknown --toolchain 1.96.0
cd web-apps/hibouair-panel
dx build --web --release --debug-symbols false --locked
```

The output is written below
`target/dx/pico-io-hibouair-panel/release/web/public`. The configured base path
is `/apps/hibouair/`, so the generated HTML requests its hashed JavaScript,
WebAssembly and CSS assets below that URL.

The first complete panel build is about 370 kB uncompressed, 151 kB with gzip
level 9, or 125 kB with Brotli quality 11. The exact JavaScript size currently
varies slightly with the build path. These bytes are loaded from the SD card
into the browser; they do not consume Fruit Jam's Wasmi heap or linear memory.

For a local mock or proxy, the status endpoint can be replaced at compile time:

```console
PICO_IO_STATUS_URL=/mock/usb-host-status.json \
  dx build --web --release --debug-symbols false --locked
```

## Scope

The browser application is served by the experimental firmware feature
`fruit-jam-sd-apps`. Build the bundle, then copy the complete contents of its
`public` output directory to the SD card without flattening the `assets`
directory:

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

`ICON01.ICO` is a versioned FAT 8.3 filename containing 16, 32 and 48 pixel
variants. Rebuild it from `artwork/favicon.svg` with ImageMagick when the app
icon changes:

```console
magick -background none -density 256 artwork/favicon.svg \
  -define icon:auto-resize=48,32,16 public/ICON01.ICO
```

The firmware exposes the page at `/apps/hibouair/` and streams files read-only
from FAT32 with bounded memory. WebAssembly receives an immutable cache header;
the entry document, JavaScript, manifest and stylesheet are not cached. Dioxus
currently embeds the build path in its JavaScript glue without changing that
file's generated name, so caching the JavaScript immutably would make later
updates unreliable.

The first SD-served version is project-owned and same-origin. Before third-party
panels are accepted, they must move into a sandboxed iframe and receive bounded,
validated data through a capability broker instead of direct API access.

## Verification

The typed model has host-side unit tests for the API contract and all
sensor-formatting branches. A local same-origin browser test confirmed:

- four HibouAir cards rendered from the fixture status;
- a non-overlapping status request every two seconds;
- a four-column grid at 1280 pixels;
- a one-column grid without horizontal overflow at 390 pixels; and
- no browser console warnings or errors.
