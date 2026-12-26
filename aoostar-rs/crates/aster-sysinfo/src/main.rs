// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: Copyright (c) 2025 Markus Zehnder
// SPDX-FileCopyrightText: Copyright (c) 2026 cmdwedge (Unraid, Docker and VM integration)

#![forbid(non_ascii_idents)]
#![deny(unsafe_code)]

use clap::Parser;
use env_logger::Env;
use itertools::Itertools;
use log::{debug, error, info, warn};
use regex::Regex;
use std::cmp::PartialEq;
use std::collections::HashMap;
use std::fmt::Display;
use std::fs;
use std::io::{BufWriter, Write};
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, exit};
use std::thread::sleep;
use std::time::{Duration, Instant, SystemTime};
use sysinfo::{Components, DiskKind, Disks, Networks, System};
use tempfile::Builder;

/// Proof of concept sensor value collection for the asterctl screen control tool.
/// Interval for checking if settings.json was modified while waiting for the next update
const SETTINGS_CHECK_INTERVAL: Duration = Duration::from_secs(1);

#[derive(Parser, Debug)]
#[command(version, about, long_about = None)]
struct Args {
    /// Output sensor file.
    #[arg(short, long)]
    out: Option<PathBuf>,

    /// Temporary directory for preparing the output sensor file.
    ///
    /// The system temp directory is used if not specified.
    /// The temp directory must be on the same file system for atomic rename operation!
    #[arg(short, long)]
    temp_dir: Option<PathBuf>,

    /// Print values in console
    #[arg(long)]
    console: bool,

    /// System sensor refresh interval in seconds
    #[arg(short, long)]
    refresh: Option<u16>,

    /// Enable individual disk refresh logic as used in AOOSTAR-X. Refresh interval in seconds.
    #[arg(long)]
    disk_refresh: Option<u16>,

    /// Retrieve drive temperature if `disk-update` option is enabled.
    ///
    /// Requires smartctl and password-less sudo!
    #[cfg(target_os = "linux")]
    #[arg(long)]
    smartctl: bool,

    /// Optional settings file path (e.g. /config/settings.json)
    #[arg(long)]
    settings: Option<PathBuf>,

    /// Override primary network interface (e.g. eth1, br0)
    #[arg(long)]
    network_interface: Option<String>,

    /// Temperature unit: C or F
    #[arg(long)]
    temp_unit: Option<String>,
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    env_logger::Builder::from_env(Env::default().default_filter_or("info")).init();

    let args = Args::parse();
    #[cfg(target_os = "linux")]
    let use_smartctl = args.smartctl;
    #[cfg(not(target_os = "linux"))]
    let use_smartctl = false;

    if let Some(out_file) = &args.out
        && let Some(parent) = out_file.parent()
    {
        fs::create_dir_all(parent)?;
    }
    let mut sensors = HashMap::with_capacity(64);
    let mut sysinfo_source =
        SysinfoSource::new(args.settings, args.network_interface, args.temp_unit);
    sysinfo_source.cli_smartctl = use_smartctl;

    // Without a refresh option the tool runs once and exits. Otherwise, the intervals from
    // settings.json take precedence, so that they can be changed at runtime.
    let cli_refresh = args.refresh.unwrap_or_default();
    let cli_disk_refresh = args.disk_refresh.unwrap_or_default();
    let mut refresh = sysinfo_source.sensor_refresh(cli_refresh);
    let mut disk_refresh = sysinfo_source.disk_refresh(cli_disk_refresh);

    let mut disk_refresh_time = Instant::now();
    if !disk_refresh.is_zero() {
        refresh_storage_sensors(&mut sensors, &sysinfo_source);
    }

    if !refresh.is_zero() {
        info!(
            "Starting aster-sysinfo with refresh={}ms (temp_unit={})",
            refresh.as_millis(),
            if sysinfo_source.temp_unit_is_f {
                "F"
            } else {
                "C"
            }
        );
    }

    loop {
        let upd_start_time = Instant::now();

        let settings_changed = sysinfo_source.check_reload_settings();
        if settings_changed {
            refresh = sysinfo_source.sensor_refresh(cli_refresh);
            disk_refresh = sysinfo_source.disk_refresh(cli_disk_refresh);
        }
        sysinfo_source.refresh();
        if let Err(e) = sysinfo_source.update_sensors(&mut sensors) {
            if refresh.is_zero() {
                return Err(e);
            }
            error!("Failed to update sensors: {e}");
        }

        if !disk_refresh.is_zero()
            && (settings_changed || disk_refresh_time.elapsed() > disk_refresh)
        {
            debug!("Refreshing individual disks");
            refresh_storage_sensors(&mut sensors, &sysinfo_source);
            disk_refresh_time = Instant::now();
        }

        if let Some(out_file) = &args.out {
            // a failed write must not stop the collector: the display would show frozen values
            if let Err(e) = write_sensor_file(out_file, args.temp_dir.as_deref(), &sensors) {
                if refresh.is_zero() {
                    return Err(e);
                }
                error!("Failed to write sensor file {}: {e}", out_file.display());
            }
        }

        if args.console {
            // pretty print console output with sorted keys
            for (label, value) in sensors.iter().sorted() {
                println!("{}: {}", label, value);
            }
            println!();
        }

        if refresh.is_zero() {
            break;
        }

        sysinfo_source.wait_for_update(refresh.saturating_sub(upd_start_time.elapsed()));
    }

    Ok(())
}

fn refresh_storage_sensors(sensors: &mut HashMap<String, String>, source: &SysinfoSource) {
    if let Err(e) =
        update_linux_storage_sensors(sensors, source.effective_smartctl(), source.temp_unit_is_f)
    {
        warn!("Failed to update storage sensors: {e}");
    }
}

fn write_sensor_file(
    out_file: &Path,
    temp_dir: Option<&Path>,
    sensors: &HashMap<String, String>,
) -> Result<(), Box<dyn std::error::Error>> {
    if out_file.is_dir() {
        error!("Output cannot be a directory: {}", out_file.display());
        exit(1);
    }

    // make sure our sensor file can be read by everyone on unix
    #[allow(unused_mut)]
    let mut builder = Builder::new();
    #[cfg(unix)]
    {
        let all_read_perm = fs::Permissions::from_mode(0o664);
        builder.permissions(all_read_perm);
    }
    let tmp_file = if let Some(temp_path) = temp_dir {
        fs::create_dir_all(temp_path)?;

        debug!("Creating a new named temp file in {temp_path:?}");
        builder.tempfile_in(temp_path)?
    } else {
        debug!("Creating a new named temp file");
        builder.tempfile()?
    };

    debug!("Writing sensor temp file...");
    let mut stream = BufWriter::new(&tmp_file);

    for (label, value) in sensors.iter() {
        writeln!(stream, "{label}: {value}")?;
    }

    stream.flush()?;
    drop(stream);
    debug!("Renaming temp file to: {out_file:?}");
    tmp_file.persist(out_file)?;

    Ok(())
}

#[derive(Debug, Clone)]
pub struct NetDevStats {
    pub name: String,
    pub rx_bytes: u64,
    pub tx_bytes: u64,
}

pub fn read_proc_net_dev(path: &Path) -> Vec<NetDevStats> {
    let mut stats = Vec::new();
    let Ok(content) = fs::read_to_string(path) else {
        return stats;
    };

    for line in content.lines() {
        let line = line.trim();
        if !line.contains(':') {
            continue;
        }
        let Some((iface, data)) = line.split_once(':') else {
            continue;
        };
        let iface = iface.trim().to_string();
        let cols: Vec<&str> = data.split_whitespace().collect();
        if cols.len() >= 9 {
            let rx_bytes = cols[0].parse::<u64>().unwrap_or(0);
            let tx_bytes = cols[8].parse::<u64>().unwrap_or(0);
            stats.push(NetDevStats {
                name: iface,
                rx_bytes,
                tx_bytes,
            });
        }
    }

    stats
}

pub fn get_host_unraid_ip() -> Option<String> {
    let var_ini = Path::new("/var/local/emhttp/var.ini");
    if let Ok(content) = fs::read_to_string(var_ini) {
        for line in content.lines() {
            let line = line.trim();
            if (line.starts_with("IPADDR=") || line.starts_with("IPADDR:0="))
                && let Some((_, val)) = line.split_once('=')
            {
                let ip = val.trim().trim_matches('"').trim();
                if !ip.is_empty() && ip != "0.0.0.0" {
                    return Some(ip.to_string());
                }
            }
        }
    }
    None
}

pub fn read_setting_from_file(path: &Path, key: &str) -> Option<String> {
    let content = fs::read_to_string(path).ok()?;
    let pattern = format!(
        r#""{}"\s*:\s*(?:"([^"]*)"|([A-Za-z0-9_.-]+))"#,
        regex::escape(key)
    );
    let re = Regex::new(&pattern).ok()?;
    let caps = re.captures(&content)?;
    caps.get(1)
        .or_else(|| caps.get(2))
        .map(|m| m.as_str().trim().to_string())
}

/// Read a refresh interval in seconds from settings.json. Zero is treated as not set.
fn read_interval(path: &Path, key: &str) -> Option<u16> {
    read_setting_from_file(path, key)
        .and_then(|v| v.parse::<u16>().ok())
        .filter(|v| *v > 0)
}

fn effective_interval(cli_value: u16, setting: Option<u16>) -> Duration {
    if cli_value == 0 {
        return Duration::ZERO;
    }
    Duration::from_secs(setting.unwrap_or(cli_value) as u64)
}

pub fn format_temperature(celsius: f32, is_fahrenheit: bool) -> String {
    if is_fahrenheit {
        format!("{:.0}", (celsius * 1.8 + 32.0).round())
    } else {
        format!("{:.0}", celsius.round())
    }
}

pub struct SysinfoSource {
    sys: System,
    disks: Disks,
    components: Components,
    networks: Networks,
    last_refresh: Option<Instant>,
    refresh_duration: Option<Duration>,
    prev_host_traffic: HashMap<String, (u64, u64, Instant)>,
    settings_path: PathBuf,
    last_settings_mtime: Option<SystemTime>,
    pub temp_unit_is_f: bool,
    pub configured_interface: Option<String>,
    pub cli_smartctl: bool,
    pub settings_smartctl: Option<bool>,
    settings_sensor_refresh: Option<u16>,
    settings_disk_refresh: Option<u16>,
    last_reported_iface: Option<String>,
    pinned_containers: Vec<String>,
    pinned_vms: Vec<String>,
    docker_socket: PathBuf,
    libvirt_config_dir: PathBuf,
    libvirt_run_dir: PathBuf,
    docker_status_msg: Option<String>,
    vm_status_msg: Option<String>,
}

impl Default for SysinfoSource {
    fn default() -> Self {
        Self::new(None, None, None)
    }
}

impl SysinfoSource {
    pub fn new(
        settings_path: Option<PathBuf>,
        forced_network_iface: Option<String>,
        temp_unit: Option<String>,
    ) -> Self {
        let effective_settings =
            settings_path.unwrap_or_else(|| PathBuf::from("/config/settings.json"));
        let last_settings_mtime = fs::metadata(&effective_settings)
            .and_then(|m| m.modified())
            .ok();

        let temp_unit_is_f = if let Some(u) = temp_unit {
            u.to_uppercase().starts_with('F')
        } else if let Some(u) = read_setting_from_file(&effective_settings, "tempUnit") {
            u.to_uppercase().starts_with('F')
        } else if let Ok(u) = std::env::var("TEMP_UNIT") {
            u.to_uppercase().starts_with('F')
        } else {
            false
        };

        let configured_interface = forced_network_iface.or_else(|| {
            if let Some(i) = read_setting_from_file(&effective_settings, "interface") {
                let t = i.trim();
                if !t.is_empty() && t != "auto" {
                    return Some(t.to_string());
                }
                if t == "auto" {
                    return None;
                }
            }
            if let Ok(i) = std::env::var("NETWORK_INTERFACE") {
                let t = i.trim();
                if !t.is_empty() && t != "auto" {
                    return Some(t.to_string());
                }
            }
            None
        });

        let settings_smartctl = read_setting_from_file(&effective_settings, "enableSmart")
            .and_then(|v| v.parse::<bool>().ok());
        let settings_sensor_refresh = read_interval(&effective_settings, "sensorRefreshSeconds");
        let settings_disk_refresh = read_interval(&effective_settings, "diskRefreshSeconds");
        let (pinned_containers, pinned_vms) = read_pinned_lists(&effective_settings);
        let env_path = |key: &str, default: &str| {
            std::env::var(key)
                .ok()
                .filter(|v| !v.trim().is_empty())
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(default))
        };

