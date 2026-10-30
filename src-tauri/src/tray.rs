use crate::{service, CoreState};
use serde::{Deserialize, Serialize};
use std::{sync::atomic::Ordering, time::Duration};
use tauri::{image::Image, menu::MenuItem, Manager};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Phase {
    Stopped,
    Starting,
    Ready,
    Loaded,
    Stopping,
    Error,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Status {
    pub active: bool,
    pub phase: Phase,
}

impl Status {
    fn menu(self) -> (&'static str, bool) {
        match self.phase {
            Phase::Starting => ("Starting…", false),
            Phase::Stopping => ("Stopping…", false),
            _ if self.active => ("Stop provider", true),
            _ => ("Start provider", true),
        }
    }
    fn tooltip(self) -> &'static str {
        match self.phase {
            Phase::Stopped => "Llama Deck — Provider stopped",
            Phase::Starting => "Llama Deck — Provider starting",
            Phase::Ready => "Llama Deck — Provider online",
            Phase::Loaded => "Llama Deck — Model loaded",
            Phase::Stopping => "Llama Deck — Provider stopping",
            Phase::Error => "Llama Deck — Provider error",
        }
    }
    fn color(self) -> Option<[u8; 3]> {
        if !self.active {
            return None;
        }
        Some(match self.phase {
            Phase::Ready => [0x80, 0xbf, 0xee],
            Phase::Loaded => [0x8b, 0xc9, 0x9a],
            Phase::Starting | Phase::Stopping => [0xdc, 0xc1, 0x87],
            Phase::Error => [0xef, 0xa5, 0x99],
            Phase::Stopped => return None,
        })
    }
}

