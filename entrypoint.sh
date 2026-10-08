#!/usr/bin/env bash
set -Eeo pipefail

log_info()  { echo "[$(date '+%Y-%m-%d %H:%M:%S')] [INFO]  $*"; }
log_warn()  { echo "[$(date '+%Y-%m-%d %H:%M:%S')] [WARN]  $*"; }
log_error() { echo "[$(date '+%Y-%m-%d %H:%M:%S')] [ERROR] $*" >&2; }

SYSINFO_PID=""
ASTERCTL_PID=""
CUSTOM_PID=""

cleanup() {
    log_info "Received shutdown signal. Stopping services gracefully..."

    # Terminate custom scripts if running
    if [ -n "$CUSTOM_PID" ] && kill -0 "$CUSTOM_PID" 2>/dev/null; then
        log_info "Stopping custom sensor script (PID $CUSTOM_PID)..."
        kill -TERM "$CUSTOM_PID" 2>/dev/null || true
    fi

    # Terminate sysinfo provider
    if [ -n "$SYSINFO_PID" ] && kill -0 "$SYSINFO_PID" 2>/dev/null; then
        log_info "Stopping aster-sysinfo (PID $SYSINFO_PID)..."
        kill -TERM "$SYSINFO_PID" 2>/dev/null || true
    fi

    # Terminate asterctl
    if [ -n "$ASTERCTL_PID" ] && kill -0 "$ASTERCTL_PID" 2>/dev/null; then
        log_info "Stopping asterctl (PID $ASTERCTL_PID)..."
        kill -TERM "$ASTERCTL_PID" 2>/dev/null || true
    fi

    # Turn off display backlight on container shutdown if requested
    if [ "${AUTO_OFF_ON_STOP:-true}" = "true" ] && [ -n "${TARGET_DEVICE:-}" ] && [ -e "${TARGET_DEVICE}" ]; then
        log_info "Turning off LCD display backlight..."
        /usr/local/bin/asterctl --device "$TARGET_DEVICE" --off 2>/dev/null || true
    fi

    log_info "Shutdown complete. Exiting."
    exit 0
}

trap cleanup SIGTERM SIGINT SIGHUP

log_info "=== Starting Aoostar WTR Max Display Daemon ==="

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
        DETECTED_TZ=$(cat /etc/timezone 2>/dev/null | tr -d '\r\n' || true)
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

