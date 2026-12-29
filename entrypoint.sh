#!/usr/bin/env bash
set -Eeo pipefail

log_info()  { echo "[$(date '+%Y-%m-%d %H:%M:%S')] [INFO]  $*"; }
log_warn()  { echo "[$(date '+%Y-%m-%d %H:%M:%S')] [WARN]  $*"; }
log_error() { echo "[$(date '+%Y-%m-%d %H:%M:%S')] [ERROR] $*" >&2; }

SYSINFO_PID=""
ASTERCTL_PID=""
CUSTOM_PID=""

RESTART_DELAY_MIN=3
RESTART_DELAY_MAX=60
# A service running at least this long is considered stable: the restart delay is reset
STABLE_SECONDS=60

# Send SIGTERM to a process, including its process group if it was started with setsid.
terminate() {
    kill -TERM -- "-$1" 2>/dev/null || kill -TERM "$1" 2>/dev/null || true
}

# Run a command and restart it whenever it exits, with an increasing delay for repeated failures.
# With --until-success, it's not restarted after a successful exit.
# Must be started in the background. SIGTERM stops the command and the supervisor.
supervise() {
    local until_success=""
    if [ "$1" = "--until-success" ]; then
        until_success=1
        shift
    fi
    local name="$1"
    shift
    local child="" delay=$RESTART_DELAY_MIN started exit_code

    trap '[ -z "$child" ] || terminate "$child"; wait; exit 0' TERM

    while true; do
        started=$SECONDS
        "$@" &
        child=$!
        exit_code=0
        wait "$child" || exit_code=$?

        if [ -n "$until_success" ] && [ "$exit_code" -eq 0 ]; then
            log_info "$name finished."
            return 0
        fi
        # Background processes of a failed script would be started a second time
        kill -TERM -- "-$child" 2>/dev/null || true

        if [ $((SECONDS - started)) -ge "$STABLE_SECONDS" ]; then
            delay=$RESTART_DELAY_MIN
        fi
        log_warn "$name exited with code $exit_code. Restarting in ${delay}s..."

        # sleep in the background, otherwise the shutdown signal is only handled afterwards
        sleep "$delay" &
        child=$!
        wait "$child" || true
        delay=$((delay * 2))
        if [ "$delay" -gt "$RESTART_DELAY_MAX" ]; then
            delay=$RESTART_DELAY_MAX
        fi
    done
}

# Print the USB VID:PID of a serial device in lower case, or nothing if unknown.
usb_id_of() {
    local dir
    dir=$(readlink -f "/sys/class/tty/$(basename "$(readlink -f "$1")")/device" 2>/dev/null) || return 0
    while [ -n "$dir" ] && [ "$dir" != "/" ]; do
        if [ -f "$dir/idVendor" ] && [ -f "$dir/idProduct" ]; then
            echo "$(cat "$dir/idVendor"):$(cat "$dir/idProduct")" | tr 'A-F' 'a-f'
            return 0
        fi
        dir=$(dirname "$dir")
    done
}

# Print the display's serial device. Nothing is printed if there's no such device.
#
# Other serial devices are only considered if they have the display's USB ID: writing display data to
# an unrelated device, like a Zigbee stick or a UPS, must be avoided.
detect_device() {
    local dev wanted
    if [ -e "$DEVICE" ]; then
        echo "$DEVICE"
        return 0
    fi
    wanted=$(echo "$USB_ID" | tr 'A-F' 'a-f')
    for dev in /dev/ttyACM* /dev/ttyUSB*; do
        if [ -e "$dev" ] && [ "$(usb_id_of "$dev")" = "$wanted" ]; then
            echo "$dev"
            return 0
        fi
    done
}

