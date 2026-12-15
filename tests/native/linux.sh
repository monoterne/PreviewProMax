# Exercise the installed desktop entry and single-instance forwarding on an isolated display.
set -euo pipefail
fixture=${1:?Pass the path to the smoke test PDF}
work=$(mktemp -d)
cleanup() {
  if (( $? != 0 )); then
    echo "X11 smoke test failed at line $1" >&2
    if [[ -n "${window:-}" ]]; then xdotool getwindowgeometry "$window" >&2 || true; fi
    if [[ -f "${session:-}" ]]; then cat "$session" >&2; fi
  fi
  if [[ "${viewer:-}" =~ ^[1-9][0-9]+$ ]]; then kill "$viewer" 2>/dev/null || true; fi
  # dbus-run-session outlives this script. Detach just its document
  # portal in our private runtime directory before deleting the profile.
  local doc="$work/runtime/doc"
  if [[ -d "$doc" ]] && mountpoint -q "$doc"; then
    local helper=fusermount3
    if ! command -v "$helper" >/dev/null; then helper=fusermount; fi
    "$helper" -uz "$doc"
  fi
  rm -rf --one-file-system -- "$work"
}
trap 'cleanup "$LINENO"' EXIT
export XDG_CONFIG_HOME="$work/config" XDG_DATA_HOME="$work/data" XDG_CACHE_HOME="$work/cache"
export XDG_RUNTIME_DIR="$work/runtime"
mkdir -m 700 "$XDG_RUNTIME_DIR"
unset WAYLAND_DISPLAY
export LIBGL_ALWAYS_SOFTWARE=1 PPM_PROFILE_DIR="$work/profile"
# The session bus starts before xvfb-run sets DISPLAY and XAUTHORITY.
if [[ -n "${DBUS_SESSION_BUS_ADDRESS:-}" ]] && command -v dbus-update-activation-environment >/dev/null; then
  dbus-update-activation-environment DISPLAY XAUTHORITY XDG_RUNTIME_DIR
fi
desktop='/usr/share/applications/preview-pro-max.desktop'
desktop-file-validate "$desktop"
grep -q '^MimeType=.*application/pdf;' "$desktop"
grep -Fxq 'Icon=preview-pro-max' "$desktop"
test -s /usr/share/icons/hicolor/128x128/apps/preview-pro-max.png
grep -Fxq 'NoDisplay=true' '/usr/share/applications/Preview Pro Max.desktop'
mkdir -p "$work/other"
cp "$fixture" "$work/first file.pdf"
cp "$work/first file.pdf" "$work/second.pdf"
cp "$work/first file.pdf" "$work/other/forwarded file.pdf"
session="$PPM_PROFILE_DIR/sessions.json"
wait_for_session() {
  local i
  for ((i=0; i<120; i++)); do
    if jq -e "$@" "$session" >/dev/null 2>&1; then
      return
    fi
    sleep 0.5
  done
  echo "Timed out waiting for saved session to match $*" >&2
  return 1
}

wait_for_tabs() {
  wait_for_session --argjson paths "$1" --argjson after "${2:-0}" '
    .windows | length == 1 and .[0].updated > $after and (.[0].tabs | map(.path)) == $paths
  '
}

preview-pro-max --smoke-test
timeout 90 preview-pro-max --ui-test "$work/ui-passed"
grep -Fxq ok "$work/ui-passed"

echo 'Checking desktop launch and document forwarding'
gio launch "$desktop" "$work/first file.pdf" "$work/second.pdf"
window=$(timeout 60 xdotool search --sync --onlyvisible --limit 1 --name 'Preview Pro Max$')
viewer=$(xdotool getwindowpid "$window")
[[ "$viewer" =~ ^[1-9][0-9]+$ ]]
wait_for_tabs "$(jq -cn --args '$ARGS.positional' "$work/first file.pdf" "$work/second.pdf")"
(cd "$work/other" && timeout 30 preview-pro-max 'forwarded file.pdf')
all_tabs=$(jq -cn --args '$ARGS.positional' "$work/first file.pdf" "$work/second.pdf" "$work/other/forwarded file.pdf")
wait_for_tabs "$all_tabs"

echo 'Checking saved window position and size after relaunch'
xdotool windowmove "$window" 80 60
xdotool windowsize "$window" 900 620
frame_filter='.windows[0].frame | .kind == "desktop" and .position == [80, 60] and .size == [900, 620]'
wait_for_session "$frame_filter"
kill "$viewer"
unset viewer
for ((i=0; i<60; i++)); do
  if ! xdotool getwindowname "$window" >/dev/null 2>&1; then break; fi
  sleep 0.25
done
if xdotool getwindowname "$window" >/dev/null 2>&1; then
  echo "Original window is still open" >&2
  exit 1
fi
last_update=$(jq -er '.windows[0].updated' "$session")
preview-pro-max &
viewer=$!
window=$(timeout 30 xdotool search --sync --all --onlyvisible --limit 1 --pid "$viewer" --name 'Preview Pro Max$')
# X11 maps the window before GPUI reapplies the saved frame. Check both the
# next persisted session and the actual server geometry after restoration.
wait_for_tabs "$all_tabs" "$last_update"
wait_for_session "$frame_filter"
for ((i=0; i<60; i++)); do
  geometry=$(xdotool getwindowgeometry --shell "$window" | awk -F= '
    { value[$1]=$2 }
    END { print value["X"], value["Y"], value["WIDTH"], value["HEIGHT"] }
  ')
  if [[ "$geometry" == "80 60 900 620" ]]; then break; fi
  sleep 0.25
done
if [[ "$geometry" != "80 60 900 620" ]]; then
  echo "Expected restored bounds 80 60 900 620, got $geometry" >&2
  exit 1
fi

echo 'Checking keyboard Find and navigation to page 24'
timeout 30 xdotool windowfocus --sync "$window"
xdotool key ctrl+f
wait_for_session '.windows[0] | .tabs[.active].panel == "search"'
xdotool type --clearmodifiers --delay 35 'Page 24'
wait_for_session '.windows[0] | .tabs[.active].query == "Page 24"'
xdotool key Return
wait_for_session '.windows[0] | .tabs[.active].page == 24'