if [ ! -f /config/monitor.json ]; then
    log_info "Seeding default configuration templates to /config..."
    cp -r /app/default-cfg/* /config/ 2>/dev/null || true
    chmod -R u+rwX,go+rX /config/ 2>/dev/null || true
elif grep -q "CPU温度" /config/monitor.json 2>/dev/null || grep -q "RAM Temperature" /config/monitor.json 2>/dev/null || ! grep -q "unraid_array_summary" /config/monitor.json 2>/dev/null || (grep -A 10 "Disk 1 Temp" /config/monitor.json 2>/dev/null | grep -q '"fontSize": 24'); then
    log_info "Detected outdated configuration in /config/monitor.json. Backing up to /config/monitor.json.bak and updating to latest layout..."
    cp /config/monitor.json /config/monitor.json.bak
    cp /app/default-cfg/monitor.json /config/monitor.json
fi

# Ensure latest background images and graphics are copied to /config
cp /app/default-cfg/*.jpg /config/ 2>/dev/null || true
cp /app/default-cfg/*.png /config/ 2>/dev/null || true

# Ensure sensor mappings exist in /config and update if legacy hardcoded mapping found
if [ ! -d /config/sensor-mapping ]; then
    mkdir -p /config/sensor-mapping
    cp -r /app/default-cfg/sensor-mapping/* /config/sensor-mapping/ 2>/dev/null || true
elif [ -f /config/sensor-mapping/sysinfo-to-aoostar.cfg ] && (grep -q "enp100s0f1np1" /config/sensor-mapping/sysinfo-to-aoostar.cfg 2>/dev/null || ! grep -q "unraid_array_summary" /config/sensor-mapping/sysinfo-to-aoostar.cfg 2>/dev/null); then
    log_info "Updating /config/sensor-mapping/sysinfo-to-aoostar.cfg with latest sensor mappings (backup saved to .bak)..."
    cp /config/sensor-mapping/sysinfo-to-aoostar.cfg /config/sensor-mapping/sysinfo-to-aoostar.cfg.bak
    cp /app/default-cfg/sensor-mapping/sysinfo-to-aoostar.cfg /config/sensor-mapping/sysinfo-to-aoostar.cfg
fi

# Ensure settings.json exists in /config
SETTINGS_FILE="/config/settings.json"
SETTINGS_SEEDED="false"
if [ ! -f "$SETTINGS_FILE" ]; then
    if [ -f /app/default-cfg/settings.json ]; then
        log_info "Seeding default settings.json to /config/settings.json..."
        cp /app/default-cfg/settings.json "$SETTINGS_FILE"
        SETTINGS_SEEDED="true"
    fi
fi

# Environment variables -> settings.json
#
# settings.json is the source of truth so that changes made in the WebUI survive
# container restarts. Unraid passes every template variable on every start, so an
# environment variable is only written into settings.json when its value differs
# from the one applied on the previous start (tracked in /config/.env-applied).
# Change a variable in the container template and it takes effect; leave it alone
# and the WebUI value stays.
ENV_STATE_FILE="/config/.env-applied"
ENV_STATE_EXISTED="false"
[ -f "$ENV_STATE_FILE" ] && ENV_STATE_EXISTED="true"
touch "$ENV_STATE_FILE" 2>/dev/null || true

# apply_env_setting ENV_VAR json_key kind
#   kind: bool | uint | time | unit | iface
apply_env_setting() {
    local var="$1" key="$2" kind="$3"
    local value="${!var:-}"
    [ -n "$value" ] || return 0

    case "$kind" in
        bool)  value="${value,,}"; [[ "$value" =~ ^(true|false)$ ]] ;;
        uint)  [[ "$value" =~ ^[0-9]+$ ]] ;;
        time)  [[ "$value" =~ ^([01][0-9]|2[0-3]):[0-5][0-9]$ ]] ;;
        unit)  value="${value^^}"; [[ "$value" =~ ^[CF]$ ]] ;;
        iface) [[ "$value" =~ ^[A-Za-z0-9_.:@-]+$ ]] ;;
    esac || { log_warn "Ignoring invalid $var='${!var}' (expected $kind)."; return 0; }

    local previous
    previous=$(grep -m1 "^${var}=" "$ENV_STATE_FILE" 2>/dev/null | cut -d= -f2- || true)
    [ "$previous" != "$value" ] || return 0

    # Upgrade from versions that re-applied env vars on every start: settings.json
    # already matches the environment, so just start tracking without touching it.
    if [ "$ENV_STATE_EXISTED" = "false" ] && [ "$SETTINGS_SEEDED" = "false" ]; then
        :
    elif [ ! -f "$SETTINGS_FILE" ] || ! grep -q "\"${key}\":" "$SETTINGS_FILE"; then
        log_warn "Cannot apply $var: key '$key' not found in $SETTINGS_FILE."
        return 0
    else
        case "$kind" in
            bool|uint) sed -i "s/\"${key}\": [A-Za-z0-9.]*/\"${key}\": ${value}/" "$SETTINGS_FILE" ;;
            *)         sed -i "s/\"${key}\": \"[^\"]*\"/\"${key}\": \"${value}\"/" "$SETTINGS_FILE" ;;
        esac
        log_info "Applied $var=$value to settings.json (changed since last start)."
    fi

    sed -i "/^${var}=/d" "$ENV_STATE_FILE"
    echo "${var}=${value}" >> "$ENV_STATE_FILE"
}

apply_env_setting SLEEP_SCHEDULE_ENABLED sleepScheduleEnabled bool
apply_env_setting SLEEP_START_TIME       sleepStartTime       time
apply_env_setting SLEEP_END_TIME         sleepEndTime         time
apply_env_setting SLEEP_ON_STANDBY       sleepOnAllDisksStandby bool
apply_env_setting STANDBY_DELAY          standbyDelaySeconds  uint
apply_env_setting TEMP_UNIT              tempUnit             unit
apply_env_setting SWITCH_TIME            switchTime           uint
apply_env_setting REFRESH_INTERVAL       refreshInterval      uint
apply_env_setting NETWORK_INTERFACE      interface            iface

# aster-sysinfo prefers TEMP_UNIT / NETWORK_INTERFACE from its environment over
# settings.json, which would make WebUI changes to them ineffective. They have
# been synced above, so hide them from the child processes.
unset TEMP_UNIT NETWORK_INTERFACE

# ------------------------------------------------------------------------------
# 2. Detect Display Serial Device
# ------------------------------------------------------------------------------
TARGET_DEVICE="${DEVICE:-/dev/ttyACM0}"

