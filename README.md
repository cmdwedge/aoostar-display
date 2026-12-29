# Aoostar WTR Max Display Daemon (Unraid & Docker)

A lightweight, pure-Rust Docker container that drives the front `960×376` LCD panel on the **AOOSTAR WTR Max NAS** (and compatible **GEM12+ PRO** displays).

It replaces the heavy vendor software with a fast, memory-safe Alpine Linux container featuring an **embedded WebUI on port `8744`**, native **Unraid array/spindown integration**, **Docker & VM glance panels**, and **configurable screen power management**.

> **Note**: Built and tested for **Unraid 7.x** on the **AOOSTAR WTR Max**, with graceful fallbacks on generic Linux hosts. This is an independent community project and is not affiliated with or endorsed by AOOSTAR.

> **Warning**: There is no official documentation of the display. The protocol has been reverse engineered from the vendor software. It works fine on the tested device, but it could crash the display firmware (requiring a power cycle) or, in the worst case, permanently damage it. **Use at your own risk**, see also the [upstream disclaimer](aoostar-rs/README.md#disclaimer).

---

## Features

- **5 Rotating LCD Panels** (enable/disable any combination live):
  - **Panel 1 — System Overview**: CPU temperature & load, RAM usage (`used/total`), GPU usage & temp, configurable Date & Time, host LAN IP, and dynamically scaled 10GbE upload/download throughput.
  - **Panel 2 — Drive Temperatures**: Temperature of the hottest drive, up to 5 NVMe/SSD slots, and up to 6 SATA HDD bays. Shows `Standby` for spun-down Unraid array drives and does not access them.
  - **Panel 3 — Storage Capacities**: Total Unraid array summary plus compact, pill-safe usage readouts for every SSD and HDD (with automatic abbreviations like `11T/15T`, `P:15T` for parity, and `+SSD1` for a drive that belongs to the pool of SSD1).
  - **Panel 4 — Docker Overview**: Running/total container count, health summary, stopped count, and an **auto-switching 4-card layout** showing container **name + uptime/downtime** (`Up 3d`, `Crash 12m ago`, `Off 2w ago`). Unpinned crashed or unhealthy containers always surface automatically.
  - **Panel 5 — Virtual Machines**: Running/total VM count, allocated `vCPU / RAM`, and an **auto-switching 4-card layout** showing each VM's **name + state / vCPU / RAM** (`Up • 2C / 4G`).
- **Embedded WebUI (`http://<server-ip>:8744`)**:
  - Live `960×376` LCD screen mirror preview.
  - Light and dark mode, or automatically the same as your device.
  - One-click **Power On / Power Off / Auto Mode / Next Panel** buttons.
  - Live telemetry bar (LAN IP, CPU, RAM, Network, Array, Disks, Docker, VMs).
  - **Global Panel Settings**: active panels, rotation interval, `°C`/`°F`, Date & Time format dropdowns.
  - **Per-Panel Settings**: Network Interface (`Auto` / pinned dropdown), `smartctl` fallback toggle, disk refresh interval, pill abbreviation table, and scrollable **Docker & VM Watchlists** (pin up to 8 each; 5–8 auto-flip between 2 sub-pages at `0.5 ×` rotation interval).
- **Screen Power Management**:
  - **Night Mode / Sleep Schedule** (automatically follows your global 12-hour or 24-hour time format).
  - **Sleep on HDD Spindown** with configurable delay.
  - **Wake on Disk Activity** and **Wake on Network Activity** (configurable MB/s threshold).
  - Manual override via `/tmp/screen_power` (`on` / `off` / `auto`) for Home Assistant or user scripts.
- **Minimal**: Multi-stage Alpine Rust build with no Python or Node.js at runtime. No privileged container required. Host state, Docker, and libvirt are only read, never changed (see [Security](#security)).

---

## Installation

### Unraid (Recommended)

With the template, the container is fully integrated in Unraid: icon, WebUI link, settings form, autostart, and update notifications.

1. Open a terminal in the Unraid WebGUI and download the template:

   ```bash
   curl -fsSL -o /boot/config/plugins/dockerMan/templates-user/my-aoostar-display.xml \
     https://raw.githubusercontent.com/cmdwedge/aoostar-display/main/unraid-template/aoostar-display.xml
   ```

   This is only required once. Running it again replaces the values you have entered in the form.
2. Go to **Docker → Add Container** and select `aoostar-display` in the **Template** dropdown.
3. Check the display device `/dev/ttyACM0` and the paths, then click **Apply**.
4. Switch on **Autostart** in the Docker tab, otherwise the display stays off after a server reboot.
5. Click the container icon → **WebUI** to change the settings.

> **Switching from `docker run`**: remove the old container in the Docker tab before adding the new one. Your settings in `appdata` are kept, as long as you don't delete that folder. If the icon is still a question mark, click it, select **Edit**, and then **Apply** without any changes.

### Docker Command Line

Host networking is recommended, so that the container sees your real LAN IP and the physical 10GbE throughput:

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
> - Omit `/var/run/docker.sock` if you don't want **Panel 4 (Docker)**, see [Security](#security).
> - Omit `/etc/libvirt/qemu` and `/var/run/libvirt/qemu` if you don't run VMs (**Panel 5**).
> - If your display appears on a different serial device, check `ls -l /dev/serial/by-id/ /dev/ttyACM*` on your host. The display has the USB ID `0416:90A1`. Map it to `/dev/ttyACM0` in the container, e.g. `--device=/dev/ttyACM1:/dev/ttyACM0`.

### Bridge Network Mode

If you prefer `--net=bridge`, map port `8744` and mount the network statistics of the host:

```bash
docker run -d \
  --name aoostar-display \
  --net=bridge \
  -p 8744:8744 \
  --device=/dev/ttyACM0:/dev/ttyACM0 \
  -v /mnt/user/appdata/aoostar-display:/config \
  -v /var/local/emhttp:/var/local/emhttp:ro \
  -v /proc/1/net/dev:/host/proc/net/dev:ro \
  -v /var/run/docker.sock:/var/run/docker.sock:ro \
  -v /etc/libvirt/qemu:/etc/libvirt/qemu:ro \
  -v /var/run/libvirt/qemu:/var/run/libvirt/qemu:ro \
  -v /etc/localtime:/etc/localtime:ro \
  --restart unless-stopped \
  ghcr.io/cmdwedge/aoostar-display:latest
```

> `/proc/1/net/dev` is important: `/proc/net/dev` would show the network interfaces of the container.
>
> In bridge mode, host network throughput is read from `/host/proc/net/dev`, but the host LAN IP cannot be auto-detected from inside the isolated network namespace.

### Updating

- **Unraid**: click **apply update** in the Docker tab.
- **Command line**: run `docker pull ghcr.io/cmdwedge/aoostar-display:latest`, remove the container with `docker rm -f aoostar-display`, and start it again with the same command as before.

Your settings and customized files in `/config` are kept. See the [changelog](CHANGELOG.md) for upgrade notes. Every release is also available with its version number, e.g. `ghcr.io/cmdwedge/aoostar-display:1.0.0`, if you don't want to use `latest`.

---

## Using the WebUI & Manual Controls

Most settings can be changed live from **`http://<YOUR-SERVER-IP>:8744`** and take effect within a few seconds without restarting the container. Changes are stored in `/config/settings.json`.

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

These variables are used on every start:

| Variable | Default | Description |
|---|---|---|
| `DEVICE` | `/dev/ttyACM0` | USB UART device path. If it does not exist, the serial devices available in the container are searched for `USB_ID`. The WebUI is also available without a display, which is connected as soon as it is found. |
| `USB_ID` | `0416:90A1` | USB VID:PID of the display. |
| `TZ` | `UTC` | Timezone for clock display (auto-detects from Unraid `var.ini`). |
| `WEB_PORT` | `8744` | Port for the embedded WebUI server. |
| `WEB_PASSWORD` | | Password for the WebUI (any username). No login required if not set. |
| `WEB_ALLOWED_HOSTS` | | Additional host names for opening the WebUI without a password, separated by commas. Only required for names with a public domain, e.g. `nas.example.com`. |
| `ENABLE_SYSINFO` | `true` | Collect system metrics. Disable to only use your own sensor files. |
| `PANEL_CONFIG` | | Path of an alternative panel configuration instead of `/config/monitor.json`. |
| `AUTO_OFF_ON_STOP` | `true` | Turn off LCD backlight on container stop. |
| `RUST_LOG` | `info` | Logging verbosity (`info`, `debug`, `warn`, `error`). `debug` also logs every panel change and display update: only use it for troubleshooting. |

These variables are **only used on first start** to create `/config/settings.json`. Afterwards, change the settings in the WebUI, or delete `settings.json` to start over. Invalid values are ignored and logged:

| Variable | Default | Description |
|---|---|---|
| `SWITCH_TIME` | `30` | Seconds each panel displays before rotating. |
| `REFRESH_INTERVAL` | `1` | Seconds between display updates (max. 60). |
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

### SMART Temperatures

The temperatures are read from Unraid (SATA) and from the kernel (NVMe). `smartctl` is only required if a temperature is still missing. It needs access to the disks, for example:

```bash
  --cap-add=SYS_RAWIO --device=/dev/sda --device=/dev/sdb
```

Spun-down disks are skipped, and `smartctl -n standby` is used to not wake up a disk which was spun down in the meantime.

### Custom Panels

The panels are defined in `/config/monitor.json`, see the [upstream documentation](aoostar-rs/docs/sensor/README.md). Files you have changed in `/config` are never overwritten. If a new version includes a different layout or sensor mapping, it is stored next to your file with a `.new` suffix. Delete your file and restart the container to get the latest version.

An executable script `/config/custom_sensors.sh` is started with the container and can provide additional sensor files in `/tmp/sensors`. It can either run continuously or only once: it's restarted after an error (exit code other than 0), but not after a successful exit.

---

## Security

- **WebUI**: there is no login by default. Everyone in your network can open it, change the settings, and see container and VM names. Set `WEB_PASSWORD` to require a password. Without a password, the WebUI can only be opened with the IP address or a local name like `tower` or `tower.local`: this prevents access by malicious websites with DNS rebinding. Other names must be added to `WEB_ALLOWED_HOSTS`. The connection is not encrypted: never expose the port to the internet.
- **Docker socket**: only used to read the container list for Panel 4. Be aware that access to the Docker socket is equivalent to root access on the host, and that a read-only (`:ro`) mount does **not** restrict this. If you don't want to grant this permission, omit the mount: everything else works without it.

---

## Building From Source

```bash
git clone https://github.com/cmdwedge/aoostar-display.git
cd aoostar-display
docker build -t aoostar-display:latest .
```

To run the Rust test suite locally:

```bash
# requires pkg-config and libudev-dev
cargo test --manifest-path aoostar-rs/Cargo.toml --workspace
```

For maintainers:

- After changing a file in `aoostar-rs/cfg`, copy it to `config` and run `scripts/update-stock-checksums.sh`.
- After changing Rust dependencies, run `scripts/third-party-licenses.py`.
- Images are never published automatically. Run the workflow **Publish Docker Image to GHCR** manually on GitHub, preferably for a version tag.

---

## Credits & Acknowledgements

This project would not exist without the incredible reverse-engineering and open-source work done by the community before it:

- **[Markus Zehnder (`zehnm/aoostar-rs`)](https://github.com/zehnm/aoostar-rs)** — for reverse-engineering the AOOSTAR LCD serial protocol and creating the clean, fast Rust crates (`asterctl`, `asterctl-lcd`, and `aster-sysinfo`) that power the core of this container. All original copyright notices and licenses are preserved intact.
- **Fonts**: HarmonyOS Sans SC and DejaVu Sans (see `aoostar-rs/fonts/`).

Forks, issues, and pull requests are warmly welcome! To report a problem, please use the link at the bottom of the WebUI, or the [form on GitHub](https://github.com/cmdwedge/aoostar-display/issues/new?template=bug_report.yml).

---

## License

The source code is dual-licensed under **[MIT](LICENSE-MIT) OR [Apache-2.0](LICENSE-APACHE)**, matching upstream `zehnm/aoostar-rs`. You are free to use, modify, fork, and redistribute it under either license.

These licenses do **not** cover the included fonts, the AOOSTAR name and logo, and the panel artwork. See [NOTICE](NOTICE) for details and [THIRD-PARTY-LICENSES.txt](THIRD-PARTY-LICENSES.txt) for the Rust crates contained in the binaries.
