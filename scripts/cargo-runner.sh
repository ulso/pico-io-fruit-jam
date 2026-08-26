#!/bin/sh

set -eu

if [ "$#" -lt 1 ]; then
    echo "usage: cargo-runner.sh <firmware-elf>" >&2
    exit 2
fi

firmware=$1
shift

if ! command -v picotool >/dev/null 2>&1; then
    echo "picotool is required to flash RP2350 firmware" >&2
    exit 127
fi

uf2=$(mktemp "${TMPDIR:-/tmp}/pico-io-fruit-jam.XXXXXX")
trap 'rm -f "$uf2"' EXIT HUP INT TERM

picotool uf2 convert \
    "$firmware" -t elf \
    "$uf2" -t uf2 \
    --family rp2350-arm-s \
    --abs-block

if [ "${PICO_IO_RUNNER_DRY_RUN:-0}" = "1" ]; then
    echo "dry run: picotool load -u -v -x $uf2 -t uf2"
    exit 0
fi

picotool load -u -v -x "$uf2" -t uf2