        Self {
            sys: System::new_all(),
            disks: Disks::new(),
            components: Components::new(),
            networks: Networks::new(),
            last_refresh: None,
            refresh_duration: None,
            prev_host_traffic: HashMap::new(),
            settings_path: effective_settings,
            last_settings_mtime,
            temp_unit_is_f,
            configured_interface,
            cli_smartctl: false,
            settings_smartctl,
            settings_sensor_refresh,
            settings_disk_refresh,
            last_reported_iface: None,
            pinned_containers,
            pinned_vms,
            docker_socket: env_path("DOCKER_SOCKET", "/var/run/docker.sock"),
            libvirt_config_dir: env_path("LIBVIRT_CONFIG_DIR", "/etc/libvirt/qemu"),
            libvirt_run_dir: env_path("LIBVIRT_RUN_DIR", "/var/run/libvirt/qemu"),
            docker_status_msg: None,
            vm_status_msg: None,
        }
    }

    /// `sensors.enableSmart` from settings.json, falling back to the command line option.
    pub fn effective_smartctl(&self) -> bool {
        self.settings_smartctl.unwrap_or(self.cli_smartctl)
    }

    /// Sensor refresh interval: settings.json value if available, else the command line value.
    /// Zero (= run once) if not enabled on the command line.
    pub fn sensor_refresh(&self, cli_value: u16) -> Duration {
        effective_interval(cli_value, self.settings_sensor_refresh)
    }

    /// Disk refresh interval, same logic as [Self::sensor_refresh].
    pub fn disk_refresh(&self, cli_value: u16) -> Duration {
        effective_interval(cli_value, self.settings_disk_refresh)
    }

    /// Wait until the next update is due. Returns early if `settings.json` was modified, otherwise a
    /// change would only be applied after the current interval of up to 5 minutes.
    pub fn wait_for_update(&self, duration: Duration) {
        let start = Instant::now();
        loop {
            let remaining = duration.saturating_sub(start.elapsed());
            if remaining.is_zero() {
                return;
            }
            sleep(remaining.min(SETTINGS_CHECK_INTERVAL));
            if self.modified_settings_mtime().is_some() {
                return;
            }
        }
    }

    /// Modification time of `settings.json` if it's not the version which was last loaded.
    fn modified_settings_mtime(&self) -> Option<SystemTime> {
        fs::metadata(&self.settings_path)
            .and_then(|m| m.modified())
            .ok()
            .filter(|mtime| Some(*mtime) != self.last_settings_mtime)
    }

    /// Checks if `settings.json` changed on disk and live-reloads `tempUnit`, `interface`, `enableSmart`,
    /// and the refresh intervals.
    /// Returns `true` if any setting changed.
    pub fn check_reload_settings(&mut self) -> bool {
        let Some(mtime) = self.modified_settings_mtime() else {
            return false;
        };
        self.last_settings_mtime = Some(mtime);

        let mut changed = false;

        let (pinned_containers, pinned_vms) = read_pinned_lists(&self.settings_path);
        if pinned_containers != self.pinned_containers {
            info!("Reloaded docker.pinnedContainers: {:?}", pinned_containers);
            self.pinned_containers = pinned_containers;
        }
        if pinned_vms != self.pinned_vms {
            info!("Reloaded vms.pinnedVms: {:?}", pinned_vms);
            self.pinned_vms = pinned_vms;
        }

        if let Some(u) = read_setting_from_file(&self.settings_path, "tempUnit") {
            let new_is_f = u.to_uppercase().starts_with('F');
            if new_is_f != self.temp_unit_is_f {
                info!(
                    "Reloaded tempUnit from {:?}: {}",
                    self.settings_path,
                    if new_is_f { "F" } else { "C" }
                );
                self.temp_unit_is_f = new_is_f;
                changed = true;
            }
        }

        if let Some(i) = read_setting_from_file(&self.settings_path, "interface") {
            let t = i.trim();
            let new_iface = if t.is_empty() || t == "auto" {
                None
            } else {
                Some(t.to_string())
            };
            if new_iface != self.configured_interface {
                info!(
                    "Reloaded network.interface from {:?}: {:?}",
                    self.settings_path, new_iface
                );
                self.configured_interface = new_iface;
                changed = true;
            }
        }

        if let Some(s) = read_setting_from_file(&self.settings_path, "enableSmart")
            .and_then(|v| v.parse::<bool>().ok())
            && Some(s) != self.settings_smartctl
        {
            info!(
                "Reloaded sensors.enableSmart from {:?}: {s}",
                self.settings_path
            );
            self.settings_smartctl = Some(s);
            changed = true;
        }

        let sensor_refresh = read_interval(&self.settings_path, "sensorRefreshSeconds");
        let disk_refresh = read_interval(&self.settings_path, "diskRefreshSeconds");
        if sensor_refresh != self.settings_sensor_refresh
            || disk_refresh != self.settings_disk_refresh
        {
            info!("Reloaded refresh intervals: sensors={sensor_refresh:?}, disks={disk_refresh:?}");
            self.settings_sensor_refresh = sensor_refresh;
            self.settings_disk_refresh = disk_refresh;
            changed = true;
        }

        changed
    }

    pub fn refresh(&mut self) {
        self.sys.refresh_all();
        debug!("Refreshing disks, components, networks");
        self.disks.refresh(false);
        self.components.refresh(false);
        self.networks.refresh(false);

        if let Some(last_refresh) = self.last_refresh {
            self.refresh_duration = Some(last_refresh.elapsed());
        }
        self.last_refresh = Some(Instant::now());
    }

    fn update_sensors(
        &mut self,
        sensors: &mut HashMap<String, String>,
    ) -> Result<(), Box<dyn std::error::Error>> {
        debug!("Refreshing sensors");
        for cpu in self.sys.cpus() {
            add_sensor(
                sensors,
                format!("cpu_{}_frequency", cpu.name()),
                cpu.frequency(),
            );
            add_sensor(
                sensors,
                format!("cpu_{}_usage", cpu.name()),
                format!("{:.2}", cpu.cpu_usage()),
            );
        }

        add_sensor(
            sensors,
            "cpu_usage_percent".to_string(),
            format!("{:.2}", self.sys.global_cpu_usage()),
        );

        let load_avg = System::load_average();
        add_sensor(sensors, "load_avg_one", format!("{:.2}", load_avg.one));
        add_sensor(sensors, "load_avg_five", format!("{:.2}", load_avg.five));
        add_sensor(
            sensors,
            "load_avg_fifteen",
            format!("{:.2}", load_avg.fifteen),
        );

        // RAM and swap information:
        add_sensor(sensors, "mem_free_bytes", self.sys.free_memory());
        add_sensor(sensors, "mem_free", format_bytes(self.sys.free_memory()));
        add_sensor(sensors, "mem_total_bytes", self.sys.total_memory());
        add_sensor(sensors, "mem_total", format_bytes(self.sys.total_memory()));
        add_sensor(sensors, "mem_used_bytes", self.sys.used_memory());
        add_sensor(sensors, "mem_used", format_bytes(self.sys.used_memory()));
        let total_mem = self.sys.total_memory();
        let mem_pct = if total_mem > 0 {
            (self.sys.used_memory() as f64 * 100.0) / total_mem as f64
        } else {
            0.0
        };
        add_sensor(sensors, "mem_usage_percent", format!("{:.1}", mem_pct));

        add_sensor(sensors, "swap_free_bytes", self.sys.free_swap());
        add_sensor(sensors, "swap_free", format_bytes(self.sys.free_swap()));
        add_sensor(sensors, "swap_total_bytes", self.sys.total_swap());
        add_sensor(sensors, "swap_total", format_bytes(self.sys.total_swap()));
        add_sensor(sensors, "swap_used_bytes", self.sys.used_swap());
        add_sensor(sensors, "swap_used", format_bytes(self.sys.used_swap()));
        let total_swap = self.sys.total_swap();
        let swap_pct = if total_swap > 0 {
            (self.sys.used_swap() as f64 * 100.0) / total_swap as f64
        } else {
            0.0
        };
        add_sensor(sensors, "swap_usage_percent", format!("{:.1}", swap_pct));

        // System information:
        let up_secs = System::uptime();
        let up_days = up_secs / 86400;
        let up_hours = (up_secs - (up_days * 86400)) / 3600;
        let up_mins = (up_secs - (up_days * 86400) - (up_hours * 3600)) / 60;
        add_sensor(sensors, "system_uptime_sec", up_secs);
        /*
        Time to look into ftl for i18n
        The coreutils project did a lot of work that could be used:
        https://github.com/uutils/coreutils/blob/main/src/uucore/src/lib/mods/locale.rs
        Then this would be the easy way to format the time, just uses a lot of setup code:

        uptime-format = { $days ->
            [0] { $time }
            [one] { $days } day, { $time }
           *[other] { $days } days { $time }
        }

        translate!(
            "uptime-format",
            "days" => up_days,
            "time" => format!("{up_hours:02}:{up_mins:02}")
        )
         */
        let day_string = match up_days {
            0 => "",
            1 => "1 day, ",
            n => &format!("{n} days "),
        };
        add_sensor(
            sensors,
            "system_uptime",
            format!("{day_string}{up_hours:02}:{up_mins:02}"),
        );

        if let Some(name) = System::name() {
            add_sensor(sensors, "system_name", name);
        }
        if let Some(kernel_version) = System::kernel_version() {
            add_sensor(sensors, "system_kernel_version", kernel_version);
        }
        if let Some(os_version) = System::os_version() {
            add_sensor(sensors, "system_os_version", os_version);
        }
        if let Some(host_name) = System::host_name() {
            add_sensor(sensors, "system_hostname", host_name);
        }

        add_sensor(sensors, "cpu_count", self.sys.cpus().len());
        add_sensor(sensors, "total_processes", self.sys.processes().len());

        // disks' information:
        let unraid = Path::new(UNRAID_DISKS_INI).exists();
        let mut ssd_idx = 0;
        let mut hdd_idx = 0;
        for disk in &self.disks {
            let label;
            match disk.kind() {
                DiskKind::SSD => {
                    label = format!("storage_ssd[{}]", ssd_idx);
                    ssd_idx += 1;
                }
                DiskKind::HDD => {
                    label = format!("storage_hdd[{}]", hdd_idx);
                    hdd_idx += 1;
                }
                _ => continue,
            }
            let total_space = disk.total_space();
            let avail_space = disk.available_space();
            let used = total_space.saturating_sub(avail_space);
            let usage_int = (used * 100).checked_div(total_space).unwrap_or(0);
            let usage_f64 = if total_space > 0 {
                (used as f64 * 100.0) / total_space as f64
            } else {
                0.0
            };

            // special label for AOOSTAR-X system panel. On Unraid, the slots are filled from disks.ini.
            if !unraid {
                add_sensor(sensors, format!("{label}_usage_percent"), usage_int);
            }

            // using similar labels as AOOSTAR-X, but combining `{label2}_{label}`
            let device = disk.name().to_string_lossy().replace(' ', "_");
            add_sensor(sensors, format!("disk_{device}_total_bytes"), total_space);
            add_sensor(
                sensors,
                format!("disk_{device}_total"),
                format_bytes(total_space),
            );
            add_sensor(sensors, format!("disk_{device}_used_bytes"), used);
            add_sensor(sensors, format!("disk_{device}_used"), format_bytes(used));
            add_sensor(sensors, format!("disk_{device}_free_bytes"), avail_space);
            add_sensor(
                sensors,
                format!("disk_{device}_free"),
                format_bytes(avail_space),
            );
            add_sensor(
                sensors,
                format!("disk_{device}_usage_percent"),
                format!("{:.1}", usage_f64),
            );
        }

        // The sensors are kept between updates. The fallback values below are only used if there's no
        // component: remove the previous values, otherwise a fallback value would never be updated.
        for label in [
            "motherboard_temperature",
            "temperature_motherboard",
            "temperature_memory",
        ] {
            sensors.remove(label);
        }

        // Components temperature:
        let mut nvme_component_idx = 0;
        for component in &self.components {
            if let Some(temperature) = component.temperature() {
                let c_label = component.label();
                let label = if c_label.contains("spd5118") {
                    "temperature_memory".to_string()
                } else if c_label.contains("amdgpu") {
                    "temperature_gpu".to_string()
                } else if c_label.contains("Tctl")
                    || c_label.contains("Tdie")
                    || c_label.contains("Package id 0")
                    || c_label.contains("Core 0")
                    || c_label.contains("cpu")
                    || c_label.contains("CPU")
                {
                    "temperature_cpu".to_string()
                } else if (c_label.contains("Composite") && !c_label.contains("nvme"))
                    || c_label.contains("Motherboard")
                    || c_label.contains("System")
                    || c_label.contains("temp1")
                {
                    "temperature_motherboard".to_string()
                } else {
                    format!("temperature_{}", c_label.replace(' ', "_"))
                };

                let unit_str = if self.temp_unit_is_f { "°F" } else { "°C" };
                add_sensor(sensors, format!("{label}#unit"), unit_str);
                add_sensor(
                    sensors,
                    label.clone(),
                    format_temperature(temperature, self.temp_unit_is_f),
                );

                let disp_temp = format_temperature(temperature, self.temp_unit_is_f);
                // Direct convenience aliases matching Aoostar standard names
                if label == "temperature_cpu" {
                    add_sensor(sensors, "cpu_temperature", &disp_temp);
                } else if label == "temperature_gpu" {
                    add_sensor(sensors, "gpu_temperature", &disp_temp);
                } else if label == "temperature_memory" {
                    add_sensor(sensors, "memory_Temperature", &disp_temp);
                } else if label == "temperature_motherboard" {
                    add_sensor(sensors, "motherboard_temperature", &disp_temp);
                }

                // If this is an NVMe temperature component, take only the primary Composite sensor per physical drive.
                // The component order doesn't match the Unraid pool order: on Unraid, the slots are only
                // filled in `update_unraid_storage_sensors`, which knows the device of each slot.
                if !unraid
                    && c_label.contains("Composite")
                    && c_label.to_lowercase().contains("nvme")
                {
                    add_sensor(
                        sensors,
                        format!("storage_ssd[{nvme_component_idx}]_temperature"),
                        &disp_temp,
                    );
                    add_sensor(
                        sensors,
                        format!("storage_ssd[{nvme_component_idx}]['temperature']"),
                        &disp_temp,
                    );
                    nvme_component_idx += 1;
                }
            }
        }

        add_sensor(
            sensors,
            "temperature_unit",
            if self.temp_unit_is_f { "℉" } else { "℃" },
        );

        // Fallback for motherboard temperature if not discovered above
        if !sensors.contains_key("motherboard_temperature") {
            if let Some(mb_temp) = get_fallback_motherboard_temp() {
                let disp_mb = format_temperature(mb_temp, self.temp_unit_is_f);
                add_sensor(sensors, "motherboard_temperature", &disp_mb);
                add_sensor(sensors, "temperature_motherboard", &disp_mb);
            } else if let Some(cpu_temp) = sensors.get("cpu_temperature").cloned() {
                add_sensor(sensors, "motherboard_temperature", &cpu_temp);
                add_sensor(sensors, "temperature_motherboard", &cpu_temp);
            }
        }

        // Memory usage in GB and fallback for memory_Temperature if no SPD temp sensor
        // Memory usage in GB (e.g. 5.8G/64G) for RAM sub-bubble
        let used_gb = self.sys.used_memory() as f64 / 1_073_741_824.0;
        let total_gb = self.sys.total_memory() as f64 / 1_073_741_824.0;
        let mem_summary = format!("{:.1}G/{:.0}G", used_gb, total_gb);
        add_sensor(sensors, "mem_used_gb", format!("{:.1}G", used_gb));
        add_sensor(sensors, "mem_used_summary", &mem_summary);
        add_sensor(sensors, "memory_Temperature", &mem_summary);
        if !sensors.contains_key("temperature_memory") {
            add_sensor(sensors, "temperature_memory", &mem_summary);
        }

        // GPU load percentage from /sys/class/drm
        let gpu_load = get_gpu_busy_percent().unwrap_or(0);
        add_sensor(sensors, "gpu_core", gpu_load);
        add_sensor(sensors, "gpu_usage_percent", gpu_load);

        // Network interfaces & throughput:
        // Support bridge mode by checking if host procfs is mounted at /host/proc/net/dev
        let host_proc_net = Path::new("/host/proc/net/dev");
        let host_devs = if host_proc_net.exists() {
            read_proc_net_dev(host_proc_net)
        } else {
            Vec::new()
        };

        let configured_iface = self.configured_interface.clone();
        let host_lan_ip = get_host_unraid_ip();

        let mut best_interface: Option<(String, u64, Option<String>, u64)> = None;

        if !host_devs.is_empty() {
            debug!(
                "Reading physical host network statistics from /host/proc/net/dev (bridge network mode)"
            );
            for net_dev in host_devs {
                let if_name = net_dev.name.to_lowercase();
                if if_name == "lo"
                    || if_name.starts_with("docker")
                    || if_name.starts_with("veth")
                    || if_name.starts_with("virbr")
                    || if_name.starts_with("tun")
                    || if_name.starts_with("tap")
                {
                    continue;
                }

                let is_supported = [
                    "eth", "en", "em", "br", "bond", "wlan", "wlp", "wlo", "vlan",
                ]
                .iter()
                .any(|prefix| if_name.starts_with(prefix));

                if !is_supported {
                    continue;
                }

                let now = Instant::now();
                let (rx_speed, tx_speed) = if let Some(&(prev_rx, prev_tx, prev_time)) =
                    self.prev_host_traffic.get(&net_dev.name)
                {
                    let interval_ms = prev_time.elapsed().as_millis() as u64;
                    let speed = |bytes: u64, prev: u64| {
                        (bytes.saturating_sub(prev) * 1000)
                            .checked_div(interval_ms)
                            .unwrap_or(0)
                    };
                    (
                        speed(net_dev.rx_bytes, prev_rx),
                        speed(net_dev.tx_bytes, prev_tx),
                    )
                } else {
                    (0, 0)
                };
                self.prev_host_traffic.insert(
                    net_dev.name.clone(),
                    (net_dev.rx_bytes, net_dev.tx_bytes, now),
                );

                add_sensor(
                    sensors,
                    format!("network_{}_download_speed", net_dev.name),
                    format_network_speed(rx_speed),
                );
                add_sensor(
                    sensors,
                    format!("network_{}_upload_speed", net_dev.name),
                    format_network_speed(tx_speed),
                );
                add_sensor(
                    sensors,
                    format!("network_{}_total_received_bytes", net_dev.name),
                    net_dev.rx_bytes,
                );
                add_sensor(
                    sensors,
                    format!("network_{}_total_received", net_dev.name),
                    format_bytes(net_dev.rx_bytes),
                );
                add_sensor(
                    sensors,
                    format!("network_{}_total_transmitted_bytes", net_dev.name),
                    net_dev.tx_bytes,
                );
                add_sensor(
                    sensors,
                    format!("network_{}_total_transmitted", net_dev.name),
                    format_bytes(net_dev.tx_bytes),
                );

                let total_traffic = net_dev.rx_bytes + net_dev.tx_bytes;
                let current_bps = rx_speed + tx_speed;

                let active_bonus: u64 = if current_bps > 0 {
                    2_000_000_000_000
                } else {
                    0
                };
                let score: u64 = if let Some(ref forced) = configured_iface {
                    if net_dev.name == *forced || if_name == forced.to_lowercase() {
                        90_000_000_000_000
                    } else {
                        total_traffic
                    }
                } else if if_name == "br0" {
                    10_000_000_000_000 + active_bonus + total_traffic
                } else if if_name == "bond0" {
                    8_000_000_000_000 + active_bonus + total_traffic
                } else if if_name.starts_with("eth") || if_name.starts_with("en") {
                    6_000_000_000_000 + active_bonus + total_traffic
                } else {
                    1_000_000_000_000 + active_bonus + total_traffic
                };

                match &best_interface {
                    None => {
                        best_interface = Some((
                            net_dev.name.clone(),
                            score,
                            host_lan_ip.clone(),
                            current_bps,
                        ));
                    }
                    Some((_, best_score, _, _)) if score > *best_score => {
                        best_interface = Some((
                            net_dev.name.clone(),
                            score,
                            host_lan_ip.clone(),
                            current_bps,
                        ));
                    }
                    _ => {}
                }
            }
        } else {
            // Standard fallback using sysinfo::Networks (when container runs with --net=host)
            for (interface_name, data) in &self.networks {
                let if_name = interface_name.to_lowercase();
                if if_name == "lo"
                    || if_name.starts_with("docker")
                    || if_name.starts_with("veth")
                    || if_name.starts_with("virbr")
                    || if_name.starts_with("tun")
                    || if_name.starts_with("tap")
                {
                    continue;
                }

                let is_supported = [
                    "eth", "en", "em", "br", "bond", "wlan", "wlp", "wlo", "vlan",
                ]
                .iter()
                .any(|prefix| if_name.starts_with(prefix));

                if !is_supported {
                    continue;
                }

                let mut first_ip: Option<String> = host_lan_ip.clone();
                for (idx, addr) in data
                    .ip_networks()
                    .iter()
                    .map(|net| net.addr)
                    .sorted()
                    .enumerate()
                {
                    if first_ip.is_none() && !addr.is_loopback() && !addr.is_unspecified() {
                        first_ip = Some(addr.to_string());
                    }
                    add_sensor(
                        sensors,
                        format!("network_{interface_name}_address{idx}"),
                        addr,
                    );
                }

                let total_traffic = data.total_received() + data.total_transmitted();
                let mut current_bps = 0;

                if let Some(refresh) = self.refresh_duration {
                    let interval = refresh.as_millis() as u64;
                    if let (Some(rx), Some(tx)) = (
                        (1000 * data.received()).checked_div(interval),
                        (1000 * data.transmitted()).checked_div(interval),
                    ) {
                        current_bps = rx + tx;
                        add_sensor(
                            sensors,
                            format!("network_{interface_name}_download_speed"),
                            format_network_speed(rx),
                        );
                        add_sensor(
                            sensors,
                            format!("network_{interface_name}_upload_speed"),
                            format_network_speed(tx),
                        );
                    }
                }

                add_sensor(
                    sensors,
                    format!("network_{interface_name}_total_received_bytes"),
                    data.total_received(),
                );
                add_sensor(
                    sensors,
                    format!("network_{interface_name}_total_received"),
                    format_bytes(data.total_received()),
                );
                add_sensor(
                    sensors,
                    format!("network_{interface_name}_total_transmitted_bytes"),
                    data.total_transmitted(),
                );
                add_sensor(
                    sensors,
                    format!("network_{interface_name}_total_transmitted"),
                    format_bytes(data.total_transmitted()),
                );

                let has_ip = first_ip.is_some();
                let active_bonus: u64 = if current_bps > 0 {
                    2_000_000_000_000
                } else {
                    0
                };

                let score: u64 = if let Some(ref forced) = configured_iface {
                    if interface_name == forced || if_name == forced.to_lowercase() {
                        90_000_000_000_000
                    } else {
                        total_traffic
                    }
                } else if !has_ip {
                    // Interfaces without an IP address should never beat an interface with an IP address!
                    total_traffic
                } else if if_name == "br0" {
                    10_000_000_000_000 + active_bonus + total_traffic
                } else if if_name == "bond0" {
                    8_000_000_000_000 + active_bonus + total_traffic
                } else if if_name.starts_with("eth") || if_name.starts_with("en") {
                    6_000_000_000_000 + active_bonus + total_traffic
                } else {
                    1_000_000_000_000 + active_bonus + total_traffic
                };

                match &best_interface {
                    None => {
                        best_interface =
                            Some((interface_name.clone(), score, first_ip, current_bps));
                    }
                    Some((_, best_score, _, _)) if score > *best_score => {
                        best_interface =
                            Some((interface_name.clone(), score, first_ip, current_bps));
                    }
                    _ => {}
                }
            }
        }

        // Export primary / default network interface aliases
        if let Some((best_if_name, _, best_ip, current_bps)) = best_interface {
            let iface_changed = match &self.last_reported_iface {
                Some(prev) => prev != &best_if_name,
                None => true,
            };
            if iface_changed {
                info!(
                    "Active network monitor: interface='{best_if_name}', IP='{}'",
                    best_ip.as_deref().unwrap_or("none")
                );
                self.last_reported_iface = Some(best_if_name.clone());
            }

            add_sensor(sensors, "net_interface", best_if_name.clone());
            if let Some(ip) = best_ip {
                add_sensor(sensors, "net_ip_address", ip.clone());
                add_sensor(sensors, "net_default_ip_address", ip);
            }
            if let Some(down_speed) = sensors
                .get(&format!("network_{best_if_name}_download_speed"))
                .cloned()
            {
                add_sensor(sensors, "net_download_speed", down_speed.clone());
                add_sensor(sensors, "net_default_download_speed", down_speed);
            }
            if let Some(up_speed) = sensors
                .get(&format!("network_{best_if_name}_upload_speed"))
                .cloned()
            {
                add_sensor(sensors, "net_upload_speed", up_speed.clone());
                add_sensor(sensors, "net_default_upload_speed", up_speed);
            }
            add_sensor(sensors, "net_default_bytes_per_sec", current_bps);
        }

        // On Unraid, it's set together with the other values of disks.ini
        if !Path::new(UNRAID_DISKS_INI).exists() {
            add_max_slot_temperature(sensors);
        }

        self.update_docker_sensors(sensors);
        self.update_vm_sensors(sensors);

        Ok(())
    }

    fn update_docker_sensors(&mut self, sensors: &mut HashMap<String, String>) {
        let result = if self.docker_socket.exists() {
            docker_api_get(&self.docker_socket, "/containers/json?all=1")
                .map(|body| parse_docker_containers(&body))
        } else {
            Err(format!("Docker socket {:?} not mounted", self.docker_socket).into())
        };

        match result {
            Ok(containers) => {
                let total = containers.len();
                let running = containers.iter().filter(|c| c.is_running()).count();
                let problems = containers.iter().filter(|c| c.is_problem()).count();
                let stopped = total - running;

                let msg = "ok".to_string();
                if self.docker_status_msg.as_ref() != Some(&msg) {
                    info!(
                        "Docker monitor: connected to {:?} ({running}/{total} containers running)",
                        self.docker_socket
                    );
                    self.docker_status_msg = Some(msg);
                }

                add_sensor(sensors, "docker_available", true);
                add_sensor(sensors, "docker_total", total);
                add_sensor(sensors, "docker_running", running);
                add_sensor(sensors, "docker_problems", problems);
                add_sensor(sensors, "docker_summary", format!("{running}/{total} UP"));
                add_sensor(
                    sensors,
                    "docker_health_summary",
                    match problems {
                        0 => "All Healthy".to_string(),
                        1 => "1 Issue!".to_string(),
                        n => format!("{n} Issues!"),
                    },
                );
                add_sensor(
                    sensors,
                    "docker_running_summary",
                    format!("Running: {running}"),
                );
                add_sensor(
                    sensors,
                    "docker_stopped_summary",
                    format!("Stopped: {stopped}"),
                );

                let mut names: Vec<&str> = containers.iter().map(|c| c.name.as_str()).collect();
                names.sort_by_key(|n| n.to_lowercase());
                add_sensor(sensors, "docker_all_containers", names.join("|"));

                let slots = build_docker_slots(&containers, &self.pinned_containers);
                write_slots(sensors, "docker_slot", &slots);

                let items = build_docker_items(&containers, &self.pinned_containers);
                write_items(sensors, "docker_item", &items);
            }
            Err(e) => {
                let msg = e.to_string();
                if self.docker_status_msg.as_ref() != Some(&msg) {
                    warn!("Docker monitor unavailable: {msg}");
                    self.docker_status_msg = Some(msg);
                }
                add_sensor(sensors, "docker_available", false);
                add_sensor(sensors, "docker_summary", "N/A");
                add_sensor(sensors, "docker_health_summary", "Not Mounted");
                add_sensor(sensors, "docker_running_summary", "");
                add_sensor(sensors, "docker_stopped_summary", "");
                add_sensor(sensors, "docker_all_containers", "");
                write_slots(sensors, "docker_slot", &[]);
                write_items(sensors, "docker_item", &[]);
            }
        }
    }

    fn update_vm_sensors(&mut self, sensors: &mut HashMap<String, String>) {
        match collect_vms(&self.libvirt_config_dir, &self.libvirt_run_dir) {
            Some(vms) => {
                let total = vms.len();
                let running = vms.iter().filter(|v| v.state == "running").count();
                let paused = vms.iter().filter(|v| v.is_paused()).count();
                let stopped = total - running - paused;
                let active: Vec<&VmInfo> = vms.iter().filter(|v| v.is_active()).collect();
                let vcpus: u32 = active.iter().map(|v| v.vcpus).sum();
                let mem_kib: u64 = active.iter().map(|v| v.mem_kib).sum();

                let msg = "ok".to_string();
                if self.vm_status_msg.as_ref() != Some(&msg) {
                    info!(
                        "VM monitor: reading {:?} ({running}/{total} VMs running)",
                        self.libvirt_config_dir
                    );
                    self.vm_status_msg = Some(msg);
                }

                add_sensor(sensors, "vm_available", true);
                add_sensor(sensors, "vm_total", total);
                add_sensor(sensors, "vm_running", running);
                add_sensor(sensors, "vm_summary", format!("{running}/{total} UP"));
                add_sensor(
                    sensors,
                    "vm_status_summary",
                    if paused > 0 {
                        format!("Up: {running}  Paused: {paused}")
                    } else {
                        format!("Running: {running}")
                    },
                );
                add_sensor(sensors, "vm_stopped_summary", format!("Stopped: {stopped}"));
                add_sensor(
                    sensors,
                    "vm_alloc_summary",
                    format!("{vcpus} vCPU / {}", format_vm_memory(mem_kib)),
                );

                let mut names: Vec<&str> = vms.iter().map(|v| v.name.as_str()).collect();
                names.sort_by_key(|n| n.to_lowercase());
                add_sensor(sensors, "vm_all_vms", names.join("|"));

                let slots = build_vm_slots(&vms, &self.pinned_vms);
                write_slots(sensors, "vm_slot", &slots);

                let items = build_vm_items(&vms, &self.pinned_vms);
                write_items(sensors, "vm_item", &items);
            }
            None => {
                let msg = format!(
                    "libvirt config {:?} not mounted or VM service stopped",
                    self.libvirt_config_dir
                );
                if self.vm_status_msg.as_ref() != Some(&msg) {
                    info!("VM monitor unavailable: {msg}");
                    self.vm_status_msg = Some(msg);
                }
                add_sensor(sensors, "vm_available", false);
                add_sensor(sensors, "vm_summary", "N/A");
                add_sensor(sensors, "vm_status_summary", "Not Mounted");
                add_sensor(sensors, "vm_stopped_summary", "");
                add_sensor(sensors, "vm_alloc_summary", "");
                add_sensor(sensors, "vm_all_vms", "");
                write_slots(sensors, "vm_slot", &[]);
                write_items(sensors, "vm_item", &[]);
            }
        }
    }
}

