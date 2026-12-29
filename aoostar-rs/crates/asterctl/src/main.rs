// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: Copyright (c) 2025 Markus Zehnder
// SPDX-FileCopyrightText: Copyright (c) 2026 cmdwedge (container and WebUI integration)

#![forbid(non_ascii_idents)]
#![deny(unsafe_code)]

use asterctl::cfg::{MonitorConfig, Panel, load_custom_panel};
use asterctl::display::DisplayConnection;
use asterctl::render::PanelRenderer;
use asterctl::sensors::{read_filter_file, read_key_value_file, start_file_slurper};
use asterctl::{cfg, img, web};
use asterctl_lcd::{AooScreen, AooScreenBuilder, DISPLAY_SIZE};

use anyhow::anyhow;
use clap::Parser;
use env_logger::Env;
use log::{debug, error, info, warn};
use regex::Regex;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::thread::sleep;
use std::time::{Duration, Instant};

/// AOOSTAR WTR MAX and GEM12+ PRO screen control.
#[derive(Parser, Debug)]
#[command(version, about, long_about = None)]
struct Args {
    /// Serial device, for example, "/dev/cu.usbserial-AB0KOHLS". Takes priority over --usb option,
    /// which is only used if the serial device cannot be opened.
    #[arg(short, long)]
    device: Option<String>,

    /// USB serial UART "vid:pid" in hex notation (lsusb output). Default: 416:90A1
    #[arg(short, long)]
    usb: Option<String>,

    /// Switch display on and exit. This will show the last displayed image.
    #[arg(long)]
    on: bool,

    /// Switch display off and exit.
    #[arg(long)]
    off: bool,

    /// Image to display, other sizes than 960x376 will be scaled.
    #[arg(short, long)]
    image: Option<String>,

    /// AOOSTAR-X json configuration file to parse.
    ///
    /// The configuration file will be loaded from the `config_dir` directory if no full path is
    /// specified.
    #[arg(short, long)]
    config: Option<PathBuf>,

    /// Include one or more additional custom panels into the base configuration.
    ///
    /// Specify the path to the panel directory containing panel.json and fonts / img subdirectories.
    #[arg(short, long)]
    panels: Option<Vec<PathBuf>>,

    /// Configuration directory containing configuration files and background images
    /// specified in the `config` file.
    #[arg(long, default_value_t = String::from("cfg"))]
    config_dir: String, // default_value_t requires Display trait which PathBuf does not implement

    /// Font directory for fonts specified in the `config` file.
    #[arg(long, default_value_t = String::from("fonts"))]
    font_dir: String,

    /// Single sensor value input file or directory for multiple sensor input files.
    #[arg(long, default_value_t = String::from("cfg/sensors"))]
    sensor_path: String,

    /// Sensor identifier mapping file. Ignored if the file does not exist.
    ///
    /// The configuration file will be loaded from the `config_dir` directory if no full path is
    /// specified.
    #[arg(long, default_value_t = String::from("sensor-mapping.cfg"))]
    sensor_mapping: String,

    /// Switch off display n seconds after loading image or running demo.
    #[arg(short, long)]
    off_after: Option<u32>,

    /// Test mode: only write to the display without checking response.
    #[arg(short, long)]
    write_only: bool,

    /// Test mode: save changed images in ./out folder.
    #[arg(short, long)]
    save: bool,

    /// Simulate serial port for testing and development, `--device` and `--usb` options are ignored.
    #[arg(long)]
    simulate: bool,

    /// Settings file for power management and daemon parameters (e.g. /config/settings.json).
    #[arg(long)]
    settings: Option<PathBuf>,
}

/// Options for opening the display
struct DisplayOptions {
    device: Option<String>,
    usb: Option<String>,
    write_only: bool,
    simulate: bool,
}

impl DisplayOptions {
    fn open(&self) -> anyhow::Result<AooScreen> {
        let builder = || {
            let mut builder = AooScreenBuilder::new();
            builder.no_init_check(self.write_only);
            builder
        };
        if self.simulate {
            return builder().simulate();
        }
        match (&self.device, &self.usb) {
            (Some(device), Some(usb)) => builder().open_device(device).or_else(|e| {
                warn!("{e:#}");
                builder().open_usb_id(usb)
            }),
            (Some(device), None) => builder().open_device(device),
            (None, Some(usb)) => builder().open_usb_id(usb),
            (None, None) => builder().open_default(),
        }
    }
}

