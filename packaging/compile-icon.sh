#!/usr/bin/env bash
# Compile the layered macOS icon or verify the prebuilt catalog on CLT-only Macs.
set -euo pipefail
cd "$(dirname "$0")/icons"
export LC_ALL=C
source_hash=$(
  cd PreviewProMax.icon
  for file in icon.json Assets/*; do
    printf '%s' "$file"
    cat "$file"
  done | shasum -a 256 | cut -d ' ' -f1
)

catalog_hash() {
  shasum -a 256 Assets.car | cut -d ' ' -f1
}

compiler=$(xcrun --find actool 2>/dev/null || true)
if [[ ${1:-} == --dev || -z "$compiler" ]] &&
   [[ $(plutil -extract source raw catalog.json) == "$source_hash" &&
      $(plutil -extract catalog raw catalog.json) == "$(catalog_hash)" ]]; then
  exit 0
fi
if [[ -z "$compiler" ]]; then
  echo "Regenerate the icon catalog with Xcode 26+ using bash packaging/compile-icon.sh." >&2
  exit 1
fi

output=$(mktemp -d)
trap 'rm -rf "$output"' EXIT
"$compiler" "$PWD/PreviewProMax.icon" --compile "$output" \
  --output-format human-readable-text --notices --warnings \
  --output-partial-info-plist "$output/Info.plist" \
  --app-icon PreviewProMax --include-all-app-icons \
  --target-device mac --minimum-deployment-target 26.0 --platform macosx </dev/null
cp "$output/Assets.car" .
printf '{\n  "source": "%s",\n  "catalog": "%s"\n}\n' "$source_hash" "$(catalog_hash)" > catalog.json
