#!/usr/bin/env bash
# Only wrap the viewer. Cargo also uses the runner for tests and tools.
set -euo pipefail
[[ ${1##*/} == preview-pro-max ]] || exec "$@"

profile=$(cd "$(dirname "$1")" && pwd)
shift
(
  cd "$(dirname "$0")/.."
  id=$(cargo pkgid --locked -p preview-pro-max)
  bash packaging/mac.sh "$profile" "${id##*[@#]}" --dev
)
# Keep the caller's working directory for relative PDF paths.
exec "$profile/bundle/mac-dev/Preview Pro Max.app/Contents/MacOS/preview-pro-max" "$@"