fn main() -> anyhow::Result<()> {
    env_logger::Builder::from_env(Env::default().default_filter_or("info")).init();

    let args = Args::parse();

    let display_options = DisplayOptions {
        device: args.device,
        usb: args.usb,
        write_only: args.write_only,
        simulate: args.simulate,
    };

    // process simple commands
    if args.off {
        return display_options.open()?.off();
    } else if args.on {
        return display_options.open()?.on();
    }

    if let Some(config) = args.config {
        info!("Starting sensor panel mode");
        let img_save_path = if args.save {
            let img_save_path = PathBuf::from("out");
            fs::create_dir_all(&img_save_path)?;
            Some(img_save_path)
        } else {
            None
        };

        let cfg_dir = PathBuf::from(args.config_dir);
        let font_dir = PathBuf::from(args.font_dir);
        let sensor_path = PathBuf::from(args.sensor_path);
        let mapping_cfg = PathBuf::from(args.sensor_mapping);
        let settings_path = args.settings.clone().unwrap_or_else(|| {
            let direct = cfg_dir.join("settings.json");
            if direct.is_file() {
                direct
            } else {
                PathBuf::from("/config/settings.json")
            }
        });
        let cfg = load_configuration(&config, &cfg_dir, args.panels, &mapping_cfg)?;
        // The display is opened after starting the WebUI, which must also be available without a display
        run_sensor_panel(
            display_options,
            cfg,
            settings_path,
            cfg_dir,
            font_dir,
            sensor_path,
            img_save_path,
        )?;
        return Ok(());
    }

    // switch on screen for remaining commands
    let mut screen = display_options.open()?;
    screen.init()?;

    if let Some(image) = args.image {
        info!("Loading and displaying background image {image}...");
        let rgb_img = img::load_image(&image, Some(DISPLAY_SIZE))?.to_rgb8();
        let timestamp = Instant::now();
        screen.send_image(&rgb_img)?;
        debug!("Image sent in {}ms", timestamp.elapsed().as_millis());
    }

    if let Some(off) = args.off_after {
        info!("Switching off display in {off}s");
        sleep(Duration::from_secs(off as u64));
        screen.off()?;
    }

    info!("Bye bye!");

    Ok(())
}

fn load_configuration<P: AsRef<Path>>(
    config: P,
    config_dir: P,
    panels: Option<Vec<PathBuf>>,
    sensor_mapping: P,
) -> anyhow::Result<MonitorConfig> {
    let config = config.as_ref();
    let config_dir = config_dir.as_ref();

    let mut cfg = if config.is_absolute() {
        cfg::load_cfg(config)?
    } else {
        cfg::load_cfg(config_dir.join(config))?
    };

    if let Some(panels) = panels {
        for panel in panels {
            cfg.include_custom_panel(load_custom_panel(panel)?);
        }
    }

    let sensor_mapping = sensor_mapping.as_ref();
    let mapping_cfg = if sensor_mapping.is_absolute() {
        sensor_mapping.to_path_buf()
    } else {
        config_dir.join(sensor_mapping)
    };
    if mapping_cfg.is_file() {
        let mut mapping = HashMap::new();
        read_key_value_file(&mapping_cfg, &mut mapping, None)?;
        cfg.set_sensor_mapping(mapping);
    } else {
        info!("Sensor mapping file {mapping_cfg:?} not found");
    }

    cfg.sensor_filter = load_sensor_filter(&mapping_cfg)?;

    Ok(cfg)
}

fn load_sensor_filter(mapping_cfg: &Path) -> anyhow::Result<Option<Vec<Regex>>> {
    if let Some(parent) = mapping_cfg.parent()
        && let Some(file_stem) = mapping_cfg.file_stem()
        && let Some(extension) = mapping_cfg.extension()
    {
        let filter_file = parent
            .join(format!("{}-filter", file_stem.to_string_lossy()))
            .with_extension(extension);

        if filter_file.is_file() {
            info!("Loading sensor filter file {filter_file:?}");
            return read_filter_file(filter_file);
        } else {
            info!("No sensor filter file {filter_file:?} available");
        }
    }

    Ok(None)
}