// ------------------------------------------------------------------------------
// Docker & VM status collectors (Panels 4 & 5)
// ------------------------------------------------------------------------------

const MAX_WATCH_SLOTS: usize = 8;
const MAX_SLOT_NAME_CHARS: usize = 10;

/// Read pinned Docker container and VM names from settings.json (`docker.pinnedContainers`, `vms.pinnedVms`).
pub fn read_pinned_lists(path: &Path) -> (Vec<String>, Vec<String>) {
    let Ok(content) = fs::read_to_string(path) else {
        return (Vec::new(), Vec::new());
    };
    let Ok(root) = serde_json::from_str::<serde_json::Value>(&content) else {
        return (Vec::new(), Vec::new());
    };
    let list = |section: &str, key: &str| -> Vec<String> {
        root.get(section)
            .and_then(|s| s.get(key))
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str())
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .take(MAX_WATCH_SLOTS)
                    .collect()
            })
            .unwrap_or_default()
    };
    (list("docker", "pinnedContainers"), list("vms", "pinnedVms"))
}

fn write_slots(sensors: &mut HashMap<String, String>, prefix: &str, slots: &[String]) {
    for idx in 0..MAX_WATCH_SLOTS {
        let value = slots.get(idx).map(|s| s.as_str()).unwrap_or("");
        add_sensor(sensors, format!("{prefix}[{idx}]"), value);
    }
}

