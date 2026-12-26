# Aoostar WTR Max Display Daemon (Unraid & Docker)

A lightweight, pure-Rust Docker container that drives the front `960×376` LCD panel on the **AOOSTAR WTR Max NAS** (and compatible **GEM12+ PRO** displays).

It replaces the heavy vendor software with a fast, memory-safe Alpine Linux container featuring an **embedded WebUI on port `8744`**, native **Unraid array/spindown integration**, **Docker & VM glance panels**, and **configurable screen power management**.

> **Note**: Built and tested for **Unraid 7.x** on the **AOOSTAR WTR Max**, with graceful fallbacks on generic Linux hosts. This is an independent community project and is not affiliated with or endorsed by AOOSTAR.

---

## Features

- **5 Rotating LCD Panels** (enable/disable any combination live):
  - **Panel 1 — System Overview**: CPU temperature & load, RAM usage (`used/total`), GPU usage & temp, configurable Date & Time, host LAN IP, and dynamically scaled 10GbE upload/download throughput.
  - **Panel 2 — Drive Temperatures**: Motherboard/storage temp, up to 5 NVMe/SSD slots, and up to 6 SATA HDD bays. Shows `Standby` without waking sleeping Unraid array drives.
  - **Panel 3 — Storage Capacities**: Total Unraid array summary plus compact, pill-safe usage readouts for every SSD and HDD (with automatic abbreviations like `11T/15T` and `P:15T` for parity).
  - **Panel 4 — Docker Overview**: Running/total container count, health summary, stopped count, and an **auto-switching 4-card layout** showing container **name + uptime/downtime** (`Up 3d`, `Crash 12m ago`, `Off 2w ago`). Unpinned crashed or unhealthy containers always surface automatically.
  - **Panel 5 — Virtual Machines**: Running/total VM count, allocated `vCPU / RAM`, and an **auto-switching 4-card layout** showing each VM's **name + state / vCPU / RAM** (`Up • 2C / 4G`).
- **Embedded WebUI (`http://<server-ip>:8744`)**:
  - Live `960×376` LCD screen mirror preview.
  - One-click **Power On / Power Off / Auto Mode / Next Panel** buttons.
  - Live telemetry bar (LAN IP, CPU, RAM, Network, Array, Disks, Docker, VMs).
  - **Global Panel Settings**: active panels, rotation interval, `°C`/`°F`, Date & Time format dropdowns.
  - **Per-Panel Settings**: Network Interface (`Auto` / pinned dropdown), `smartctl` fallback toggle, disk refresh interval, pill abbreviation table, and scrollable **Docker & VM Watchlists** (pin up to 8 each; 5–8 auto-flip between 2 sub-pages at `0.5 ×` rotation interval).
- **Screen Power Management**:
  - **Night Mode / Sleep Schedule** (automatically follows your global 12-hour or 24-hour time format).
  - **Sleep on HDD Spindown** with configurable delay.
  - **Wake on Disk Activity** and **Wake on Network Activity** (configurable MB/s threshold).
  - Manual override via `/tmp/screen_power` (`on` / `off` / `auto`) for Home Assistant or user scripts.
- **Minimal & Safe**: Multi-stage Alpine Rust build with no Python or Node.js at runtime. Only read-only mounts are used for host state, Docker, and libvirt.

---

## Quick Start (Pre-Built Image from GHCR)

Pull and run the pre-built image with host networking (recommended so the container sees your real LAN IP and physical 10GbE throughput):

```bash
docker run -d \
  --name aoostar-display \
  --net=host \
  --device=/dev/ttyACM0:/dev/ttyACM0 \
  -v /mnt/user/appdata/aoostar-display:/config \
  -v /var/local/emhttp:/var/local/emhttp:ro \
  -v /var/run/docker.sock:/var/run/docker.sock:ro \
  -v /etc/libvirt/qemu:/etc/libvirt/qemu:ro \
  -v /var/run/libvirt/qemu:/var/run/libvirt/qemu:ro \
  -v /etc/localtime:/etc/localtime:ro \
  --restart unless-stopped \
  ghcr.io/cmdwedge/aoostar-display:latest
```

Then open **`http://<YOUR-UNRAID-IP>:8744`** in your browser.

> **Optional mounts**:
> - Omit `/var/run/docker.sock:ro` if you don't want **Panel 4 (Docker)**.
> - Omit `/etc/libvirt/qemu:ro` and `/var/run/libvirt/qemu:ro` if you don't run VMs (**Panel 5**).
> - If your display appears on a different serial device, check `ls -l /dev/ttyACM* /dev/ttyUSB*` on your host.

### Unraid 7.x Template Setup

1. Copy [`unraid-template/aoostar-display.xml`](unraid-template/aoostar-display.xml) into `/boot/config/plugins/dockerMan/templates-user/` on your Unraid flash drive.
2. In the Unraid WebGUI, go to **Docker → Add Container** and pick `aoostar-display` from the template dropdown.
3. Confirm `/dev/ttyACM0` and your mounts, then click **Apply**.
4. Click the container icon → **WebUI** (opens port `8744`).