if [ ! -e "$TARGET_DEVICE" ]; then
    log_warn "Configured device '$TARGET_DEVICE' not found. Searching for available USB serial devices..."
    
    DETECTED_DEVICE=""
    for dev in /dev/ttyACM* /dev/ttyUSB*; do
        if [ -e "$dev" ]; then
            DETECTED_DEVICE="$dev"
            break
        fi
    done

    if [ -n "$DETECTED_DEVICE" ]; then
        TARGET_DEVICE="$DETECTED_DEVICE"
        log_info "Auto-detected serial device: $TARGET_DEVICE"
    else
        log_warn "No /dev/ttyACM* or /dev/ttyUSB* device found!"
        log_warn "Ensure you passed the device to docker (e.g. '--device=/dev/ttyACM0')."
        log_warn "Will attempt fallback to USB VID:PID '${USB_ID:-0416:90A1}'..."
    fi
fi

# ------------------------------------------------------------------------------
# 3. Start System Sensor Metrics Collector (aster-sysinfo)
# ------------------------------------------------------------------------------
SENSOR_FILE="/tmp/sensors/values.txt"
touch "$SENSOR_FILE"

if [ "${ENABLE_SYSINFO:-true}" = "true" ]; then
    SYSINFO_ARGS=("--out" "$SENSOR_FILE" "--refresh" "${SENSOR_REFRESH:-2}")

    if [ -n "${DISK_REFRESH:-}" ] && [ "${DISK_REFRESH}" -gt 0 ] 2>/dev/null; then
        SYSINFO_ARGS+=("--disk-refresh" "$DISK_REFRESH")
    fi

    if [ "${ENABLE_SMART:-false}" = "true" ]; then
        SYSINFO_ARGS+=("--smartctl")
    fi

    if [ -f "$SETTINGS_FILE" ]; then
        SYSINFO_ARGS+=("--settings" "$SETTINGS_FILE")
    fi

    log_info "Starting aster-sysinfo metrics collector (${SYSINFO_ARGS[*]})..."
    /usr/local/bin/aster-sysinfo "${SYSINFO_ARGS[@]}" &
    SYSINFO_PID=$!
    log_info "aster-sysinfo started with PID $SYSINFO_PID"
fi

# ------------------------------------------------------------------------------
# 4. Optional Custom Sensor Script Hook
# ------------------------------------------------------------------------------
if [ -x "/config/custom_sensors.sh" ]; then
    log_info "Found custom sensor script /config/custom_sensors.sh. Starting..."
    /config/custom_sensors.sh "$SENSOR_FILE" &
    CUSTOM_PID=$!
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
)

if [ -f "$SETTINGS_FILE" ]; then
    ASTERCTL_ARGS+=("--settings" "$SETTINGS_FILE")
fi

if [ -e "$TARGET_DEVICE" ]; then
    ASTERCTL_ARGS+=("--device" "$TARGET_DEVICE")
elif [ -n "${USB_ID:-}" ]; then
    ASTERCTL_ARGS+=("--usb" "$USB_ID")
fi

log_info "Launching asterctl with arguments: ${ASTERCTL_ARGS[*]}"

# Supervisor loop to keep running and recover from transient disconnects.
# Restart delay backs off exponentially (3s -> 60s) while asterctl keeps failing
# quickly, and resets once it has stayed up for a while.
RESTART_DELAY=3
MAX_RESTART_DELAY=60
STABLE_RUNTIME=30

while true; do
    log_info "Starting asterctl display daemon..."
    STARTED_AT=$SECONDS
    /usr/local/bin/asterctl "${ASTERCTL_ARGS[@]}" &
    ASTERCTL_PID=$!

    # `wait` returns the child's real exit status; don't let `set -e` abort on it.
    # (If a shutdown signal interrupts the wait, the trap runs cleanup and exits.)
    if wait "$ASTERCTL_PID"; then
        EXIT_CODE=0
    else
        EXIT_CODE=$?
    fi
    RUNTIME=$((SECONDS - STARTED_AT))

    if [ "$RUNTIME" -ge "$STABLE_RUNTIME" ]; then
        RESTART_DELAY=3
    fi

    log_warn "asterctl exited with code $EXIT_CODE after ${RUNTIME}s. Restarting in ${RESTART_DELAY}s..."
    # Sleep in the background so a shutdown signal interrupts it immediately
    # (a foreground sleep would delay the trap past Docker's stop timeout).
    sleep "$RESTART_DELAY" &
    wait $! || true

    RESTART_DELAY=$((RESTART_DELAY * 2))
    if [ "$RESTART_DELAY" -gt "$MAX_RESTART_DELAY" ]; then
        RESTART_DELAY=$MAX_RESTART_DELAY
    fi
done