fn write_items(sensors: &mut HashMap<String, String>, prefix: &str, items: &[(String, String)]) {
    add_sensor(sensors, format!("{prefix}_count"), items.len());
    for idx in 0..MAX_WATCH_SLOTS {
        if let Some((name, detail)) = items.get(idx) {
            add_sensor(sensors, format!("{prefix}[{idx}]_name"), name);
            add_sensor(sensors, format!("{prefix}[{idx}]_detail"), detail);
        } else {
            add_sensor(sensors, format!("{prefix}[{idx}]_name"), "");
            add_sensor(sensors, format!("{prefix}[{idx}]_detail"), "");
        }
    }
}

fn truncate_display(name: &str, max_chars: usize) -> String {
    if name.chars().count() > max_chars {
        let mut short: String = name.chars().take(max_chars - 1).collect();
        short.push('\u{2026}');
        short
    } else {
        name.to_string()
    }
}

/// Extract a compact duration token (e.g. "3d", "2h", "45m", "12s") from Docker's Status string.
pub fn parse_docker_duration(status: &str) -> Option<String> {
    let lower = status.to_lowercase();
    let units = [
        ("year", "y"),
        ("month", "mo"),
        ("week", "w"),
        ("day", "d"),
        ("hour", "h"),
        ("minute", "m"),
        ("second", "s"),
    ];
    let tokens: Vec<&str> = lower.split_whitespace().collect();
    for i in 0..tokens.len() {
        let tok = tokens[i].trim_matches(|c: char| !c.is_ascii_alphanumeric());
        if tok == "an" || tok == "a" {
            if let Some(next) = tokens.get(i + 1) {
                let next_clean = next.trim_matches(|c: char| !c.is_ascii_alphabetic());
                for (word, abbr) in units {
                    if next_clean == word || next_clean == format!("{word}s") {
                        return Some(format!("1{abbr}"));
                    }
                }
            }
        } else if tok.chars().all(|c| c.is_ascii_digit())
            && !tok.is_empty()
            && let Some(next) = tokens.get(i + 1)
        {
            let next_clean = next.trim_matches(|c: char| !c.is_ascii_alphabetic());
            for (word, abbr) in units {
                if next_clean == word || next_clean == format!("{word}s") {
                    return Some(format!("{tok}{abbr}"));
                }
            }
        }
    }
    None
}

/// Format a rich 2nd-line detail string with uptime or downtime for a Docker card.
pub fn format_docker_detail(c: &ContainerInfo) -> String {
    let state = c.short_state();
    match parse_docker_duration(&c.status) {
        Some(dur) if c.is_running() => format!("{state} {dur}"),
        Some(dur) => format!("{state} {dur} ago"),
        None => state.to_string(),
    }
}

/// Compact `name: State` label that fits inside a single LCD pill.
pub fn format_slot(name: &str, state: &str) -> String {
    let display = if name.chars().count() > MAX_SLOT_NAME_CHARS {
        let mut short: String = name.chars().take(MAX_SLOT_NAME_CHARS - 1).collect();
        short.push('\u{2026}');
        short
    } else {
        name.to_string()
    };
    format!("{display}: {state}")
}

#[derive(Debug, Clone)]
pub struct ContainerInfo {
    pub name: String,
    pub state: String,
    pub status: String,
}

impl ContainerInfo {
    pub fn is_running(&self) -> bool {
        self.state == "running"
    }

    pub fn is_unhealthy(&self) -> bool {
        self.status.contains("(unhealthy)")
    }

    /// Exit code from Docker's human status, e.g. `Exited (1) 5 minutes ago`.
    pub fn exit_code(&self) -> Option<i32> {
        self.status
            .strip_prefix("Exited (")?
            .split(')')
            .next()?
            .trim()
            .parse()
            .ok()
    }

    /// Crashed, unhealthy, restart-looping or dead. Intentional stops (exit 0, or 137/143 from
    /// `docker stop` SIGKILL/SIGTERM) are NOT treated as problems.
    pub fn is_problem(&self) -> bool {
        if self.is_unhealthy() {
            return true;
        }
        match self.state.as_str() {
            "restarting" | "dead" => true,
            "exited" => !matches!(self.exit_code(), None | Some(0) | Some(137) | Some(143)),
            _ => false,
        }
    }

    pub fn short_state(&self) -> &'static str {
        if self.is_unhealthy() {
            return "Issue";
        }
        match self.state.as_str() {
            "running" => "Up",
            "paused" => "Paused",
            "restarting" => "Restart",
            "dead" => "Dead",
            "exited" if self.is_problem() => "Crash",
            _ => "Off",
        }
    }
}

pub fn parse_docker_containers(json: &str) -> Vec<ContainerInfo> {
    let Ok(serde_json::Value::Array(items)) = serde_json::from_str::<serde_json::Value>(json)
    else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|c| {
            let name = c
                .get("Names")?
                .as_array()?
                .first()?
                .as_str()?
                .trim_start_matches('/')
                .to_string();
            let state = c
                .get("State")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_lowercase();
            let status = c
                .get("Status")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            Some(ContainerInfo {
                name,
                state,
                status,
            })
        })
        .collect()
}

/// Slot order: unpinned problem containers always surface first, then pinned containers in the
/// user's chosen order. With nothing pinned, running containers fill the remaining slots A-Z.
pub fn build_docker_slots(containers: &[ContainerInfo], pinned: &[String]) -> Vec<String> {
    let is_pinned = |name: &str| pinned.iter().any(|p| p.eq_ignore_ascii_case(name));
    let mut slots: Vec<String> = Vec::new();

    let mut problems: Vec<&ContainerInfo> = containers
        .iter()
        .filter(|c| c.is_problem() && !is_pinned(&c.name))
        .collect();
    problems.sort_by_key(|c| c.name.to_lowercase());
    slots.extend(
        problems
            .iter()
            .map(|c| format_slot(&c.name, c.short_state())),
    );

    if pinned.is_empty() {
        let mut running: Vec<&ContainerInfo> = containers
            .iter()
            .filter(|c| c.is_running() && !c.is_problem())
            .collect();
        running.sort_by_key(|c| c.name.to_lowercase());
        slots.extend(
            running
                .iter()
                .map(|c| format_slot(&c.name, c.short_state())),
        );
    } else {
        for p in pinned {
            match containers.iter().find(|c| c.name.eq_ignore_ascii_case(p)) {
                Some(c) => slots.push(format_slot(&c.name, c.short_state())),
                None => slots.push(format_slot(p, "Missing")),
            }
        }
    }

    slots.truncate(MAX_WATCH_SLOTS);
    slots
}

/// Rich `(name, detail)` pairs for the auto-switching 4-card (2-line) Docker panel layout.
pub fn build_docker_items(
    containers: &[ContainerInfo],
    pinned: &[String],
) -> Vec<(String, String)> {
    let is_pinned = |name: &str| pinned.iter().any(|p| p.eq_ignore_ascii_case(name));
    let mut items: Vec<(String, String)> = Vec::new();

    let mut problems: Vec<&ContainerInfo> = containers
        .iter()
        .filter(|c| c.is_problem() && !is_pinned(&c.name))
        .collect();
    problems.sort_by_key(|c| c.name.to_lowercase());
    items.extend(
        problems
            .iter()
            .map(|c| (truncate_display(&c.name, 14), format_docker_detail(c))),
    );

    if pinned.is_empty() {
        let mut running: Vec<&ContainerInfo> = containers
            .iter()
            .filter(|c| c.is_running() && !c.is_problem())
            .collect();
        running.sort_by_key(|c| c.name.to_lowercase());
        items.extend(
            running
                .iter()
                .map(|c| (truncate_display(&c.name, 14), format_docker_detail(c))),
        );
    } else {
        for p in pinned {
            match containers.iter().find(|c| c.name.eq_ignore_ascii_case(p)) {
                Some(c) => items.push((truncate_display(&c.name, 14), format_docker_detail(c))),
                None => items.push((truncate_display(p, 14), "Missing".to_string())),
            }
        }
    }

    items.truncate(MAX_WATCH_SLOTS);
    items
}

/// Minimal HTTP/1.0 GET over the Docker Unix socket (HTTP/1.0 avoids chunked transfer encoding).
/// Only read-only GET requests are ever issued.
#[cfg(unix)]
fn docker_api_get(socket: &Path, path: &str) -> Result<String, Box<dyn std::error::Error>> {
    use std::io::Read;
    use std::os::unix::net::UnixStream;

    let mut stream = UnixStream::connect(socket)?;
    stream.set_read_timeout(Some(Duration::from_secs(3)))?;
    stream.set_write_timeout(Some(Duration::from_secs(3)))?;
    write!(
        stream,
        "GET {path} HTTP/1.0\r\nHost: docker\r\nAccept: application/json\r\n\r\n"
    )?;

    let mut buf = Vec::new();
    stream.read_to_end(&mut buf)?;
    let response = String::from_utf8_lossy(&buf);
    let (head, body) = response
        .split_once("\r\n\r\n")
        .ok_or("Malformed HTTP response from Docker socket")?;
    let status_line = head.lines().next().unwrap_or("");
    if status_line.split_whitespace().nth(1) != Some("200") {
        return Err(format!("Docker API returned '{status_line}'").into());
    }
    Ok(body.to_string())
}

#[cfg(not(unix))]
fn docker_api_get(_socket: &Path, _path: &str) -> Result<String, Box<dyn std::error::Error>> {
    Err("Docker socket monitoring is only supported on Unix".into())
}

#[derive(Debug, Clone)]
pub struct VmInfo {
    pub name: String,
    /// libvirt state: running, paused, pmsuspended, shutoff, crashed, ...
    pub state: String,
    pub vcpus: u32,
    pub mem_kib: u64,
}

impl VmInfo {
    pub fn is_paused(&self) -> bool {
        matches!(self.state.as_str(), "paused" | "pmsuspended")
    }

    pub fn is_active(&self) -> bool {
        self.state == "running" || self.is_paused()
    }

    pub fn short_state(&self) -> &'static str {
        match self.state.as_str() {
            "running" => "Up",
            "paused" | "pmsuspended" => "Paused",
            "crashed" => "Crash",
            _ => "Off",
        }
    }
}

fn to_kib(value: u64, unit: &str) -> u64 {
    match unit.to_lowercase().as_str() {
        "b" | "bytes" => value / 1024,
        "mib" | "m" => value * 1024,
        "gib" | "g" => value * 1024 * 1024,
        "tib" | "t" => value * 1024 * 1024 * 1024,
        _ => value, // KiB is the libvirt default
    }
}