### Alternative: Bridge Network Mode

If you prefer `--net=bridge`, map port `8744` and mount `/proc/net/dev`:

```bash
docker run -d \
  --name aoostar-display \
  --net=bridge \
  -p 8744:8744 \
  --device=/dev/ttyACM0:/dev/ttyACM0 \
  -v /mnt/user/appdata/aoostar-display:/config \
  -v /var/local/emhttp:/var/local/emhttp:ro \
  -v /proc/net/dev:/host/proc/net/dev:ro \
  -v /var/run/docker.sock:/var/run/docker.sock:ro \
  -v /etc/libvirt/qemu:/etc/libvirt/qemu:ro \
  -v /var/run/libvirt/qemu:/var/run/libvirt/qemu:ro \
  -v /etc/localtime:/etc/localtime:ro \
  --restart unless-stopped \
  ghcr.io/cmdwedge/aoostar-display:latest
```

> In bridge mode, host network throughput is read from `/host/proc/net/dev`, but the host LAN IP cannot be auto-detected from inside the isolated network namespace.

---

## Using the WebUI & Manual Controls

Most settings can be changed live from **`http://<YOUR-SERVER-IP>:8744`** and take effect in **< 2 seconds** without restarting the container. Changes are persisted atomically to `/config/settings.json`.

### Manual Power Control (Scripts / Home Assistant)

```bash
# Force display backlight off
docker exec aoostar-display sh -c "echo off > /tmp/screen_power"

# Force display backlight on
docker exec aoostar-display sh -c "echo on > /tmp/screen_power"

# Return to automatic sleep schedule & disk spindown rules
docker exec aoostar-display sh -c "echo auto > /tmp/screen_power"
```

### Environment Variables

Environment variables seed `/config/settings.json` on first run (after that, changes saved in the WebUI persist across container restarts):

| Variable | Default | Description |
|---|---|---|
| `DEVICE` | `/dev/ttyACM0` | USB UART device path (auto-detects if omitted). |
| `USB_ID` | `0416:90A1` | USB VID:PID fallback identifier. |
| `TZ` | `UTC` | Timezone for clock display (auto-detects from Unraid `var.ini`). |
| `WEB_PORT` | `8744` | Port for the embedded WebUI server. |
| `SWITCH_TIME` | `30` | Seconds each panel displays before rotating. |
| `NETWORK_INTERFACE` | `auto` | Network interface override (`auto`, `br0`, `bond0`, `eth0`, `eth1`). |
| `TEMP_UNIT` | `C` | Temperature unit (`C` or `F`). |
| `SLEEP_SCHEDULE_ENABLED` | `false` | Enable Night Mode display blanking. |
| `SLEEP_START_TIME` | `23:00` | Start of sleep schedule (24h `HH:MM`). |
| `SLEEP_END_TIME` | `07:00` | End of sleep schedule (24h `HH:MM`). |
| `SLEEP_ON_STANDBY` | `false` | Turn off display when all array drives are in Standby. |
| `STANDBY_DELAY` | `300` | Seconds after all drives standby before sleeping. |
| `SENSOR_REFRESH` | `2` | Seconds between CPU, RAM, network, Docker & VM updates. |
| `DISK_REFRESH` | `10` | Seconds between disk metric refreshes. |
| `ENABLE_SMART` | `false` | Enable `smartctl -n standby` fallback temperature polling. |
| `AUTO_OFF_ON_STOP` | `true` | Turn off LCD backlight on container stop. |
| `RUST_LOG` | `info` | Logging verbosity (`info`, `debug`, `warn`, `error`). |

---

## Building From Source

```bash
git clone https://github.com/cmdwedge/aoostar-display.git
cd aoostar-display
docker build -t aoostar-display:latest .
```

To run the Rust test suite locally:

```bash
cargo test --manifest-path aoostar-rs/Cargo.toml
```

---

## Credits & Acknowledgements

This project would not exist without the incredible reverse-engineering and open-source work done by the community before it:

- **[Markus Zehnder (`zehnm/aoostar-rs`)](https://github.com/zehnm/aoostar-rs)** — for reverse-engineering the AOOSTAR LCD serial protocol and creating the clean, fast Rust crates (`asterctl`, `asterctl-lcd`, and `aster-sysinfo`) that power the core of this container. All original copyright notices and licenses are preserved intact.
- **Fonts**: HarmonyOS Sans SC and DejaVu Sans (see `aoostar-rs/fonts/` for their respective licenses).

Forks, issues, and pull requests are warmly welcome!

---

## License

Dual-licensed under **[MIT](LICENSE-MIT) OR [Apache-2.0](LICENSE-APACHE)**, matching upstream `zehnm/aoostar-rs`. You are free to use, modify, fork, and redistribute this project under either license.