cleanup() {
    trap '' TERM INT HUP
    log_info "Received shutdown signal. Stopping services gracefully..."

    local pid device
    for pid in "$CUSTOM_PID" "$SYSINFO_PID" "$ASTERCTL_PID"; do
        [ -z "$pid" ] || kill -TERM "$pid" 2>/dev/null || true
    done

    # asterctl must have released the serial port before the display can be switched off
    [ -z "$ASTERCTL_PID" ] || wait "$ASTERCTL_PID" 2>/dev/null || true

    # Turn off display backlight on container shutdown if requested
    device=$(detect_device)
    if [ "${AUTO_OFF_ON_STOP:-true}" = "true" ] && [ -n "$device" ]; then
        log_info "Turning off LCD display backlight..."
        /usr/local/bin/asterctl --device "$device" --off 2>/dev/null || true
    fi

    log_info "Shutdown complete. Exiting."
    exit 0
}

trap cleanup SIGTERM SIGINT SIGHUP

log_info "=== Starting aoostar-display ${APP_VERSION:-dev} ==="

# ------------------------------------------------------------------------------
# 0. Timezone Configuration & Auto-Detection
# ------------------------------------------------------------------------------
if [ -z "${TZ:-}" ] || [ "${TZ:-}" = "UTC" ]; then
    if [ -f /var/local/emhttp/var.ini ]; then
        DETECTED_TZ=$(grep -E '^timeZone=' /var/local/emhttp/var.ini 2>/dev/null | cut -d'=' -f2 | tr -d '"\r\n' || true)
        if [ -n "$DETECTED_TZ" ]; then
            export TZ="$DETECTED_TZ"
            log_info "Auto-detected host timezone from Unraid (/var/local/emhttp/var.ini): $TZ"
        fi
    elif [ -f /etc/timezone ]; then
        DETECTED_TZ=$(tr -d '\r\n' < /etc/timezone 2>/dev/null || true)
        if [ -n "$DETECTED_TZ" ]; then
            export TZ="$DETECTED_TZ"
            log_info "Auto-detected host timezone from /etc/timezone: $TZ"
        fi
    fi
fi

if [ -n "${TZ:-}" ] && [ -f "/usr/share/zoneinfo/$TZ" ]; then
    ln -sf "/usr/share/zoneinfo/$TZ" /etc/localtime 2>/dev/null || true
    log_info "Configured container timezone: $TZ (current local time: $(date '+%Y-%m-%d %H:%M:%S %Z'))"
fi

# ------------------------------------------------------------------------------
# 1. Initialize Configuration Directory (/config)
# ------------------------------------------------------------------------------
mkdir -p /config /tmp/sensors

DEFAULT_CFG="/app/default-cfg"
# Checksums of all released versions of the default configuration files
STOCK_CHECKSUMS="/app/stock-config.sha256"

# Check if /config/$1 is an unmodified file of this or any earlier version.
is_stock_file() {
    local checksum
    checksum=$(sha256sum "/config/$1" | cut -d' ' -f1)
    grep -qxF "$checksum  $1" "$STOCK_CHECKSUMS" 2>/dev/null
}

# Create or update a bundled file in /config. Customized files are never changed.
sync_default_file() {
    local file="$1" src="$DEFAULT_CFG/$1" dst="/config/$1"

    if [ ! -e "$dst" ]; then
        mkdir -p "$(dirname "$dst")" || true
        cp "$src" "$dst" || log_warn "Failed to create $dst"
    elif cmp -s "$src" "$dst"; then
        return 0
    elif is_stock_file "$file"; then
        log_info "Updating $dst to the latest version..."
        cp "$src" "$dst" || log_warn "Failed to update $dst"
    else
        # Provide the new layout and mapping for comparison, but not for custom images
        case "$file" in *.json | *.cfg) ;; *) return 0 ;; esac
        if ! cmp -s "$src" "$dst.new"; then
            log_info "Keeping customized $dst. The current default is available as $dst.new"
            cp "$src" "$dst.new" || log_warn "Failed to create $dst.new"
        fi
    fi
}

while IFS= read -r file; do
    # settings.json is handled below
    [ "$file" = "settings.json" ] || sync_default_file "$file"
done < <(find "$DEFAULT_CFG" -type f -printf '%P\n' | sort)