/// Decode the predefined XML entities. `&amp;` must be last to not decode twice.
fn decode_xml_entities(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

pub fn format_vm_memory(mem_kib: u64) -> String {
    let gib = mem_kib as f64 / 1_048_576.0;
    if gib >= 1.0 || mem_kib == 0 {
        format!("{:.0}G", gib.round())
    } else {
        format!("{:.0}M", mem_kib as f64 / 1024.0)
    }
}

/// Read defined VMs from libvirt domain XMLs (`/etc/libvirt/qemu/*.xml`) and their live state
/// from libvirt's runtime status files (`/var/run/libvirt/qemu/<name>.xml` / `.pid`).
/// Returns `None` when the libvirt config directory is not available.
pub fn collect_vms(config_dir: &Path, run_dir: &Path) -> Option<Vec<VmInfo>> {
    let entries = fs::read_dir(config_dir).ok()?;
    let name_re = Regex::new(r"<name>\s*([^<]+?)\s*</name>").ok()?;
    let mem_re = Regex::new(r#"<memory(?:\s+unit=['"](\w+)['"])?\s*>\s*(\d+)\s*</memory>"#).ok()?;
    let vcpu_re = Regex::new(r"<vcpu[^>]*>\s*(\d+)\s*</vcpu>").ok()?;
    let state_re = Regex::new(r#"<domstatus[^>]*\bstate=['"](\w+)['"]"#).ok()?;

    let mut vms = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() || path.extension().and_then(|e| e.to_str()) != Some("xml") {
            continue;
        }
        let Ok(xml) = fs::read_to_string(&path) else {
            continue;
        };
        let name = name_re
            .captures(&xml)
            .and_then(|c| c.get(1))
            .map(|m| decode_xml_entities(m.as_str()))
            .or_else(|| path.file_stem().map(|s| s.to_string_lossy().to_string()))
            .unwrap_or_default();
        if name.is_empty() {
            continue;
        }
        let mem_kib = mem_re
            .captures(&xml)
            .and_then(|c| {
                let value = c.get(2)?.as_str().parse::<u64>().ok()?;
                let unit = c.get(1).map(|m| m.as_str()).unwrap_or("KiB");
                Some(to_kib(value, unit))
            })
            .unwrap_or(0);
        let vcpus = vcpu_re
            .captures(&xml)
            .and_then(|c| c.get(1)?.as_str().parse::<u32>().ok())
            .unwrap_or(0);

        let state = match fs::read_to_string(run_dir.join(format!("{name}.xml"))) {
            Ok(status_xml) => state_re
                .captures(&status_xml)
                .and_then(|c| c.get(1))
                .map(|m| m.as_str().to_lowercase())
                .unwrap_or_else(|| "running".to_string()),
            Err(_) if run_dir.join(format!("{name}.pid")).exists() => "running".to_string(),
            Err(_) => "shutoff".to_string(),
        };

        vms.push(VmInfo {
            name,
            state,
            vcpus,
            mem_kib,
        });
    }
    Some(vms)
}

/// Slot order: pinned VMs in the user's order; with nothing pinned, running/paused VMs first, then A-Z.
pub fn build_vm_slots(vms: &[VmInfo], pinned: &[String]) -> Vec<String> {
    let mut slots: Vec<String> = Vec::new();
    if pinned.is_empty() {
        let mut sorted: Vec<&VmInfo> = vms.iter().collect();
        sorted.sort_by_key(|v| (!v.is_active(), v.name.to_lowercase()));
        slots.extend(sorted.iter().map(|v| format_slot(&v.name, v.short_state())));
    } else {
        for p in pinned {
            match vms.iter().find(|v| v.name.eq_ignore_ascii_case(p)) {
                Some(v) => slots.push(format_slot(&v.name, v.short_state())),
                None => slots.push(format_slot(p, "Missing")),
            }
        }
    }
    slots.truncate(MAX_WATCH_SLOTS);
    slots
}

/// Rich `(name, detail)` pairs for the auto-switching 4-card (2-line) VM panel layout.
pub fn build_vm_items(vms: &[VmInfo], pinned: &[String]) -> Vec<(String, String)> {
    let detail = |v: &VmInfo| {
        if v.vcpus > 0 || v.mem_kib > 0 {
            format!(
                "{} \u{2022} {}C / {}",
                v.short_state(),
                v.vcpus,
                format_vm_memory(v.mem_kib)
            )
        } else {
            v.short_state().to_string()
        }
    };

    let mut items: Vec<(String, String)> = Vec::new();
    if pinned.is_empty() {
        let mut sorted: Vec<&VmInfo> = vms.iter().collect();
        sorted.sort_by_key(|v| (!v.is_active(), v.name.to_lowercase()));
        items.extend(
            sorted
                .iter()
                .map(|v| (truncate_display(&v.name, 14), detail(v))),
        );
    } else {
        for p in pinned {
            match vms.iter().find(|v| v.name.eq_ignore_ascii_case(p)) {
                Some(v) => items.push((truncate_display(&v.name, 14), detail(v))),
                None => items.push((truncate_display(p, 14), "Missing".to_string())),
            }
        }
    }
    items.truncate(MAX_WATCH_SLOTS);
    items
}

fn add_sensor(
    sensors: &mut HashMap<String, String>,
    label: impl Into<String>,
    value: impl Display,
) {
    // The sensor file is line based: a line break in a value would inject another sensor
    let value = value.to_string().replace(['\r', '\n'], " ");
    sensors.insert(label.into(), value);
}

fn get_gpu_busy_percent() -> Option<u32> {
    for card in 0..4 {
        let path = format!("/sys/class/drm/card{card}/device/gpu_busy_percent");
        if let Ok(content) = fs::read_to_string(&path)
            && let Ok(val) = content.trim().parse::<u32>()
        {
            return Some(val);
        }
    }
    None
}

fn get_fallback_motherboard_temp() -> Option<f32> {
    for zone in 0..10 {
        let type_path = format!("/sys/class/thermal/thermal_zone{zone}/type");
        let temp_path = format!("/sys/class/thermal/thermal_zone{zone}/temp");
        if let Ok(type_str) = fs::read_to_string(&type_path) {
            let t = type_str.to_lowercase();
            if (t.contains("acpi")
                || t.contains("soc")
                || t.contains("board")
                || t.contains("x86_pkg")
                || t.contains("pch"))
                && let Ok(temp_str) = fs::read_to_string(&temp_path)
                && let Ok(raw_temp) = temp_str.trim().parse::<f32>()
            {
                let temp = if raw_temp > 1000.0 {
                    raw_temp / 1000.0
                } else {
                    raw_temp
                };
                if temp > 15.0 && temp < 105.0 {
                    return Some(temp);
                }
            }
        }
    }
    // General thermal zone fallback if no specific board zone matched
    for zone in 0..10 {
        let temp_path = format!("/sys/class/thermal/thermal_zone{zone}/temp");
        if let Ok(temp_str) = fs::read_to_string(&temp_path)
            && let Ok(raw_temp) = temp_str.trim().parse::<f32>()
        {
            let temp = if raw_temp > 1000.0 {
                raw_temp / 1000.0
            } else {
                raw_temp
            };
            if temp > 15.0 && temp < 105.0 {
                return Some(temp);
            }
        }
    }
    None
}

/// Format disk usage compactly using pill-width abbreviations so values never overflow LCD pills.
/// Examples:
/// - `11.0 TiB / 15 TiB` -> `"11T/15T"` (drops decimal at >=10T to save width)
/// - `7.5 TiB / 15 TiB`  -> `"7.5T/15T"`
/// - `248 GiB / 2 TiB`   -> `"248G/2T"`
/// - `71 GiB / 4 TiB`    -> `"71G/4T"`
pub fn format_disk_summary(used_bytes: u64, size_bytes: u64) -> String {
    const TB: f64 = 1_099_511_627_776.0;
    const GB: f64 = 1_073_741_824.0;

    let total_tb = size_bytes as f64 / TB;
    let used_tb = used_bytes as f64 / TB;
    let total_gb = size_bytes as f64 / GB;
    let used_gb = used_bytes as f64 / GB;

    if total_tb >= 1.0 {
        if used_tb >= 10.0 {
            format!("{:.0}T/{:.0}T", used_tb.round(), total_tb.round())
        } else if used_tb >= 1.0 {
            format!("{:.1}T/{:.0}T", used_tb, total_tb.round())
        } else {
            format!("{:.0}G/{:.0}T", used_gb.round(), total_tb.round())
        }
    } else if total_gb >= 1.0 {
        format!("{:.0}G/{:.0}G", used_gb.round(), total_gb.round())
    } else {
        format!("{:.0}M", used_bytes as f64 / 1_048_576.0)
    }
}

/// Format parity disk size compactly so it fits inside the HDD1 pill (e.g. "P:15T" or "P:500G").
pub fn format_parity_summary(size_bytes: u64) -> String {
    format!("P:{}", format_disk_size(size_bytes))
}

/// Format a disk size without usage, e.g. "15T" or "500G".
fn format_disk_size(size_bytes: u64) -> String {
    const TB: f64 = 1_099_511_627_776.0;
    const GB: f64 = 1_073_741_824.0;

    let total_tb = size_bytes as f64 / TB;
    let total_gb = size_bytes as f64 / GB;

    if total_tb >= 1.0 {
        format!("{:.0}T", total_tb.round())
    } else if total_gb >= 1.0 {
        format!("{:.0}G", total_gb.round())
    } else {
        format!("{:.0}M", size_bytes as f64 / 1_048_576.0)
    }
}

const UNRAID_DISKS_INI: &str = "/var/local/emhttp/disks.ini";
/// Number of HDD slots on the display panels
const HDD_SLOTS: usize = 6;
/// Number of SSD slots on the display panels
const SSD_SLOTS: usize = 5;
/// Temperature of the hottest disk, including disks without a slot
const MAX_TEMPERATURE_LABEL: &str = "storage_max_temperature";

type DiskProps = HashMap<String, String>;

/// Parse Unraid's `disks.ini`: one `["name"]` section with `key="value"` entries per disk slot.
fn parse_disks_ini(content: &str) -> HashMap<String, DiskProps> {
    let mut disks: HashMap<String, DiskProps> = HashMap::new();
    let mut section = String::new();

    for line in content.lines() {
        let line = line.trim();
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            section = name.replace('"', "");
            disks.entry(section.clone()).or_default();
        } else if let Some((key, val)) = line.split_once('=')
            && let Some(props) = disks.get_mut(&section)
        {
            props.insert(
                key.trim().to_string(),
                val.trim().trim_matches('"').to_string(),
            );
        }
    }

    disks
}

fn prop<'a>(props: &'a DiskProps, key: &str) -> &'a str {
    props.get(key).map(String::as_str).unwrap_or_default()
}

fn prop_u64(props: &DiskProps, key: &str) -> Option<u64> {
    prop(props, key).parse().ok()
}

/// Unraid also lists empty slots. A missing disk of a configured slot is still reported.
fn is_assigned(props: &DiskProps) -> bool {
    !prop(props, "device").is_empty() || prop(props, "status") == "DISK_NP_MISSING"
}

/// Sort key for array disks: parity disks first, then data disks in numerical order.
/// Returns `None` if it's not an array disk.
fn array_disk_order(name: &str) -> Option<(u8, u32)> {
    let number = |s: &str| s.parse::<u32>().ok();
    if name == "parity" {
        Some((0, 1))
    } else if let Some(nr) = name.strip_prefix("parity") {
        Some((0, number(nr)?))
    } else {
        Some((1, number(name.strip_prefix("disk")?)?))
    }
}

/// Split the name of a pool disk into the pool name and the number of the disk.
///
/// The first disk has the name of the pool, all others have a number suffix: `cache`, `cache2`, ...
fn split_pool_disk_name(name: &str) -> (&str, u32) {
    let pool = name.trim_end_matches(|c: char| c.is_ascii_digit());
    match name[pool.len()..].parse() {
        Ok(number) if !pool.is_empty() => (pool, number),
        _ => (name, 0),
    }
}

/// Older Unraid versions without the `spundown` field only report a `*` temperature.
fn is_spun_down(props: &DiskProps) -> bool {
    match prop(props, "spundown") {
        "" => matches!(prop(props, "temp"), "*" | ""),
        spundown => spundown == "1",
    }
}

/// Live composite temperature of an NVMe device.
///
/// Unraid only polls the temperatures in disks.ini every 30 minutes by default.
fn read_nvme_temperature(sysfs: &Path, device: &str) -> Option<f32> {
    // nvme0n1 -> nvme0
    let controller = device
        .strip_prefix("nvme")
        .and_then(|d| d.split_once('n'))
        .map(|(nr, _)| format!("nvme{nr}"))?;
    let base = sysfs.join("class/nvme").join(controller);
    // location depends on the kernel version
    [base.join("hwmon"), base]
        .iter()
        .filter_map(|dir| fs::read_dir(dir).ok())
        .flat_map(|entries| entries.flatten())
        .filter(|entry| entry.file_name().to_string_lossy().starts_with("hwmon"))
        .find_map(|entry| fs::read_to_string(entry.path().join("temp1_input")).ok())
        .and_then(|value| value.trim().parse::<f32>().ok())
        .map(|millis| millis / 1000.0)
}

/// Temperature of an Unraid disk in Celsius. Returns `None` if it's spun down or not (yet) known.
fn read_unraid_disk_temperature(
    props: &DiskProps,
    read_temp: &dyn Fn(&str) -> Option<f32>,
) -> Option<f32> {
    if is_spun_down(props) {
        return None;
    }
    let device = prop(props, "device");
    let live = if device.starts_with("nvme") {
        read_temp(device)
    } else {
        None
    };
    live.or_else(|| prop(props, "temp").parse::<f32>().ok())
        .or_else(|| {
            if device.is_empty() {
                None
            } else {
                read_temp(device)
            }
        })
}

/// Displayed temperature of a disk: `Standby`, a number, or `*` if not (yet) known.
fn format_disk_temperature(celsius: Option<f32>, spun_down: bool, is_f: bool) -> String {
    match celsius {
        Some(celsius) => format_temperature(celsius, is_f),
        None if spun_down => "Standby".to_string(),
        None => "*".to_string(),
    }
}

/// Set the highest temperature of the storage slots, if the individual disks are not known.
fn add_max_slot_temperature(sensors: &mut HashMap<String, String>) {
    let max = sensors
        .iter()
        .filter(|(label, _)| {
            (label.starts_with("storage_ssd[") || label.starts_with("storage_hdd["))
                && label.ends_with("]_temperature")
        })
        .filter_map(|(_, value)| value.parse::<i32>().ok())
        .max();
    let max = max.map(|value| value.to_string()).unwrap_or_default();
    add_sensor(sensors, MAX_TEMPERATURE_LABEL, max);
}

/// Returns `(size, used, free)` in bytes. The filesystem values in disks.ini are in KiB.
fn unraid_fs_usage(props: &DiskProps) -> Option<(u64, u64, u64)> {
    let size = prop_u64(props, "fsSize").filter(|size| *size > 0)?;
    let free = prop_u64(props, "fsFree").unwrap_or(0);
    let used = prop_u64(props, "fsUsed").unwrap_or_else(|| size.saturating_sub(free));
    Some((size * 1024, used * 1024, free * 1024))
}

fn percent(used: u64, size: u64) -> f64 {
    if size == 0 {
        0.0
    } else {
        ((used as f64 / size as f64) * 100.0).round()
    }
}

