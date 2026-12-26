// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: Copyright (c) 2026 cmdwedge

//! Display connection that tolerates a missing or disconnected display.

use asterctl_lcd::AooScreen;
use image::RgbaImage;
use log::{error, info, warn};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const RETRY_DELAY_MIN: Duration = Duration::from_secs(3);
const RETRY_DELAY_MAX: Duration = Duration::from_secs(60);

type Connector = Box<dyn FnMut() -> anyhow::Result<AooScreen>>;

/// Sends images to the display if it's connected, and reconnects with an increasing delay otherwise.
///
/// Errors are logged and never returned: the WebUI must be available without a display.
pub struct DisplayConnection {
    connector: Connector,
    screen: Option<AooScreen>,
    connected: Arc<AtomicBool>,
    retry_delay_min: Duration,
    retry_delay: Duration,
    next_attempt: Instant,
}

impl DisplayConnection {
    /// Create a new connection. The display is not opened until [Self::ensure_connected] is called.
    ///
    /// - `connector`: opens the display.
    /// - `connected`: set to the current connection state.
    pub fn new(
        connector: impl FnMut() -> anyhow::Result<AooScreen> + 'static,
        connected: Arc<AtomicBool>,
    ) -> Self {
        connected.store(false, Ordering::Relaxed);
        Self {
            connector: Box::new(connector),
            screen: None,
            connected,
            retry_delay_min: RETRY_DELAY_MIN,
            retry_delay: RETRY_DELAY_MIN,
            next_attempt: Instant::now(),
        }
    }

    /// Connect the display if it isn't connected and the retry delay has elapsed.
    ///
    /// The initialization always switches the display on: it's switched off again if `backlight` is not set.
    pub fn ensure_connected(&mut self, backlight: bool) {
        if self.screen.is_some() || Instant::now() < self.next_attempt {
            return;
        }
        let result = (self.connector)().and_then(|mut screen| {
            screen.init()?;
            Ok(screen)
        });
        match result {
            Ok(screen) => {
                self.screen = Some(screen);
                self.connected.store(true, Ordering::Relaxed);
                if !backlight {
                    self.set_backlight(false);
                }
            }
            Err(e) => self.disconnect("Display not available", &e),
        }
    }

    pub fn set_backlight(&mut self, on: bool) {
        let Some(screen) = self.screen.as_mut() else {
            return;
        };
        let result = if on {
            // the display might have lost its content
            screen.clear_cache();
            screen.on()
        } else {
            screen.off()
        };
        if let Err(e) = result {
            self.disconnect("Display connection lost", &e);
        }
    }

    pub fn send_image(&mut self, image: &RgbaImage) {
        let Some(screen) = self.screen.as_mut() else {
            return;
        };
        match screen.send_image(image) {
            // Only a sent image proves a working connection, a successful initialization doesn't
            Ok(()) => self.retry_delay = self.retry_delay_min,
            Err(e) => self.disconnect("Display connection lost", &e),
        }
    }