/// Preserve the app icon and draw a small, outlined status dot at bottom right.
fn badged_icon(base: &Image<'_>, status: Status) -> Image<'static> {
    let width = base.width();
    let height = base.height();
    let mut pixels = base.rgba().to_vec();
    if let Some(color) = status.color() {
        let size = width.min(height) as f32;
        let center = (width as f32 - size * 0.20, height as f32 - size * 0.20);
        let radius = size * 0.15;
        for y in 0..height {
            for x in 0..width {
                let distance = ((x as f32 + 0.5 - center.0).powi(2)
                    + (y as f32 + 0.5 - center.1).powi(2))
                .sqrt();
                let pixel = &mut pixels[((y * width + x) * 4) as usize..][..4];
                for (r, rgb) in [(radius + size * 0.045, [21, 21, 21]), (radius, color)] {
                    let coverage = (r + 0.5 - distance).clamp(0.0, 1.0);
                    if coverage == 0.0 {
                        continue;
                    }
                    let old_alpha = pixel[3] as f32 / 255.0;
                    let alpha = coverage + old_alpha * (1.0 - coverage);
                    for channel in 0..3 {
                        pixel[channel] = ((rgb[channel] as f32 * coverage
                            + pixel[channel] as f32 * old_alpha * (1.0 - coverage))
                            / alpha)
                            .round() as u8;
                    }
                    pixel[3] = (alpha * 255.0).round() as u8;
                }
            }
        }
    }
    Image::new_owned(pixels, width, height)
}

fn pending_status(state: &CoreState) -> Option<Status> {
    let action = state.gui_runner_action.load(Ordering::Acquire);
    if action != 0 || state.gui_exit_state.load(Ordering::Acquire) == 1 {
        return Some(Status {
            active: true,
            phase: if action == 1 && state.gui_exit_state.load(Ordering::Acquire) == 0 {
                Phase::Starting
            } else {
                Phase::Stopping
            },
        });
    }
    None
}
async fn status(state: &CoreState) -> Status {
    if let Some(status) = pending_status(state) {
        return status;
    }
    match tokio::time::timeout(
        Duration::from_secs(3),
        service::forward(&state.data_dir, "get_runner_status", serde_json::json!({})),
    )
    .await
    {
        Ok(Some(Ok(status))) => status,
        Ok(None) => state.runner_status().await,
        _ => Status {
            active: service::daemon_available(&state.data_dir),
            phase: Phase::Error,
        },
    }
}

pub(crate) fn install(app: &tauri::App, state: CoreState) -> Result<(), String> {
    let show = MenuItem::with_id(app, "show", "Open Llama Deck", true, None::<&str>)
        .map_err(|e| e.to_string())?;
    let runner = MenuItem::with_id(app, "runner", "Checking provider…", false, None::<&str>)
        .map_err(|e| e.to_string())?;
    let quit = MenuItem::with_id(app, "quit", "Quit Llama Deck", true, None::<&str>)
        .map_err(|e| e.to_string())?;
    let menu =
        tauri::menu::Menu::with_items(app, &[&show, &runner, &quit]).map_err(|e| e.to_string())?;
    let action_item = runner.clone();
    let menu_active = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let clicked_active = menu_active.clone();
    let mut builder = tauri::tray::TrayIconBuilder::with_id("llama-deck-tray")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .icon_as_template(false)
        .tooltip("Llama Deck")
        .on_menu_event(move |app, event| match event.id.as_ref() {
            "show" => show_window(app),
            "quit" => crate::request_app_quit(app.clone()),
            "runner" => {
                // Disable the native entry immediately, before the async task
                // gets scheduled. All runner entry points share the same gate.
                let _ = action_item.set_enabled(false);
                let start = !clicked_active.load(Ordering::Acquire);
                let _ = action_item.set_text(if start { "Starting…" } else { "Stopping…" });
                let app = app.clone();
                tauri::async_runtime::spawn(async move {
                    let state = app.state::<CoreState>().inner().clone();
                    if let Err(error) = crate::change_runner(state.clone(), start).await {
                        state.log("error", error.clone());
                        show_window(&app);
                        use tauri_plugin_dialog::DialogExt;
                        app.dialog()
                            .message(error)
                            .title("Provider operation failed")
                            .kind(tauri_plugin_dialog::MessageDialogKind::Error)
                            .show(|_| {});
                    }
                });
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if matches!(
                event,
                tauri::tray::TrayIconEvent::Click {
                    button: tauri::tray::MouseButton::Left,
                    button_state: tauri::tray::MouseButtonState::Up,
                    ..
                }
            ) {
                show_window(tray.app_handle());
            }
        });
    let base = app
        .default_window_icon()
        .map(|icon| Image::new_owned(icon.rgba().to_vec(), icon.width(), icon.height()));
    if let Some(icon) = &base {
        builder = builder.icon(icon.clone());
    }
    let tray = builder.build(app).map_err(|e| e.to_string())?;
    tauri::async_runtime::spawn(async move {
        let mut previous = None;
        let mut setup_needed = false;
        let mut next_setup_check = tokio::time::Instant::now();
        loop {
            if state.gui_exit_state.load(Ordering::Acquire) == 2 {
                break;
            }
            if tokio::time::Instant::now() >= next_setup_check {
                let integration = service::status(&state).await;
                setup_needed = integration.setup_required
                    && (!integration.installed || !integration.control_ready);
                next_setup_check = tokio::time::Instant::now() + Duration::from_secs(5);
            }
            let current = status(&state).await;
            // Do not paint a stale async health result over a newly requested action.
            let current = pending_status(&state).unwrap_or(current);
            menu_active.store(current.active, Ordering::Release);
            if previous != Some(current) {
                let _ = tray.set_tooltip(Some(current.tooltip()));
                if let Some(base) = &base {
                    let _ = tray.set_icon(Some(badged_icon(base, current)));
                }
                previous = Some(current);
            }
            // Setup never runs implicitly from a tray click. An existing active
            // runner remains stoppable while an older integration needs updating.
            let (label, enabled) = if setup_needed && !current.active {
                ("Set up provider in app", false)
            } else {
                current.menu()
            };
            let _ = runner.set_text(label);
            let _ = runner.set_enabled(enabled);
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    });
    Ok(())
}

fn show_window(app: &tauri::AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn menu_tracks_transitions_and_keeps_an_active_error_stoppable() {
        for (status, expected) in [
            (
                Status {
                    active: false,
                    phase: Phase::Stopped,
                },
                ("Start provider", true),
            ),
            (
                Status {
                    active: true,
                    phase: Phase::Starting,
                },
                ("Starting…", false),
            ),
            (
                Status {
                    active: true,
                    phase: Phase::Ready,
                },
                ("Stop provider", true),
            ),
            (
                Status {
                    active: true,
                    phase: Phase::Stopping,
                },
                ("Stopping…", false),
            ),
            (
                Status {
                    active: true,
                    phase: Phase::Error,
                },
                ("Stop provider", true),
            ),
            (
                Status {
                    active: false,
                    phase: Phase::Error,
                },
                ("Start provider", true),
            ),
        ] {
            assert_eq!(status.menu(), expected);
        }
    }
    #[test]
    fn badge_preserves_the_logo_and_disappears_when_stopped() {
        let base = Image::new_owned(vec![100; 32 * 32 * 4], 32, 32);
        let stopped = badged_icon(
            &base,
            Status {
                active: false,
                phase: Phase::Stopped,
            },
        );
        assert_eq!(stopped.rgba(), base.rgba());
        for (phase, color) in [
            (Phase::Ready, [0x80, 0xbf, 0xee]),
            (Phase::Loaded, [0x8b, 0xc9, 0x9a]),
            (Phase::Starting, [0xdc, 0xc1, 0x87]),
            (Phase::Error, [0xef, 0xa5, 0x99]),
        ] {
            let image = badged_icon(
                &base,
                Status {
                    active: true,
                    phase,
                },
            );
            assert_eq!(&image.rgba()[..16 * 32 * 4], &base.rgba()[..16 * 32 * 4]);
            let center = (25 * 32 + 25) * 4;
            assert_eq!(&image.rgba()[center..center + 3], &color);
            assert_eq!(image.rgba()[center + 3], 255);
        }
    }
}