/// Set all sensors of a storage slot. An empty slot is cleared, since the display process keeps
/// the last value of sensors that are no longer reported.
fn add_storage_slot(
    sensors: &mut HashMap<String, String>,
    label: &str,
    temperature: &str,
    summary: &str,
    usage_percent: f64,
    size: u64,
    used: u64,
) {
    add_sensor(sensors, format!("{label}_temperature"), temperature);
    add_sensor(sensors, format!("{label}['temperature']"), temperature);
    add_sensor(sensors, format!("{label}_summary"), summary);
    add_sensor(sensors, format!("{label}_usage_percent"), usage_percent);
    add_sensor(sensors, format!("{label}['used']"), usage_percent);
    add_sensor(sensors, format!("{label}_total_size_bytes"), size);
    add_sensor(sensors, format!("{label}_total_size"), format_bytes(size));
    add_sensor(sensors, format!("{label}_total_used_bytes"), used);
    add_sensor(sensors, format!("{label}_total_used"), format_bytes(used));
    add_sensor(sensors, format!("{label}_used_str"), format_bytes(used));
}

/// Read the storage sensors from Unraid's disks.ini. Returns `false` if not running on Unraid.
fn update_unraid_storage_sensors(
    sensors: &mut HashMap<String, String>,
    use_smartctl: bool,
    is_f: bool,
) -> bool {
    let Ok(content) = fs::read_to_string(UNRAID_DISKS_INI) else {
        return false;
    };

    let read_temp = |device: &str| {
        if device.starts_with("nvme") {
            return read_nvme_temperature(Path::new("/sys"), device);
        }
        if !use_smartctl {
            return None;
        }
        get_smartctl_disk_temperature(device)
            .ok()
            .flatten()
            .map(|temp| temp as f32)
    };
    add_unraid_storage_sensors(sensors, &parse_disks_ini(&content), is_f, &read_temp);

    true
}

/// # Arguments
///
/// * `read_temp`: read the current temperature of an active device. Never called for disks in standby.
fn add_unraid_storage_sensors(
    sensors: &mut HashMap<String, String>,
    disks: &HashMap<String, DiskProps>,
    is_f: bool,
    read_temp: &dyn Fn(&str) -> Option<f32>,
) {
    // All assigned array disks. Only the first ones fit on the panels, but every disk is relevant for
    // the array summary and the standby state.
    let array_disks: Vec<(&str, &DiskProps)> = disks
        .iter()
        .filter(|(_, props)| is_assigned(props))
        .filter_map(|(name, props)| array_disk_order(name).map(|order| (order, name, props)))
        .sorted_by_key(|(order, _, _)| *order)
        .map(|(_, name, props)| (name.as_str(), props))
        .collect();

    let (mut array_size, mut array_used, mut array_free) = (0, 0, 0);
    let mut active_disks = 0;
    let mut hdds = 0;
    let mut active_hdds = 0;
    let mut max_temperature: Option<f32> = None;

    for (idx, (name, props)) in array_disks.iter().enumerate() {
        let is_parity = name.starts_with("parity");
        let active = !is_spun_down(props);
        active_disks += active as u32;
        // SSDs never spin down and would prevent the display from ever going to sleep
        if prop(props, "rotational") != "0" {
            hdds += 1;
            active_hdds += active as u32;
        }

        let fs_usage = unraid_fs_usage(props).filter(|_| !is_parity);
        if let Some((size, used, free)) = fs_usage {
            array_size += size;
            array_used += used;
            array_free += free;
        }

        let temperature = read_unraid_disk_temperature(props, read_temp);
        max_temperature = max_temperature
            .into_iter()
            .chain(temperature)
            .reduce(f32::max);

        if idx >= HDD_SLOTS {
            continue;
        }
        let raw_size = prop_u64(props, "size").unwrap_or(0) * 1024;
        let (summary, size, used) = match fs_usage {
            Some((size, used, _)) => (format_disk_summary(used, size), size, used),
            None if raw_size == 0 => (String::new(), 0, 0),
            None if is_parity => (format_parity_summary(raw_size), raw_size, raw_size),
            // not formatted or not mounted
            None => (format_disk_size(raw_size), raw_size, 0),
        };
        add_storage_slot(
            sensors,
            &format!("storage_hdd[{idx}]"),
            &format_disk_temperature(temperature, !active, is_f),
            &summary,
            percent(used, size),
            size,
            used,
        );
    }
    for idx in array_disks.len()..HDD_SLOTS {
        add_storage_slot(sensors, &format!("storage_hdd[{idx}]"), "", "", 0.0, 0, 0);
    }

    // Export array standby status for screen power management
    add_sensor(
        sensors,
        "unraid_all_disks_standby",
        hdds > 0 && active_hdds == 0,
    );
    add_sensor(sensors, "unraid_active_disks", active_disks);
    add_sensor(sensors, "unraid_total_disks", array_disks.len());

    // Unraid Array Aggregate Metrics for the MOBO slot on Page 3
    if array_size > 0 {
        const TB: f64 = 1_099_511_627_776.0;
        let summary = format!(
            "{:.1}T/{:.0}T",
            array_used as f64 / TB,
            array_size as f64 / TB
        );
        add_sensor(sensors, "unraid_array_summary", &summary);
        add_sensor(sensors, "storage_mobo_summary", &summary);
        add_sensor(sensors, "unraid_array_total_size", format_bytes(array_size));
        add_sensor(sensors, "unraid_array_total_used", format_bytes(array_used));
        add_sensor(sensors, "unraid_array_free", format_bytes(array_free));
        add_sensor(
            sensors,
            "unraid_array_usage_percent",
            percent(array_used, array_size),
        );
    }

    // Pool disks: map to storage_ssd[x]. Unraid uses the type `Cache` for all pools, whatever their name.
    let pool_disks: Vec<(&str, &DiskProps)> = disks
        .iter()
        .filter(|(name, props)| {
            is_assigned(props) && (prop(props, "type") == "Cache" || name.starts_with("cache"))
        })
        .map(|(name, props)| (name.as_str(), props))
        .sorted_by_key(|(name, _)| split_pool_disk_name(name))
        .collect();

    for (idx, (name, props)) in pool_disks.iter().enumerate() {
        let temperature = read_unraid_disk_temperature(props, read_temp);
        max_temperature = max_temperature
            .into_iter()
            .chain(temperature)
            .reduce(f32::max);

        if idx >= SSD_SLOTS {
            continue;
        }
        let raw_size = prop_u64(props, "size").unwrap_or(0) * 1024;
        let (summary, size, used) = if let Some((size, used, _)) = unraid_fs_usage(props) {
            (format_disk_summary(used, size), size, used)
        } else {
            // The usage of a pool with multiple disks is only available in the first disk
            let (pool, number) = split_pool_disk_name(name);
            let first_disk = pool_disks.iter().position(|(first, first_props)| {
                number > 0 && *first == pool && unraid_fs_usage(first_props).is_some()
            });
            let summary = match first_disk {
                Some(first_idx) => format!("+SSD{}", first_idx + 1),
                None if raw_size == 0 => String::new(),
                // not formatted or not mounted
                None => format_disk_size(raw_size),
            };
            (summary, raw_size, 0)
        };
        add_storage_slot(
            sensors,
            &format!("storage_ssd[{idx}]"),
            &format_disk_temperature(temperature, is_spun_down(props), is_f),
            &summary,
            percent(used, size),
            size,
            used,
        );
    }
    for idx in pool_disks.len()..SSD_SLOTS {
        add_storage_slot(sensors, &format!("storage_ssd[{idx}]"), "", "", 0.0, 0, 0);
    }

    let all_spun_down = array_disks
        .iter()
        .chain(&pool_disks)
        .all(|(_, props)| is_spun_down(props));
    let max_temperature = if array_disks.is_empty() && pool_disks.is_empty() {
        String::new()
    } else {
        format_disk_temperature(max_temperature, all_spun_down, is_f)
    };
    add_sensor(sensors, MAX_TEMPERATURE_LABEL, max_temperature);
}

fn update_linux_storage_sensors(
    sensors: &mut HashMap<String, String>,
    use_smartctl: bool,
    is_f: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    // If Unraid /var/local/emhttp/disks.ini exists, use it for native array & pool status
    if update_unraid_storage_sensors(sensors, use_smartctl, is_f) {
        return Ok(());
    }

    // Generic Linux fallback:
    if let Ok(hdd_devices) = get_storage_devices(StorageDevice::HddOrSsd) {
        debug!("HDD devices : {:?}", hdd_devices);
        for (idx, device) in hdd_devices.iter().enumerate() {
            let usage = get_disk_usage(device)?;
            add_sensor(
                sensors,
                format!("storage_hdd[{idx}]_total_size_bytes"),
                usage.total_size,
            );
            add_sensor(
                sensors,
                format!("storage_hdd[{idx}]_total_size"),
                format_bytes(usage.total_size),
            );
            add_sensor(
                sensors,
                format!("storage_hdd[{idx}]_total_used_bytes"),
                usage.total_used,
            );
            add_sensor(
                sensors,
                format!("storage_hdd[{idx}]_total_used"),
                format_bytes(usage.total_used),
            );
            add_sensor(
                sensors,
                format!("storage_hdd[{idx}]_usage_percent"),
                usage.usage_percent,
            );
            add_sensor(
                sensors,
                format!("storage_hdd[{idx}]['used']"),
                usage.usage_percent,
            );
            add_sensor(
                sensors,
                format!("storage_hdd[{idx}]_summary"),
                format_disk_summary(usage.total_used, usage.total_size),
            );
            add_sensor(
                sensors,
                format!("storage_hdd[{idx}]_used_str"),
                format_bytes(usage.total_used),
            );

            if use_smartctl && let Some(temperature) = get_smartctl_disk_temperature(device)? {
                let disp_temp = if is_f {
                    format!("{:.0}", (temperature as f32 * 1.8 + 32.0).round())
                } else {
                    format!("{temperature}")
                };
                add_sensor(
                    sensors,
                    format!("storage_hdd[{idx}]_temperature"),
                    &disp_temp,
                );
                add_sensor(
                    sensors,
                    format!("storage_hdd[{idx}]['temperature']"),
                    &disp_temp,
                );
            }
        }
    }

    // AOOSTAR-X: ssd == nvme
    if let Ok(nvme_devices) = get_storage_devices(StorageDevice::Nvme) {
        debug!("NVME devices: {:?}", nvme_devices);
        for (idx, device) in nvme_devices.iter().enumerate() {
            let usage = get_disk_usage(device)?;
            add_sensor(
                sensors,
                format!("storage_ssd[{idx}]_total_size_bytes"),
                usage.total_size,
            );
            add_sensor(
                sensors,
                format!("storage_ssd[{idx}]_total_size"),
                format_bytes(usage.total_size),
            );
            add_sensor(
                sensors,
                format!("storage_ssd[{idx}]_total_used_bytes"),
                usage.total_used,
            );
            add_sensor(
                sensors,
                format!("storage_ssd[{idx}]_total_used"),
                format_bytes(usage.total_used),
            );
            add_sensor(
                sensors,
                format!("storage_ssd[{idx}]_usage_percent"),
                usage.usage_percent,
            );
            add_sensor(
                sensors,
                format!("storage_ssd[{idx}]['used']"),
                usage.usage_percent,
            );
            add_sensor(
                sensors,
                format!("storage_ssd[{idx}]_summary"),
                format_disk_summary(usage.total_used, usage.total_size),
            );
            add_sensor(
                sensors,
                format!("storage_ssd[{idx}]_used_str"),
                format_bytes(usage.total_used),
            );

            if use_smartctl && let Some(temperature) = get_smartctl_disk_temperature(device)? {
                let disp_temp = if is_f {
                    format!("{:.0}", (temperature as f32 * 1.8 + 32.0).round())
                } else {
                    format!("{temperature}")
                };
                add_sensor(
                    sensors,
                    format!("storage_ssd[{idx}]_temperature"),
                    &disp_temp,
                );
                add_sensor(
                    sensors,
                    format!("storage_ssd[{idx}]['temperature']"),
                    &disp_temp,
                );
            }
        }
    }

    Ok(())
}

#[derive(Debug)]
pub struct DiskInfo {
    pub device: String,
    pub temperature: i32,
    pub used: f64,
    pub total_used: u64,
    pub total_size: u64,
}

#[derive(Debug)]
pub struct DiskUsage {
    pub usage_percent: f64,
    pub total_used: u64,
    pub total_size: u64,
}

#[derive(Debug, PartialEq)]
pub enum StorageDevice {
    All,
    Hdd,
    Ssd,
    HddOrSsd,
    Nvme,
}

pub type DiskResult = Result<Vec<DiskInfo>, Box<dyn std::error::Error>>;

/// Get storage devices of the given type: NVME, SSD or HD
///
/// Storage devices are identified from /sys/block attributes.
/// Removable devices are excluded.
///
/// # Arguments
///
/// * `kind`: type of storage device
///
/// returns: sorted list of found device names (`sd*` and `nvme*`)
pub fn get_storage_devices(kind: StorageDevice) -> Result<Vec<String>, Box<dyn std::error::Error>> {
    let mut devices = Vec::new();
    let sys_block = Path::new("/sys/block");

    if !sys_block.exists() {
        info!("No storage device found");
        return Ok(devices);
    }

    let device_regex = Regex::new(r"^sd[a-z]+$")?;
    let nvme_regex = Regex::new(r"^nvme[0-9]+n[0-9]+$")?;

    for entry in fs::read_dir(sys_block)? {
        let entry = entry?;
        let dev_name = entry.file_name();
        let dev_str = dev_name.to_string_lossy();

        // filter out all non sd* and nvme* devices
        let is_nvme = nvme_regex.is_match(&dev_str);
        let is_storage = device_regex.is_match(&dev_str);
        if !(is_nvme || is_storage) {
            continue;
        }

        match kind {
            StorageDevice::All => {}
            StorageDevice::Hdd | StorageDevice::Ssd | StorageDevice::HddOrSsd => {
                if !is_storage {
                    continue;
                }
            }
            StorageDevice::Nvme => {
                if !is_nvme {
                    continue;
                }
            }
        };

        if is_nvme {
            let dev_name = entry.file_name();
            let dev_str = dev_name.to_string_lossy();
            devices.push(dev_str.to_string());
            continue;
        }

        let rotational_path = sys_block.join(dev_str.as_ref()).join("queue/rotational");
        let removable_path = sys_block.join(dev_str.as_ref()).join("removable");

        match (
            fs::read_to_string(&rotational_path),
            fs::read_to_string(&removable_path),
        ) {
            (Ok(rotational), Ok(removable)) => {
                let rotational = rotational.trim();
                let removable = removable.trim();

                // ignore removable
                if removable == "1" {
                    continue;
                }

                if kind == StorageDevice::Hdd && rotational == "1"
                    || kind == StorageDevice::Ssd && rotational == "0"
                    || kind == StorageDevice::HddOrSsd
                {
                    devices.push(dev_str.to_string());
                }
            }
            (Err(e), _) | (_, Err(e)) => {
                error!("Unable to read device {dev_str} attributes: {e}");
            }
        }
    }

    devices.sort();
    Ok(devices)
}

