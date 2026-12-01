#!/usr/bin/env bash
# Kept for developers who fetch the resources separately from tauri build.
set -euo pipefail
exec node "$(dirname "$0")/fetch-embedding-model.mjs"
