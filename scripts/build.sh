#!/usr/bin/env bash

set -euo pipefail

STYLUA2="$(command -v stylua2)"
TARGET_DIRECTORY="$(dirname "${STYLUA2}")"
readonly STYLUA2 TARGET_DIRECTORY

cargo build --release

xcp target/release/pullhook "${TARGET_DIRECTORY}/pullhook-latest" --no-progress
echo "Built pullhook and copied to ${TARGET_DIRECTORY}/pullhook-latest"