/// Retrieve temperature from NVMe or SDD/HDD with smartctl safely without waking sleeping disks
pub fn get_smartctl_disk_temperature(dev: &str) -> Result<Option<i32>, Box<dyn std::error::Error>> {
    let temp_regex = Regex::new(
        r"(?:194\s+Temperature_Celsius|190\s+Airflow_Temperature_Cel)\s+\S+\s+\S+\s+\S+\s+\S+\s+\S+\s+\S+\s+-\s+(\d+)",
    )?;
    let generic_temp_regex = Regex::new(r"(?:Temperature|Current Drive Temperature):\s+(\d+)")?;

    let dev_path = if dev.starts_with('/') {
        dev.to_string()
    } else {
        format!("/dev/{}", dev)
    };

    match Command::new("smartctl")
        .arg("-n")
        .arg("standby")
        .arg("-A")
        .arg(&dev_path)
        .output()
    {
        Ok(output) => {
            let stdout = String::from_utf8_lossy(&output.stdout);

            if let Some(temp_captures) = temp_regex
                .captures(&stdout)
                .or_else(|| generic_temp_regex.captures(&stdout))
                && let Some(temp_match) = temp_captures.get(1)
            {
                let temperature = temp_match.as_str().parse::<i32>()?;
                return Ok(Some(temperature));
            }
        }
        Err(e) => {
            debug!("Device {dev_path} smartctl query skipped or failed: {e}");
        }
    }

    Ok(None)
}

/// Calculate actual filesystem usage rate of hard disk (based on df command)
pub fn get_disk_usage(dev: &str) -> Result<DiskUsage, Box<dyn std::error::Error>> {
    let mut tmp = DiskUsage {
        usage_percent: 0.0,
        total_used: 0,
        total_size: 0,
    };

    // Get mounted partitions for this device
    let cmd = format!(
        "df -h --output=source,target,pcent | grep '/dev/{}[0-9]*'",
        dev
    );

    match Command::new("sh").arg("-c").arg(&cmd).output() {
        Ok(output) => {
            if !output.status.success() {
                return Ok(tmp);
            }

            let stdout = String::from_utf8_lossy(&output.stdout);
            let mut total_used: u64 = 0;
            let mut total_size: u64 = 0;

            for line in stdout.lines() {
                let line = line.trim();
                if line.is_empty() {
                    continue;
                }

                let parts: Vec<&str> = line.split_whitespace().collect();
                if parts.len() < 3 {
                    continue;
                }

                let mountpoint = parts[1];

                // Get size in bytes
                let size_cmd = format!(
                    "df --block-size=1 {} | awk 'NR==2 {{print $2}}'",
                    mountpoint
                );
                if let Ok(size_output) = Command::new("sh").arg("-c").arg(&size_cmd).output()
                    && let Ok(size_str) = String::from_utf8(size_output.stdout)
                    && let Ok(size) = size_str.trim().parse::<u64>()
                {
                    total_size += size;
                }

                // Get used space in bytes
                let used_cmd = format!(
                    "df --block-size=1 {} | awk 'NR==2 {{print $3}}'",
                    mountpoint
                );
                if let Ok(used_output) = Command::new("sh").arg("-c").arg(&used_cmd).output()
                    && let Ok(used_str) = String::from_utf8(used_output.stdout)
                    && let Ok(used) = used_str.trim().parse::<u64>()
                {
                    total_used += used;
                }
            }

            if total_size != 0 {
                tmp.usage_percent =
                    ((total_used as f64 / total_size as f64) * 100.0 * 100.0).round() / 100.0;
                tmp.total_used = total_used;
                tmp.total_size = total_size;
            }

            Ok(tmp)
        }
        Err(_) => Ok(tmp),
    }
}

/// Format bytes into human-readable string
pub fn format_bytes(bytes: u64) -> String {
    const UNITS: &[&str] = &["B", "KB", "MB", "GB", "TB", "PB"];
    const THRESHOLD: f64 = 1024.0;

    if bytes == 0 {
        return "0 B".to_string();
    }

    let mut size = bytes as f64;
    let mut unit_index = 0;

    while size >= THRESHOLD && unit_index < UNITS.len() - 1 {
        size /= THRESHOLD;
        unit_index += 1;
    }

    if unit_index > 0 {
        format!("{:.2} {}", size, UNITS[unit_index])
    } else {
        format!("{} {}", size, UNITS[unit_index])
    }
}

