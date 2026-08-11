# HibouAir Dioxus panel

This is the first browser-Wasm panel experiment for Pico I/O Bridge. It is a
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

The first complete panel build is 369,587 bytes uncompressed, 150,515 bytes
with gzip level 9, or 124,270 bytes with Brotli quality 11. These bytes are
loaded from the SD card into the browser; they do not consume Fruit Jam's Wasmi
heap or linear memory.

For a local mock or proxy, the status endpoint can be replaced at compile time:

```console
PICO_IO_STATUS_URL=/mock/usb-host-status.json \
  dx build --web --release --debug-symbols false --locked
```

## Scope

This milestone only supplies and measures the browser application. It does not
yet change the embedded firmware or serve files from the Fruit Jam SD card.
The next firmware milestone needs a read-only streaming SD asset server with
correct MIME types for HTML, JavaScript, CSS and `application/wasm`.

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