    fn disconnect(&mut self, reason: &str, e: &anyhow::Error) {
        if self.connected.swap(false, Ordering::Relaxed) {
            error!("{reason}: {e:#}");
        } else {
            warn!("{reason}: {e:#}");
        }
        info!("Connecting again in {}s", self.retry_delay.as_secs());
        // also closes the serial port
        self.screen = None;
        self.next_attempt = Instant::now() + self.retry_delay;
        self.retry_delay = (self.retry_delay * 2).min(RETRY_DELAY_MAX);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::anyhow;
    use asterctl_lcd::AooScreenBuilder;
    use std::sync::atomic::AtomicUsize;

    fn connection(
        connector: impl FnMut() -> anyhow::Result<AooScreen> + 'static,
    ) -> (DisplayConnection, Arc<AtomicBool>) {
        let connected = Arc::new(AtomicBool::new(true));
        let mut display = DisplayConnection::new(connector, connected.clone());
        display.retry_delay_min = Duration::from_millis(50);
        display.retry_delay = display.retry_delay_min;
        (display, connected)
    }

    #[test]
    fn test_missing_display_is_retried_with_increasing_delay() {
        let attempts = Arc::new(AtomicUsize::new(0));
        let counter = attempts.clone();
        let (mut display, connected) = connection(move || {
            if counter.fetch_add(1, Ordering::Relaxed) < 2 {
                return Err(anyhow!("not found"));
            }
            AooScreenBuilder::new().simulate()
        });
        let image = RgbaImage::new(16, 16);
        assert!(!connected.load(Ordering::Relaxed));

        // all functions can be used without a display
        display.ensure_connected(true);
        display.send_image(&image);
        display.set_backlight(false);
        assert_eq!(attempts.load(Ordering::Relaxed), 1);
        assert_eq!(display.retry_delay, Duration::from_millis(100));

        // too early
        display.ensure_connected(true);
        assert_eq!(attempts.load(Ordering::Relaxed), 1);

        std::thread::sleep(Duration::from_millis(60));
        display.ensure_connected(true);
        assert_eq!(attempts.load(Ordering::Relaxed), 2);
        assert_eq!(display.retry_delay, Duration::from_millis(200));
        assert!(!connected.load(Ordering::Relaxed));

        std::thread::sleep(Duration::from_millis(110));
        display.ensure_connected(true);
        assert!(connected.load(Ordering::Relaxed));
        assert_eq!(display.retry_delay, Duration::from_millis(200));
        display.send_image(&image);
        assert_eq!(display.retry_delay, Duration::from_millis(50));

        // no further attempts while connected
        display.ensure_connected(true);
        assert_eq!(attempts.load(Ordering::Relaxed), 3);
    }

    /// Pseudo-terminal acting as display. It's disconnected when dropped.
    #[cfg(target_os = "linux")]
    struct FakeDisplay {
        path: String,
        stop: Arc<AtomicBool>,
        thread: Option<std::thread::JoinHandle<()>>,
    }

    #[cfg(target_os = "linux")]
    impl FakeDisplay {
        fn start() -> Self {
            use serialport::{SerialPort, TTYPort};
            use std::io::{Read, Write};

            let (mut master, slave) = TTYPort::pair().unwrap();
            let path = slave.name().unwrap();
            let stop = Arc::new(AtomicBool::new(false));
            let stopped = stop.clone();
            let thread = std::thread::spawn(move || {
                let _slave = slave;
                master.set_timeout(Duration::from_millis(20)).unwrap();
                let mut buf = [0; 4096];
                let mut initialized = false;
                while !stopped.load(Ordering::Relaxed) {
                    if master.read(&mut buf).is_ok_and(|n| n > 0) && !initialized {
                        master.write_all(b"A").unwrap();
                        initialized = true;
                    }
                }
            });
            Self {
                path,
                stop,
                thread: Some(thread),
            }
        }
    }

    #[cfg(target_os = "linux")]
    impl Drop for FakeDisplay {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
            self.thread.take().unwrap().join().unwrap();
        }
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn test_reconnect_after_connection_loss() {
        let first = FakeDisplay::start();
        let path = Arc::new(std::sync::Mutex::new(first.path.clone()));
        let current_path = path.clone();
        let (mut display, connected) =
            connection(move || AooScreenBuilder::new().open_device(&current_path.lock().unwrap()));
        let image = RgbaImage::new(64, 64);

        display.ensure_connected(true);
        display.send_image(&image);
        assert!(connected.load(Ordering::Relaxed));

        drop(first);
        display.set_backlight(true);
        display.send_image(&image);
        assert!(!connected.load(Ordering::Relaxed));

        // the device name may be different after a reconnect
        let second = FakeDisplay::start();
        *path.lock().unwrap() = second.path.clone();
        std::thread::sleep(Duration::from_millis(60));
        display.ensure_connected(true);
        display.send_image(&image);
        assert!(connected.load(Ordering::Relaxed));
    }

    #[test]
    fn test_retry_delay_is_limited() {
        let (mut display, _) = connection(|| Err(anyhow!("not found")));
        for _ in 0..20 {
            display.next_attempt = Instant::now();
            display.ensure_connected(true);
        }
        assert_eq!(display.retry_delay, RETRY_DELAY_MAX);
    }
}