fn run_sensor_panel<B: Into<PathBuf>>(
    display_options: DisplayOptions,
    mut cfg: MonitorConfig,
    settings_path: PathBuf,
    config_dir: B,
    font_dir: B,
    sensor_path: B,
    img_save_path: Option<B>,
) -> anyhow::Result<()> {
    let font_dir = font_dir.into();
    let config_dir = config_dir.into();
    let img_save_path = img_save_path.map(|p| p.into());

    let mut renderer = PanelRenderer::new(DISPLAY_SIZE, &font_dir, &config_dir);
    if let Some(img_save_path) = &img_save_path {
        renderer.set_img_save_path(img_save_path);
        renderer.set_save_render_img(true);
        // renderer.set_save_processed_pic(true);
        // renderer.set_save_progress_layer(true);
    }

    let sensor_values: Arc<RwLock<HashMap<String, String>>> = Arc::new(RwLock::new(HashMap::new()));

    start_file_slurper(
        sensor_path,
        sensor_values.clone(),
        cfg.sensor_filter.clone(),
    )?;

    let mut settings = cfg::load_settings(&settings_path);
    let mut last_settings_mtime = fs::metadata(&settings_path).and_then(|m| m.modified()).ok();
    let mut last_settings_check = Instant::now();

    // an empty list in settings.json keeps the panels of the panel configuration
    let active_panels = if settings.general.active_panels.is_empty() {
        cfg.active_panels.clone()
    } else {
        settings.general.active_panels.clone()
    };
    cfg.set_active_panels(&active_panels);

    let latest_frame: Arc<Mutex<Option<Vec<u8>>>> = Arc::new(Mutex::new(None));
    let active_panel_name = Arc::new(Mutex::new(String::new()));
    let switch_panel_signal = Arc::new(AtomicBool::new(false));
    let is_sleeping_flag = Arc::new(AtomicBool::new(false));
    let display_connected = Arc::new(AtomicBool::new(false));

    let web_port = if let Ok(p) = std::env::var("WEB_PORT") {
        p.parse::<u16>().unwrap_or(settings.general.web_port)
    } else {
        settings.general.web_port
    };

    let allowed_hosts = std::env::var("WEB_ALLOWED_HOSTS")
        .unwrap_or_default()
        .split([',', ' '])
        .filter(|host| !host.is_empty())
        .map(String::from)
        .collect();

    web::start_web_server(web::WebServerConfig {
        port: web_port,
        version: std::env::var("APP_VERSION")
            .ok()
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| "dev".to_string()),
        settings_path: settings_path.clone(),
        password: std::env::var("WEB_PASSWORD").ok().filter(|p| !p.is_empty()),
        allowed_hosts,
        panel_count: cfg.panels.len(),
        latest_frame: latest_frame.clone(),
        active_panel_name: active_panel_name.clone(),
        switch_panel_signal: switch_panel_signal.clone(),
        is_sleeping: is_sleeping_flag.clone(),
        display_connected: display_connected.clone(),
        sensor_values: sensor_values.clone(),
    });

    let mut display = DisplayConnection::new(move || display_options.open(), display_connected);
    let mut is_sleeping = false;
    let mut latched_standby_sleep = false;
    let mut all_standby_start: Option<Instant> = None;

    let mut settings_reloaded = false;

    // panel switching loop
    loop {
        if std::mem::take(&mut settings_reloaded) && !settings.general.active_panels.is_empty() {
            cfg.set_active_panels(&settings.general.active_panels);
        }

        let default_refresh = Duration::from_millis((cfg.setup.refresh * 1000f32) as u64);
        let default_switch_time = cfg
            .setup
            .switch_time
            .as_deref()
            .and_then(|v| f32::from_str(v).ok())
            .map(|v| Duration::from_millis((v * 1000.0) as u64))
            .unwrap_or(Duration::from_secs(5));

        let (current_panel_id, panel) = cfg
            .get_next_active_panel_with_id()
            .ok_or(anyhow!("No active panel"))?;

        debug!(
            "Switching panel {}: {}",
            current_panel_id,
            panel.friendly_name()
        );
        {
            let mut name_lock = active_panel_name.lock().unwrap_or_else(|e| e.into_inner());
            *name_lock = format!("Panel {} ({})", current_panel_id, panel.friendly_name());
        }
        let panel_switch_time = Instant::now();

        // active panel refresh loop
        let mut refresh_count = 1;
        loop {
            let upd_start_time = Instant::now();

            // Check if settings.json changed on disk (every 2 seconds for fast live reload)
            if last_settings_check.elapsed() >= Duration::from_secs(2) {
                last_settings_check = Instant::now();
                if let Ok(m) = fs::metadata(&settings_path).and_then(|m| m.modified())
                    && Some(m) != last_settings_mtime
                {
                    info!(
                        "Settings file {:?} modified on disk, reloading...",
                        settings_path
                    );
                    last_settings_mtime = Some(m);
                    match cfg::read_settings(&settings_path) {
                        Ok(new_settings) => {
                            settings = new_settings;
                            settings_reloaded = true;
                            let active_panels = &settings.general.active_panels;
                            if !active_panels.is_empty()
                                && !active_panels.contains(&current_panel_id)
                            {
                                // Current panel was disabled; switch immediately
                                break;
                            }
                        }
                        // e.g. an editor is still writing the file
                        Err(e) => {
                            warn!("Keeping current settings, failed to load {settings_path:?}: {e}")
                        }
                    }
                }
            }

            let refresh = if settings.general.refresh_interval > 0 {
                Duration::from_secs(
                    settings
                        .general
                        .refresh_interval
                        .min(cfg::MAX_REFRESH_INTERVAL) as u64,
                )
            } else {
                default_refresh
            };

            let switch_time = if settings.general.switch_time > 0 {
                Duration::from_secs(settings.general.switch_time as u64)
            } else {
                default_switch_time
            };

            if img_save_path.is_some() {
                renderer.set_img_suffix(format!("-{refresh_count:02}"));
            }

            // Read latest sensor data for rendering and power evaluation
            let values = sensor_values.read().unwrap_or_else(|e| e.into_inner());

            // 1. Manual power override via /tmp/screen_power
            let manual_override = if let Ok(s) = fs::read_to_string("/tmp/screen_power") {
                match s.trim().to_lowercase().as_str() {
                    "off" | "sleep" => Some(false),
                    "on" | "wake" => Some(true),
                    _ => None,
                }
            } else {
                None
            };

            // 2. Schedule evaluation
            let now_time = chrono::Local::now().time();
            let in_sleep_schedule = settings.power.sleep_schedule_enabled
                && cfg::is_time_in_range(
                    now_time,
                    &settings.power.sleep_start_time,
                    &settings.power.sleep_end_time,
                );

            // 3. Disk spindown & wakeOnDiskActivity evaluation
            let all_disks_standby = values
                .get("unraid_all_disks_standby")
                .map(|v| v == "true")
                .unwrap_or(false);

            if !settings.power.sleep_on_all_disks_standby {
                all_standby_start = None;
                latched_standby_sleep = false;
            } else if all_disks_standby {
                let start = *all_standby_start.get_or_insert_with(Instant::now);
                if start.elapsed() >= Duration::from_secs(settings.power.standby_delay_seconds) {
                    latched_standby_sleep = true;
                }
            } else {
                all_standby_start = None;
                if settings.power.wake_on_disk_activity {
                    latched_standby_sleep = false;
                }
            }

            let in_standby_sleep =
                settings.power.sleep_on_all_disks_standby && latched_standby_sleep;

            // 4. Network activity wake evaluation
            let mut network_traffic_active = false;
            if settings.power.wake_on_network_activity
                && let Some(bytes_str) = values
                    .get("net_default_bytes_per_sec")
                    .or_else(|| values.get("net_throughput_bytes"))
                && let Ok(bytes) = bytes_str.parse::<u64>()
                && bytes >= settings.power.network_wake_threshold_bytes
            {
                network_traffic_active = true;
            }

            // Power state decision
            let should_sleep = match manual_override {
                Some(true) => {
                    latched_standby_sleep = false;
                    false
                }
                Some(false) => true,
                None => {
                    if network_traffic_active {
                        latched_standby_sleep = false;
                        false
                    } else {
                        in_sleep_schedule || in_standby_sleep
                    }
                }
            };

            if should_sleep {
                if !is_sleeping {
                    info!(
                        "Display power: Entering sleep mode (schedule={}, standby={}). Turning off LCD backlight.",
                        in_sleep_schedule, in_standby_sleep
                    );
                    display.set_backlight(false);
                    is_sleeping = true;
                    is_sleeping_flag.store(true, Ordering::Relaxed);
                }

                drop(values);
                display.ensure_connected(false);
                if switch_panel_signal.swap(false, Ordering::Relaxed) {
                    break;
                }
                sleep(Duration::from_secs(1));
                continue;
            }

            if !should_sleep && is_sleeping {
                info!("Display power: Waking up display. Turning on LCD backlight.");
                display.set_backlight(true);
                is_sleeping = false;
                is_sleeping_flag.store(false, Ordering::Relaxed);
            }

            // Override DATE_m_d_h_m_2 with the user's chosen global date & time format
            let mut render_values = values.clone();
            drop(values);
            let now_dt = chrono::Local::now();
            let formatted_dt = cfg::format_display_datetime(
                &now_dt,
                &settings.general.date_format,
                &settings.general.time_format,
            );
            render_values.insert("DATE_m_d_h_m_2".to_string(), formatted_dt);

            // Auto-switching 4-card (2-line: Name on top pill, Uptime/Downtime/Specs on bottom pill)
            // layout for Panel 4 (Docker) and Panel 5 (VMs).
            // <= 4 items -> 1 page. 5-8 items -> 2 sub-pages switching at 0.5 * switch_time.
            let card_prefix = match current_panel_id {
                4 => Some(("docker_item", "docker_slot")),
                5 => Some(("vm_item", "vm_slot")),
                _ => None,
            };
            if let Some((item_prefix, slot_prefix)) = card_prefix {
                let count = render_values
                    .get(&format!("{item_prefix}_count"))
                    .and_then(|v| v.parse::<usize>().ok())
                    .unwrap_or(0);
                if count > 0 {
                    let half_switch = switch_time.div_f32(2.0);
                    let page_offset = if count > 4 && panel_switch_time.elapsed() >= half_switch {
                        4
                    } else {
                        0
                    };
                    for card_idx in 0..4 {
                        let item_idx = page_offset + card_idx;
                        let name = render_values
                            .get(&format!("{item_prefix}[{item_idx}]_name"))
                            .cloned()
                            .unwrap_or_default();
                        let detail = render_values
                            .get(&format!("{item_prefix}[{item_idx}]_detail"))
                            .cloned()
                            .unwrap_or_default();
                        render_values.insert(format!("{slot_prefix}[{}]", card_idx * 2), name);
                        render_values
                            .insert(format!("{slot_prefix}[{}]", card_idx * 2 + 1), detail);
                    }
                }
            }

            let is_fahrenheit = settings.is_fahrenheit();
            renderer.set_fahrenheit(is_fahrenheit);
            let unit = if is_fahrenheit { "℉" } else { "℃" };
            render_values.insert("temperature_unit".to_string(), unit.to_string());
            // The unit is placed next to the number, which is wider from 100 degrees
            let is_wide = render_values
                .get("temperature_cpu")
                .and_then(|v| v.parse::<f32>().ok())
                .is_some_and(|v| v.round() >= 100.0);
            for (label, visible) in [
                ("cpu_temperature_unit", !is_wide),
                ("cpu_temperature_unit_wide", is_wide),
            ] {
                let value = if visible { unit } else { "" };
                render_values.insert(label.to_string(), value.to_string());
            }

            display.ensure_connected(true);
            update_panel(
                &mut display,
                &mut renderer,
                panel,
                &render_values,
                &latest_frame,
            );

            let elapsed = upd_start_time.elapsed();
            if refresh > elapsed {
                sleep(refresh - elapsed);
            }

            if panel_switch_time.elapsed() >= switch_time
                || switch_panel_signal.swap(false, Ordering::Relaxed)
            {
                break;
            }

            refresh_count += 1;
        }
    }
}