# ------------------------------------------------------------------------------
# Initial settings from environment variables. They are only used to create settings.json: afterwards,
# the settings saved in the WebUI have precedence.
# ------------------------------------------------------------------------------
SETTINGS_FILE="/config/settings.json"

# Set a value in the default settings file, which contains one setting per line.
set_setting() {
    sed -i -E "s|^([[:space:]]*\"$1\": )[^,]*(,?)\$|\1$2\2|" "$SETTINGS_FILE" \
        || log_warn "Failed to update $1 in $SETTINGS_FILE"
}

# Usage: env_<type> <variable name> <settings key>. Invalid values are ignored with a warning.
invalid_env() { log_warn "Ignoring invalid value '${!1}' of $1, expected $2"; }

env_bool() {
    case "$(printf '%s' "${!1:-}" | tr '[:upper:]' '[:lower:]')" in
        "") ;;
        true | yes | on | 1) set_setting "$2" true ;;
        false | no | off | 0) set_setting "$2" false ;;
        *) invalid_env "$1" "true or false" ;;
    esac
}

env_number() { # additional parameters: <min> <max>
    [ -n "${!1:-}" ] || return 0
    if [[ "${!1}" =~ ^[0-9]{1,6}$ ]] && [ "$((10#${!1}))" -ge "$3" ] && [ "$((10#${!1}))" -le "$4" ]; then
        set_setting "$2" "$((10#${!1}))"
    else
        invalid_env "$1" "a number between $3 and $4"
    fi
}

env_text() { # additional parameters: <regex> <description>
    [ -n "${!1:-}" ] || return 0
    if [[ "${!1}" =~ ^($3)$ ]]; then
        set_setting "$2" "\"${!1}\""
    else
        invalid_env "$1" "$4"
    fi
}

create_settings() {
    cp "$DEFAULT_CFG/settings.json" "$SETTINGS_FILE" || { log_warn "Failed to create $SETTINGS_FILE"; return 0; }

    TEMP_UNIT=$(printf '%s' "${TEMP_UNIT:-}" | tr 'cf' 'CF')
    env_number SWITCH_TIME switchTime 1 86400
    env_number REFRESH_INTERVAL refreshInterval 1 60
    env_text TEMP_UNIT tempUnit '[CF]' "C or F"
    env_text NETWORK_INTERFACE interface '[A-Za-z0-9_.:@-]{1,64}' "a network interface name"
    env_number SENSOR_REFRESH sensorRefreshSeconds 1 300
    env_number DISK_REFRESH diskRefreshSeconds 1 3600
    env_bool ENABLE_SMART enableSmart
    env_bool SLEEP_SCHEDULE_ENABLED sleepScheduleEnabled
    env_text SLEEP_START_TIME sleepStartTime '([01][0-9]|2[0-3]):[0-5][0-9]' "HH:MM"
    env_text SLEEP_END_TIME sleepEndTime '([01][0-9]|2[0-3]):[0-5][0-9]' "HH:MM"
    env_bool SLEEP_ON_STANDBY sleepOnAllDisksStandby
    env_number STANDBY_DELAY standbyDelaySeconds 0 86400
}

if [ ! -f "$SETTINGS_FILE" ]; then
    log_info "Creating $SETTINGS_FILE from the defaults and environment variables..."
    create_settings
elif is_stock_file settings.json && ! cmp -s "$DEFAULT_CFG/settings.json" "$SETTINGS_FILE"; then
    # Earlier versions ignored the environment variables on first start
    log_info "Updating unmodified $SETTINGS_FILE from the defaults and environment variables..."
    create_settings
fi

# ------------------------------------------------------------------------------
# 2. Display Serial Device
# ------------------------------------------------------------------------------
DEVICE="${DEVICE:-/dev/ttyACM0}"
USB_ID="${USB_ID:-0416:90A1}"

