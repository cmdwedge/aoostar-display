# Changelog

Changes of the container and the modified `aoostar-rs` tools.
See [aoostar-rs/CHANGELOG.md](aoostar-rs/CHANGELOG.md) for the upstream changes up to the fork.

## 1.1.0 - 2026-12-29

### Added
- WebUI: light and dark mode. By default, the setting of your device is used. The selection at the top of the page is
  stored in the browser.
- WebUI: the version is shown at the bottom of the page, with links to the changelog and for reporting a problem. It is
  also in the first line of the container log.
- WebUI: show if there are unsaved changes, and ask before leaving the page without saving them.

### Fixed
- WebUI: the page was too wide for phones.

### Changed
- Much shorter container log: panel changes (a line every 30 seconds) and the list of all panels and sensors at the start
  are no longer logged by default. Set the log level to `debug` to see them.
- Unraid template: follow the rules of Community Applications (valid category, plain description, requirements), and use
  drop-down lists for settings with fixed values. Existing installations are not affected.

## 1.0.0 - 2026-12-26

First release. The changes below are relative to the earlier images without a version number.

### Upgrade notes
- `diskRefreshSeconds` and `sensorRefreshSeconds` in `settings.json` were ignored and are now used. Older versions stored
  60 seconds as default for disks: set the disk refresh to 10 seconds in the WebUI to get the previous behavior.
- The SMART option in the WebUI now has precedence over the `ENABLE_SMART` variable.
- Panel 1 uses the new background image `default_1_overview.jpg`. `default_1_index.jpg` is still included for custom panels.
- Without a password, the WebUI can only be opened with the IP address or a local host name. Set `WEB_ALLOWED_HOSTS` or
  `WEB_PASSWORD` to use another name, e.g. for a reverse proxy.
- API clients must send `POST` requests with the header `Content-Type: application/json`.

### Fixed
- Environment variables were ignored on first start, and values like `True` created an invalid `settings.json`.
- Custom `monitor.json` and sensor mapping files were overwritten when starting the container.
- Unraid: only parity and disks 1-5 were considered for the array size and the standby state. The display could be switched
  off while other disks were active.
- Unraid: spun-down disks were not recognized and accessed with `smartctl`. Active disks without a temperature were shown as standby.
- Unraid: pools with a custom name were missing, and SSD temperatures could be shown for the wrong drive.
- The display and the WebUI stopped working if a panel was selected that does not exist.
- Stalled or slow connections blocked the WebUI.
- A single invalid request could crash the display process, even without knowing the password. The `tiny_http` library was
  replaced with a minimal server that limits the size, duration, and number of requests.
- Panels 1 and 2 showed the unit ℃ if Fahrenheit was selected.
- The mainboard temperature was never updated if it was read from a fallback sensor.
- Panel 3 showed an empty drive like `0G/2T` for the additional drives of a pool. They now refer to the first drive of the
  pool, e.g. `+SSD1`. Unformatted drives only show their size.
- VM names with special characters like `&` were always shown as stopped.
- The metrics collector was not restarted after an error.
- The WebUI was not available without a display. A missing or disconnected display is now shown in the WebUI, and connected
  again automatically.
- Changed settings were only applied to the sensors after the current refresh interval of up to 5 minutes.
- `custom_sensors.sh` was not restarted after an error.
- An unrelated serial device could be used if the display was not found.
- WebUI: failed changes were not reported, and removed containers and VMs could not be unpinned.

### Added
- Optional WebUI password with the `WEB_PASSWORD` environment variable.
- Protection against DNS rebinding, and the `WEB_ALLOWED_HOSTS` environment variable.
- License information in the container image.
- Icon for the Unraid template.

### Changed
- Panel 2 shows the temperature of the hottest drive below "STORAGE" instead of the mainboard temperature. The sensor
  `motherboard_temperature` is still available for custom panels.
- The WebUI validates all settings and rejects requests from other websites.
- `asterctl` is restarted with an increasing delay after repeated errors.
- Images are only published manually and after all tests have passed. Dependencies are checked for known vulnerabilities.
- Updated dependencies with known vulnerabilities.