fn encode_preview_jpeg(image: &image::RgbaImage) -> anyhow::Result<Vec<u8>> {
    let rgb_img = image::DynamicImage::ImageRgba8(image.clone()).into_rgb8();
    let mut jpeg_buf = std::io::Cursor::new(Vec::new());
    let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg_buf, 85);
    encoder.encode_image(&rgb_img)?;
    Ok(jpeg_buf.into_inner())
}

fn update_panel(
    display: &mut DisplayConnection,
    renderer: &mut PanelRenderer,
    panel: &Panel,
    values: &HashMap<String, String>,
    latest_frame: &Arc<Mutex<Option<Vec<u8>>>>,
) {
    debug!("Displaying panel '{}'...", panel.friendly_name());

    match renderer.render(panel, values) {
        Ok(image) => {
            match encode_preview_jpeg(&image) {
                Ok(bytes) => {
                    let mut frame_lock = latest_frame.lock().unwrap_or_else(|e| e.into_inner());
                    *frame_lock = Some(bytes);
                }
                Err(e) => warn!("Failed to encode WebUI preview JPEG: {e}"),
            }
            display.send_image(&image);
        }
        Err(e) => error!("Error rendering panel '{}': {e:?}", panel.friendly_name()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_encode_preview_jpeg_from_rgba() {
        let rgba = image::RgbaImage::from_pixel(32, 16, image::Rgba([10, 120, 220, 255]));
        let bytes = encode_preview_jpeg(&rgba).expect("RGBA to JPEG preview should succeed");
        assert!(bytes.len() > 4);
        // Verify SOI JPEG magic header (0xFF, 0xD8)
        assert_eq!(&bytes[0..2], &[0xFF, 0xD8]);
    }
}