DETECTED_USB_ID=""
[ ! -e "$DEVICE" ] || DETECTED_USB_ID=$(usb_id_of "$DEVICE")
if [ -n "$DETECTED_USB_ID" ] && [ "$DETECTED_USB_ID" != "$(echo "$USB_ID" | tr 'A-F' 'a-f')" ]; then
    log_warn "$DEVICE has USB ID $DETECTED_USB_ID, but the display is expected to have $USB_ID."
    log_warn "Please verify the DEVICE setting: this might not be the display."
fi

# ------------------------------------------------------------------------------
# 3. Start System Sensor Metrics Collector (aster-sysinfo)
# ------------------------------------------------------------------------------
SENSOR_FILE="/tmp/sensors/values.txt"
touch "$SENSOR_FILE"

if [ "${ENABLE_SYSINFO:-true}" = "true" ]; then
    # The refresh intervals are only defaults, the values in settings.json have precedence
    SYSINFO_ARGS=("--out" "$SENSOR_FILE" "--refresh" "2" "--disk-refresh" "10" "--settings" "$SETTINGS_FILE")

    log_info "Starting aster-sysinfo metrics collector (${SYSINFO_ARGS[*]})..."
    supervise aster-sysinfo /usr/local/bin/aster-sysinfo "${SYSINFO_ARGS[@]}" &
    SYSINFO_PID=$!
fi

# ------------------------------------------------------------------------------
# 4. Optional Custom Sensor Script Hook
# ------------------------------------------------------------------------------
if [ -x "/config/custom_sensors.sh" ]; then
    log_info "Found custom sensor script /config/custom_sensors.sh. Starting..."
    # In its own process group, so that background processes of the script are stopped as well. It's started
    # by bash, because setsid cannot execute scripts without a shebang line.
    # shellcheck disable=SC2016 # expanded by the new shell
    supervise --until-success custom_sensors.sh \
        setsid bash -c '"$0" "$@"' /config/custom_sensors.sh "$SENSOR_FILE" &
    CUSTOM_PID=$!
elif [ -e "/config/custom_sensors.sh" ]; then
    log_warn "Ignoring /config/custom_sensors.sh: the file is not executable (chmod +x)."
fi

# ------------------------------------------------------------------------------
# 5. Determine Paths & Start Display Controller (asterctl)
# ------------------------------------------------------------------------------
CONFIG_FILE="${PANEL_CONFIG:-}"
if [ -z "$CONFIG_FILE" ]; then
    if [ -f /config/monitor.json ]; then
        CONFIG_FILE="/config/monitor.json"
    else
        CONFIG_FILE="/app/default-cfg/monitor.json"
    fi
fi

MAPPING_FILE="/config/sensor-mapping/sysinfo-to-aoostar.cfg"
if [ ! -f "$MAPPING_FILE" ]; then
    MAPPING_FILE="/app/default-cfg/sensor-mapping/sysinfo-to-aoostar.cfg"
fi

ASTERCTL_ARGS=(
    "--config" "$CONFIG_FILE"
    "--config-dir" "/config"
    "--font-dir" "/app/fonts"
    "--sensor-path" "/tmp/sensors"
    "--sensor-mapping" "$MAPPING_FILE"
    "--settings" "$SETTINGS_FILE"
)

# Runs in its own process. If the display is missing or gets disconnected, asterctl keeps running and looks for
# the device, and for its USB ID: the device name may change after a reconnect.
run_asterctl() {
    local device
    device=$(detect_device)
    if [ -z "$device" ]; then
        log_warn "Display device '$DEVICE' not found. Ensure it is passed to the container (e.g. '--device=/dev/ttyACM0')."
        device="$DEVICE"
    fi
    log_info "Starting asterctl display daemon on $device..."
    exec /usr/local/bin/asterctl "${ASTERCTL_ARGS[@]}" --device "$device" --usb "$USB_ID"
}

log_info "Launching asterctl with arguments: ${ASTERCTL_ARGS[*]}"
supervise asterctl run_asterctl &
ASTERCTL_PID=$!

wait "$ASTERCTL_PID"
