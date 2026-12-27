#!/usr/bin/env bash
# Run the native GPUI desktop workstation in development mode.
set -euo pipefail

cd "$(dirname "$0")/.."
exec cargo run --package bayesian-ssh-gpui -- "$@"