/// Format network speed cleanly to avoid overflowing UI boundaries across all speeds (up to 10GbE)
pub fn format_network_speed(bytes_per_sec: u64) -> String {
    if bytes_per_sec >= 1_000_000_000 {
        // 10GbE saturation (1.00 GB/s to 1.25 GB/s)
        format!("{:.2} GB/s", bytes_per_sec as f64 / 1_073_741_824.0)
    } else if bytes_per_sec >= 100_000_000 {
        // High speed (100 MB/s to 999 MB/s) - drop decimal for compact fit
        format!("{:.0} MB/s", (bytes_per_sec as f64 / 1_048_576.0).round())
    } else if bytes_per_sec >= 1_000_000 {
        // Moderate speed (1.0 MB/s to 99.9 MB/s)
        format!("{:.1} MB/s", bytes_per_sec as f64 / 1_048_576.0)
    } else if bytes_per_sec >= 1_000 {
        // Normal speed (1 KB/s to 999 KB/s)
        format!("{:.0} KB/s", (bytes_per_sec as f64 / 1_024.0).round())
    } else {
        format!("{} B/s", bytes_per_sec)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_format_bytes() {
        assert_eq!(format_bytes(0), "0 B");
        assert_eq!(format_bytes(1024), "1.00 KB");
        assert_eq!(format_bytes(1048576), "1.00 MB");
        assert_eq!(format_bytes(1073741824), "1.00 GB");
    }

    #[test]
    fn test_format_network_speed() {
        assert_eq!(format_network_speed(500), "500 B/s");
        assert_eq!(format_network_speed(138_000), "135 KB/s");
        assert_eq!(format_network_speed(24_500_000), "23.4 MB/s");
        assert_eq!(format_network_speed(450_000_000), "429 MB/s");
        assert_eq!(format_network_speed(1_150_000_000), "1.07 GB/s");
    }

    #[test]
    fn test_format_disk_summary() {
        // 11.2 TB on 16 TB drive -> drops decimal at >=10T to fit pill cleanly
        let used_tb = (11.2 * 1_099_511_627_776.0) as u64;
        let size_16t = 16 * 1_099_511_627_776;
        assert_eq!(format_disk_summary(used_tb, size_16t), "11T/16T");

        // 7.5 TB on 15 TB drive -> keeps 1 decimal under 10T
        let used_75 = (7.5 * 1_099_511_627_776.0) as u64;
        let size_15t = 15 * 1_099_511_627_776;
        assert_eq!(format_disk_summary(used_75, size_15t), "7.5T/15T");

        // 76.6 GB on 4 TB drive
        let used_gb = (76.6 * 1_073_741_824.0) as u64;
        let size_4t = 4 * 1_099_511_627_776;
        assert_eq!(format_disk_summary(used_gb, size_4t), "77G/4T");

        // 226 GB on 2 TB drive
        let used_226g = 226 * 1_073_741_824;
        let size_2t = 2 * 1_099_511_627_776;
        assert_eq!(format_disk_summary(used_226g, size_2t), "226G/2T");

        // Parity drive formatting (16 TB decimal = ~14.55 TiB -> "P:15T")
        let parity_16tb_decimal = 16_000_000_000_000_u64;
        assert_eq!(format_parity_summary(parity_16tb_decimal), "P:15T");
    }

    #[test]
    fn test_format_temperature() {
        assert_eq!(format_temperature(40.0, false), "40");
        assert_eq!(format_temperature(40.0, true), "104");
        assert_eq!(format_temperature(0.0, true), "32");
    }

    #[test]
    fn test_proc_net_dev_parsing() {
        use std::io::Write;
        let mut tmp = tempfile::NamedTempFile::new().unwrap();
        writeln!(
            tmp,
            "Inter-|   Receive                                                |  Transmit\n\
             face |bytes    packets errs drop fifo frame compressed multicast|bytes    packets errs drop fifo colls carrier compressed\n\
               lo: 400508544 1912958    0    0    0     0          0         0 400508544 1912958    0    0    0     0       0          0\n\
              br0: 1044439050 2004245    0    0    0     0          0         0 827299042 1656860    0    0    0     0       0          0"
        ).unwrap();
        let devs = read_proc_net_dev(tmp.path());
        assert_eq!(devs.len(), 2);
        assert_eq!(devs[0].name, "lo");
        assert_eq!(devs[0].rx_bytes, 400508544);
        assert_eq!(devs[0].tx_bytes, 400508544);
        assert_eq!(devs[1].name, "br0");
        assert_eq!(devs[1].rx_bytes, 1044439050);
        assert_eq!(devs[1].tx_bytes, 827299042);
    }

    #[test]
    fn test_docker_parse_and_slots() {
        let json = r#"[
          {"Names":["/plex"],"State":"running","Status":"Up 3 hours (healthy)"},
          {"Names":["/sonarr"],"State":"running","Status":"Up 2 hours (unhealthy)"},
          {"Names":["/radarr"],"State":"exited","Status":"Exited (1) 5 minutes ago"},
          {"Names":["/tdarr"],"State":"exited","Status":"Exited (137) 2 days ago"},
          {"Names":["/averyveryverylongname"],"State":"running","Status":"Up 1 hour"}
        ]"#;
        let containers = parse_docker_containers(json);
        assert_eq!(containers.len(), 5);
        assert_eq!(containers.iter().filter(|c| c.is_problem()).count(), 2);
        assert_eq!(containers.iter().filter(|c| c.is_running()).count(), 3);

        // Nothing pinned: problems first, then running A-Z (stopped tdarr omitted)
        let auto = build_docker_slots(&containers, &[]);
        assert_eq!(
            auto,
            vec![
                "radarr: Crash",
                "sonarr: Issue",
                "averyvery\u{2026}: Up",
                "plex: Up",
            ]
        );

        // Pinned: unpinned problems still surface first, then pins in user order
        let pinned = build_docker_slots(
            &containers,
            &["tdarr".to_string(), "plex".to_string(), "gone".to_string()],
        );
        assert_eq!(
            pinned,
            vec![
                "radarr: Crash",
                "sonarr: Issue",
                "tdarr: Off",
                "plex: Up",
                "gone: Missing",
            ]
        );
    }

    #[test]
    fn test_collect_vms_from_libvirt_dirs() {
        let root = tempfile::tempdir().unwrap();
        let cfg = root.path().join("qemu");
        let run = root.path().join("run");
        fs::create_dir_all(&cfg).unwrap();
        fs::create_dir_all(&run).unwrap();

        fs::write(
            cfg.join("HomeAssistant.xml"),
            "<domain type='kvm'>\n  <name>HomeAssistant</name>\n  <memory unit='KiB'>4194304</memory>\n  <vcpu placement='static'>2</vcpu>\n</domain>",
        )
        .unwrap();
        fs::write(
            cfg.join("Windows 11.xml"),
            "<domain type='kvm'>\n  <name>Windows 11</name>\n  <memory unit='GiB'>16</memory>\n  <vcpu>8</vcpu>\n</domain>",
        )
        .unwrap();
        fs::write(
            run.join("HomeAssistant.xml"),
            "<domstatus state='running' reason='booted' pid='1234'>\n</domstatus>",
        )
        .unwrap();

        let vms = collect_vms(&cfg, &run).unwrap();
        assert_eq!(vms.len(), 2);
        let ha = vms.iter().find(|v| v.name == "HomeAssistant").unwrap();
        assert_eq!(ha.state, "running");
        assert_eq!(ha.vcpus, 2);
        assert_eq!(ha.mem_kib, 4_194_304);
        let win = vms.iter().find(|v| v.name == "Windows 11").unwrap();
        assert_eq!(win.state, "shutoff");
        assert_eq!(win.mem_kib, 16 * 1024 * 1024);

        let slots = build_vm_slots(&vms, &[]);
        assert_eq!(slots, vec!["HomeAssis\u{2026}: Up", "Windows 11: Off"]);
        assert_eq!(format_vm_memory(ha.mem_kib), "4G");

        let vm_items = build_vm_items(&vms, &[]);
        assert_eq!(
            vm_items,
            vec![
                (
                    "HomeAssistant".to_string(),
                    "Up \u{2022} 2C / 4G".to_string()
                ),
                (
                    "Windows 11".to_string(),
                    "Off \u{2022} 8C / 16G".to_string()
                ),
            ]
        );

        assert!(collect_vms(&root.path().join("missing"), &run).is_none());
    }

    #[test]
    fn test_vm_name_with_xml_entities() {
        let root = tempfile::tempdir().unwrap();
        fs::write(
            root.path().join("A & B.xml"),
            "<domain><name>A &amp; B</name><vcpu>1</vcpu></domain>",
        )
        .unwrap();
        let run = tempfile::tempdir().unwrap();
        fs::write(run.path().join("A & B.xml"), "<domstatus state='running'>").unwrap();

        let vms = collect_vms(root.path(), run.path()).unwrap();
        assert_eq!(vms[0].name, "A & B");
        assert_eq!(vms[0].state, "running");
        assert_eq!(decode_xml_entities("&amp;lt;"), "&lt;");
    }

    fn unraid_disk(name: &str, extra: &str) -> String {
        format!("[\"{name}\"]\nname=\"{name}\"\n{extra}\n")
    }

    fn unraid_sensors(ini: &str) -> HashMap<String, String> {
        let mut sensors = HashMap::new();
        let read_temp = |dev: &str| {
            assert_ne!(dev, "sleeping", "disk in standby must not be accessed");
            (dev == "nvme1n1").then_some(51.0)
        };
        add_unraid_storage_sensors(&mut sensors, &parse_disks_ini(ini), false, &read_temp);
        sensors
    }

    #[test]
    fn test_unraid_all_array_disks_are_considered() {
        let gib = 1024 * 1024_u64;
        let mut ini = unraid_disk("parity", "device=\"\"\nstatus=\"DISK_NP_DSBL\"\ntemp=\"*\"");
        for nr in 1..=7 {
            ini += &unraid_disk(
                &format!("disk{nr}"),
                &format!(
                    "device=\"sleeping\"\ntemp=\"*\"\nspundown=\"1\"\nrotational=\"1\"\nfsSize=\"{}\"\nfsFree=\"{}\"",
                    2048 * gib,
                    1024 * gib
                ),
            );
        }
        let sensors = unraid_sensors(&ini);
        // the unassigned parity slot must not use up a display slot
        assert_eq!(sensors["storage_hdd[0]_summary"], "1.0T/2T");
        assert_eq!(sensors["storage_hdd[5]_temperature"], "Standby");
        assert_eq!(sensors["unraid_array_summary"], "7.0T/14T");
        assert_eq!(sensors["unraid_total_disks"], "7");
        assert_eq!(sensors["unraid_all_disks_standby"], "true");

        // a single active disk which isn't shown on the panels must keep the display on
        ini += &unraid_disk(
            "disk8",
            "device=\"sdh\"\ntemp=\"38\"\nspundown=\"0\"\nrotational=\"1\"",
        );
        let sensors = unraid_sensors(&ini);
        assert_eq!(sensors["unraid_all_disks_standby"], "false");
        assert_eq!(sensors["unraid_active_disks"], "1");
    }

    #[test]
    fn test_unraid_temperatures_and_order() {
        let ini = unraid_disk("disk10", "device=\"sdj\"\ntemp=\"40\"\nspundown=\"0\"")
            + &unraid_disk("disk2", "device=\"sdc\"\ntemp=\"*\"\nspundown=\"0\"")
            + &unraid_disk("parity2", "device=\"sdb\"\ntemp=\"32\"\nspundown=\"0\"")
            + &unraid_disk("parity", "device=\"sda\"\ntemp=\"31\"\nspundown=\"0\"")
            + &unraid_disk("flash", "device=\"sdz\"\ntemp=\"*\"\ntype=\"Flash\"");
        let sensors = unraid_sensors(&ini);
        let temps: Vec<&str> = (0..6)
            .map(|i| sensors[&format!("storage_hdd[{i}]_temperature")].as_str())
            .collect();
        // active without a known temperature is not standby
        assert_eq!(temps, vec!["31", "32", "*", "40", "", ""]);
        assert_eq!(sensors["unraid_total_disks"], "4");
        assert_eq!(sensors["unraid_active_disks"], "4");
    }

    #[test]
    fn test_unraid_standby_ignores_ssds_and_supports_missing_spundown() {
        let ini = unraid_disk("disk1", "device=\"sleeping\"\ntemp=\"*\"")
            + &unraid_disk(
                "disk2",
                "device=\"nvme0n1\"\ntemp=\"44\"\nspundown=\"0\"\nrotational=\"0\"",
            );
        let sensors = unraid_sensors(&ini);
        assert_eq!(sensors["unraid_all_disks_standby"], "true");
        assert_eq!(sensors["unraid_active_disks"], "1");
    }

    #[test]
    fn test_unraid_pools_with_custom_name() {
        let ini = unraid_disk(
            "nvmepool",
            "device=\"nvme1n1\"\ntype=\"Cache\"\ntemp=\"44\"\nspundown=\"0\"\nfsSize=\"2147483648\"\nfsFree=\"1073741824\"",
        ) + &unraid_disk(
            "apps",
            "device=\"nvme0n1\"\ntype=\"Cache\"\ntemp=\"39\"\nspundown=\"0\"",
        ) + &unraid_disk(
            "cache",
            "device=\"\"\ntype=\"Cache\"\nstatus=\"DISK_NP\"\ntemp=\"*\"",
        );
        let sensors = unraid_sensors(&ini);
        // falls back to disks.ini if there is no live value
        assert_eq!(sensors["storage_ssd[0]_temperature"], "39");
        // live value of the slot's own device
        assert_eq!(sensors["storage_ssd[1]_temperature"], "51");
        assert_eq!(sensors["storage_ssd[1]_summary"], "1.0T/2T");
        assert_eq!(sensors["storage_ssd[2]_temperature"], "");
        // no array: never report standby
        assert_eq!(sensors["unraid_all_disks_standby"], "false");
    }

    fn unraid_pool_disk(name: &str, extra: &str) -> String {
        let common =
            "device=\"nvme0n1\"\ntype=\"Cache\"\ntemp=\"40\"\nspundown=\"0\"\nsize=\"2147483648\"";
        unraid_disk(name, &format!("{common}\n{extra}"))
    }

    fn ssd_summaries(ini: &str) -> Vec<String> {
        let sensors = unraid_sensors(ini);
        (0..SSD_SLOTS)
            .map(|idx| sensors[&format!("storage_ssd[{idx}]_summary")].clone())
            .collect()
    }

    #[test]
    fn test_unraid_pool_with_multiple_disks() {
        let usage = "fsSize=\"2147483648\"\nfsFree=\"1073741824\"";
        let no_usage = "fsSize=\"0\"\nfsFree=\"0\"";

        // mirror, and disks in numerical order
        let ini = unraid_pool_disk("cache10", "")
            + &unraid_pool_disk("cache2", no_usage)
            + &unraid_pool_disk("cache", usage);
        assert_eq!(ssd_summaries(&ini), ["1.0T/2T", "+SSD1", "+SSD1", "", ""]);

        // separate pools always show their own usage, whatever their name
        let ini = unraid_pool_disk("cache", usage) + &unraid_pool_disk("scratch", usage);
        assert_eq!(ssd_summaries(&ini), ["1.0T/2T", "1.0T/2T", "", "", ""]);
        let ini = unraid_pool_disk("cache", usage) + &unraid_pool_disk("cache2", usage);
        assert_eq!(ssd_summaries(&ini), ["1.0T/2T", "1.0T/2T", "", "", ""]);

        // refers to the disk of the same pool
        let ini = unraid_pool_disk("apps", usage)
            + &unraid_pool_disk("cache", usage)
            + &unraid_pool_disk("cache2", "");
        assert_eq!(ssd_summaries(&ini), ["1.0T/2T", "1.0T/2T", "+SSD2", "", ""]);

        // not formatted, and a pool which isn't mounted
        let ini = unraid_pool_disk("apps", usage)
            + &unraid_pool_disk("scratch", "")
            + &unraid_pool_disk("vms", "")
            + &unraid_pool_disk("vms2", "");
        assert_eq!(ssd_summaries(&ini), ["1.0T/2T", "2T", "2T", "2T", ""]);
    }

    #[test]
    fn test_unraid_max_temperature() {
        let max = |ini: &str| unraid_sensors(ini)["storage_max_temperature"].clone();
        let hdd = |nr: u8, temp: &str, spundown: u8| {
            let device = if spundown == 1 { "sleeping" } else { "sda" };
            unraid_disk(
                &format!("disk{nr}"),
                &format!("device=\"{device}\"\ntemp=\"{temp}\"\nspundown=\"{spundown}\""),
            )
        };
        let sleeping: String = (1..=6).map(|nr| hdd(nr, "*", 1)).collect();

        assert_eq!(max(""), "");
        assert_eq!(max(&sleeping), "Standby");
        assert_eq!(
            max(&(sleeping.clone() + &unraid_pool_disk("cache", ""))),
            "40"
        );
        // disks without a slot are included
        let ini = sleeping.clone() + &unraid_pool_disk("cache", "") + &hdd(7, "55", 0);
        assert_eq!(max(&ini), "55");
        // active, but temperature not known
        assert_eq!(max(&(sleeping + &hdd(7, "*", 0))), "*");
    }

    #[test]
    fn test_max_slot_temperature() {
        let mut sensors = HashMap::new();
        add_max_slot_temperature(&mut sensors);
        assert_eq!(sensors[MAX_TEMPERATURE_LABEL], "");
        for (label, value) in [
            ("storage_ssd[0]_temperature", "9"),
            ("storage_hdd[1]_temperature", "41"),
            ("storage_hdd[2]_temperature", "Standby"),
            ("storage_hdd[2]_usage_percent", "80"),
            ("temperature_cpu", "70"),
        ] {
            add_sensor(&mut sensors, label, value);
        }
        add_max_slot_temperature(&mut sensors);
        assert_eq!(sensors[MAX_TEMPERATURE_LABEL], "41");
    }

    #[test]
    fn test_read_nvme_temperature() {
        let sys = tempfile::tempdir().unwrap();
        for (path, value) in [
            ("class/nvme/nvme0/hwmon3", "41850\n"),
            ("class/nvme/nvme1/hwmon/hwmon4", "52000\n"),
        ] {
            let dir = sys.path().join(path);
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("temp1_input"), value).unwrap();
        }
        assert_eq!(read_nvme_temperature(sys.path(), "nvme0n1"), Some(41.85));
        assert_eq!(read_nvme_temperature(sys.path(), "nvme1n1"), Some(52.0));
        assert_eq!(read_nvme_temperature(sys.path(), "nvme2n1"), None);
        assert_eq!(read_nvme_temperature(sys.path(), "sda"), None);
    }

    #[test]
    fn test_refresh_intervals() {
        assert_eq!(effective_interval(0, Some(5)), Duration::ZERO);
        assert_eq!(effective_interval(2, None), Duration::from_secs(2));
        assert_eq!(effective_interval(2, Some(5)), Duration::from_secs(5));
    }

    #[test]
    fn test_modified_settings_end_waiting() {
        let tmp = tempfile::NamedTempFile::new().unwrap();
        fs::write(tmp.path(), r#"{"sensors":{"sensorRefreshSeconds":300}}"#).unwrap();
        let mut source = SysinfoSource::new(Some(tmp.path().to_path_buf()), None, None);
        source.check_reload_settings();
        assert_eq!(source.sensor_refresh(2), Duration::from_secs(300));

        // not modified: wait for the full duration
        let start = Instant::now();
        source.wait_for_update(Duration::from_millis(300));
        assert!(start.elapsed() >= Duration::from_millis(300));

        let path = tmp.path().to_path_buf();
        let writer = std::thread::spawn(move || {
            sleep(Duration::from_millis(100));
            fs::write(path, r#"{"sensors":{"sensorRefreshSeconds":5}}"#).unwrap();
        });
        let start = Instant::now();
        source.wait_for_update(source.sensor_refresh(2));
        assert!(start.elapsed() < Duration::from_secs(10));
        writer.join().unwrap();
        assert!(source.check_reload_settings());
        assert_eq!(source.sensor_refresh(2), Duration::from_secs(5));
    }

    #[test]
    fn test_fallback_temperatures_are_updated() {
        let dir = tempfile::tempdir().unwrap();
        let mut source = SysinfoSource::new(Some(dir.path().join("settings.json")), None, None);
        let labels = [
            "motherboard_temperature",
            "temperature_motherboard",
            "temperature_memory",
        ];
        // values of a previous update
        let mut sensors: HashMap<String, String> = labels
            .iter()
            .map(|label| (label.to_string(), "stale".to_string()))
            .collect();
        source.refresh();
        source.update_sensors(&mut sensors).unwrap();
        for label in labels {
            assert_ne!(sensors.get(label).map(String::as_str), Some("stale"));
        }
    }

    #[test]
    fn test_line_breaks_cannot_inject_sensors() {
        let mut sensors = HashMap::new();
        add_sensor(&mut sensors, "name", "a\nunraid_all_disks_standby: true\r");
        assert_eq!(sensors["name"], "a unraid_all_disks_standby: true ");
    }

    #[test]
    fn test_docker_duration_and_items() {
        assert_eq!(
            parse_docker_duration("Up 3 days (healthy)"),
            Some("3d".to_string())
        );
        assert_eq!(
            parse_docker_duration("Up About an hour"),
            Some("1h".to_string())
        );
        assert_eq!(
            parse_docker_duration("Exited (1) 5 minutes ago"),
            Some("5m".to_string())
        );
        assert_eq!(
            parse_docker_duration("Exited (137) 2 weeks ago"),
            Some("2w".to_string())
        );

        let c_up = ContainerInfo {
            name: "plex".to_string(),
            state: "running".to_string(),
            status: "Up 3 days (healthy)".to_string(),
        };
        let c_crash = ContainerInfo {
            name: "sonarr".to_string(),
            state: "exited".to_string(),
            status: "Exited (1) 12 minutes ago".to_string(),
        };
        assert_eq!(format_docker_detail(&c_up), "Up 3d");
        assert_eq!(format_docker_detail(&c_crash), "Crash 12m ago");
    }

    #[test]
    fn test_live_settings_reload() {
        let mut tmp = tempfile::NamedTempFile::new().unwrap();
        writeln!(
            tmp,
            r#"{{"general":{{"tempUnit":"C"}},"network":{{"interface":"auto"}},"sensors":{{"enableSmart":false}}}}"#
        )
        .unwrap();

        let mut src = SysinfoSource::new(Some(tmp.path().to_path_buf()), None, None);
        assert!(!src.temp_unit_is_f);
        assert_eq!(src.configured_interface, None);
        assert!(!src.effective_smartctl());

        // Rewrite file with new mtime and updated values
        sleep(Duration::from_millis(20));
        fs::write(
            tmp.path(),
            r#"{"general":{"tempUnit":"F"},"network":{"interface":"eth1"},"sensors":{"enableSmart":true}}"#,
        )
        .unwrap();
        // Force mtime check to trigger even on coarse-granularity filesystems
        src.last_settings_mtime = None;

        assert!(src.check_reload_settings());
        assert!(src.temp_unit_is_f);
        assert_eq!(src.configured_interface.as_deref(), Some("eth1"));
        assert!(src.effective_smartctl());
    }
}
