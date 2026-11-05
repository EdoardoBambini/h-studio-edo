//! The native frame owns macOS rounding and traffic lights. Their AppKit
//! geometry can differ between locally built and older-SDK packaged apps.

#[cfg(any(target_os = "macos", test))]
fn center_delta(
    window_height: f64,
    toolbar_height: f64,
    origin_y: f64,
    button_height: f64,
) -> Option<f64> {
    if ![window_height, toolbar_height, origin_y, button_height]
        .iter()
        .all(|value| value.is_finite())
        || !(24.0..=160.0).contains(&toolbar_height)
        || window_height < toolbar_height
        || button_height <= 0.0
    {
        return None;
    }
    Some(window_height - toolbar_height / 2.0 - origin_y - button_height / 2.0)
}

#[tauri::command]
pub async fn align_window_controls(
    window: tauri::WebviewWindow,
    titlebar_height: f64,
) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        let (send, receive) = tokio::sync::oneshot::channel();
        let owner = window.clone();
        window
            .run_on_main_thread(move || {
                let result = (|| {
                    use objc2_app_kit::{NSWindow, NSWindowButton, NSWindowStyleMask};
                    let pointer = owner.ns_window().map_err(|error| error.to_string())?;
                    // Tauri owns this NSWindow; this closure runs on AppKit's main
                    // thread and does not retain its borrowed pointer afterwards.
                    let native = unsafe { &*pointer.cast::<NSWindow>() };
                    if native.styleMask().contains(NSWindowStyleMask::FullScreen) {
                        return Ok(());
                    }
                    for kind in [
                        NSWindowButton::CloseButton,
                        NSWindowButton::MiniaturizeButton,
                        NSWindowButton::ZoomButton,
                    ] {
                        let Some(button) = native.standardWindowButton(kind) else {
                            continue;
                        };
                        let Some(parent) = (unsafe { button.superview() }) else {
                            continue;
                        };
                        let mut target = button.convertRect_toView(button.bounds(), None);
                        let delta = center_delta(
                            native.frame().size.height,
                            titlebar_height,
                            target.origin.y,
                            target.size.height,
                        )
                        .ok_or("The native toolbar geometry is invalid")?;
                        if delta.abs() < 0.01 {
                            continue;
                        }
                        target.origin.y += delta;
                        // Convert back through the actual parent, including its
                        // flipped coordinate system; leave X and button sizes alone.
                        let aligned = parent.convertRect_fromView(target, None);
                        let mut origin = button.frame().origin;
                        origin.y = aligned.origin.y;
                        button.setFrameOrigin(origin);
                    }
                    Ok::<(), String>(())
                })();
                let _ = send.send(result);
            })
            .map_err(|error| error.to_string())?;
        receive
            .await
            .map_err(|_| "The native toolbar alignment was interrupted".to_string())?
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (window, titlebar_height);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::center_delta;
    #[test]
    fn centers_old_and_current_sdk_button_frames_without_a_fixed_offset() {
        // Window-space Y grows upwards. A 52pt toolbar centers at 874 in a
        // 900pt window, regardless of AppKit's original button placement.
        assert_eq!(center_delta(900.0, 52.0, 863.0, 14.0), Some(4.0));
        assert_eq!(center_delta(900.0, 52.0, 867.0, 14.0), Some(0.0));
        assert_eq!(center_delta(1000.0, 60.0, 950.0, 16.0), Some(12.0));
    }
    #[test]
    fn rejects_invalid_or_unavailable_geometry() {
        for values in [
            (900.0, f64::NAN, 0.0, 14.0),
            (900.0, 0.0, 0.0, 14.0),
            (10.0, 52.0, 0.0, 14.0),
            (900.0, 52.0, 0.0, 0.0),
        ] {
            assert!(center_delta(values.0, values.1, values.2, values.3).is_none());
        }
    }
}
