#![cfg(target_os = "linux")]

use crate::daemon::tray_platform::{open_browser, open_folder, show_about_dialog};
use ksni::menu::{MenuItem, StandardItem};
use ksni::{Icon, ToolTip, Tray, TrayMethods};

const LOGO_PNG: &[u8] = include_bytes!("../../docs/images/logo.png");

struct LinuxTray {
    port: u16,
}

impl Tray for LinuxTray {
    fn id(&self) -> String {
        "agent-guidance-mcp".into()
    }

    fn title(&self) -> String {
        format!("Agent Guidance v{}", env!("CARGO_PKG_VERSION"))
    }

    fn icon_name(&self) -> String {
        // Leave empty so GNOME AppIndicator falls back to icon_pixmap instead of
        // creating a missing Gio.ThemedIcon that renders '...' (image-loading-symbolic).
        String::new()
    }

    fn tool_tip(&self) -> ToolTip {
        ToolTip {
            icon_name: String::new(),
            icon_pixmap: Vec::new(),
            title: format!("Agent Guidance v{}", env!("CARGO_PKG_VERSION")),
            description: "Running in background".into(),
        }
    }

    fn icon_pixmap(&self) -> Vec<Icon> {
        let Ok(img) = image::load_from_memory(LOGO_PNG) else {
            return Vec::new();
        };

        [32, 64]
            .into_iter()
            .map(|size| {
                let decoded = img
                    .resize_exact(size, size, image::imageops::FilterType::Lanczos3)
                    .into_rgba8();
                let (width, height) = decoded.dimensions();
                let raw_rgba = decoded.into_raw();

                // FreeDesktop SNI: ARGB32 in network byte order (Alpha, Red, Green, Blue)
                let mut argb_data = Vec::with_capacity(raw_rgba.len());
                for chunk in raw_rgba.as_chunks::<4>().0 {
                    argb_data.push(chunk[3]); // Alpha
                    argb_data.push(chunk[0]); // Red
                    argb_data.push(chunk[1]); // Green
                    argb_data.push(chunk[2]); // Blue
                }

                Icon {
                    width: width as i32,
                    height: height as i32,
                    data: argb_data,
                }
            })
            .collect()
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let url = format!("http://127.0.0.1:{}/", self.port);
        let url_clone = url.clone();

        vec![
            StandardItem {
                label: "Open Web Dashboard".into(),
                activate: Box::new(move |_, _| {
                    open_browser(&url_clone);
                }),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "Open Data Folder".into(),
                activate: Box::new(|_, _| {
                    if let Ok(home) = std::env::var("HOME") {
                        open_folder(
                            std::path::Path::new(&home)
                                .join(".local/share/agent-guidance")
                                .as_path(),
                        );
                    }
                }),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "About Agent Guidance".into(),
                activate: Box::new(|_, _| {
                    show_about_dialog(0, env!("CARGO_PKG_VERSION"));
                }),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: "Exit MCP Daemon".into(),
                activate: Box::new(|_, _| {
                    std::process::exit(0);
                }),
                ..Default::default()
            }
            .into(),
        ]
    }

    fn activate(&mut self, _x: i32, _y: i32, _xdg_token: Option<String>) {
        let url = format!("http://127.0.0.1:{}/", self.port);
        open_browser(&url);
    }
}

pub fn run_linux_tray(port: u16) {
    let rt = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            tracing::warn!("Linux system tray failed to create Tokio runtime: {e}");
            return;
        }
    };

    rt.block_on(async move {
        let mut backoff = std::time::Duration::from_secs(2);

        loop {
            let start = std::time::Instant::now();
            let tray = LinuxTray { port };

            match tray.spawn().await {
                Ok(handle) => {
                    while !handle.is_stopped() {
                        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                    }
                    tracing::warn!(
                        "Linux system tray D-Bus service closed; retrying in {backoff:?}"
                    );
                }
                Err(e) => {
                    tracing::warn!(
                        "Linux system tray D-Bus service exited: {e}; retrying in {backoff:?}"
                    );
                }
            }

            tokio::time::sleep(backoff).await;
            if start.elapsed() > std::time::Duration::from_secs(30) {
                backoff = std::time::Duration::from_secs(2);
            } else {
                backoff = (backoff * 2).min(std::time::Duration::from_secs(60));
            }
        }
    });
}
