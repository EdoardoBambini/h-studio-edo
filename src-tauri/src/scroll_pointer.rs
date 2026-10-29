//! Pointer samples are requested only for a scrollbar drag owned by the desktop.
use serde::Serialize;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PointerSample {
    x: f64,
    y: f64,
    primary_down: bool,
    physical: bool,
}

#[tauri::command]
pub async fn get_scroll_pointer(window: tauri::WebviewWindow) -> Result<PointerSample, String> {
    #[cfg(target_os = "linux")]
    {
        let (send, receive) = tokio::sync::oneshot::channel();
        let owned = window.clone();
        window
            .run_on_main_thread(move || {
                use gtk::{gdk, prelude::*};
                let sample = (|| {
                    let native = owned.gtk_window().map_err(|e| e.to_string())?;
                    let surface = native.window().ok_or("Window surface unavailable")?;
                    let pointer = surface
                        .display()
                        .default_seat()
                        .and_then(|seat| seat.pointer())
                        .ok_or("Pointer unavailable")?;
                    let (_, x, y, state) = surface.device_position_double(&pointer);
                    let scale = surface.scale_factor() as f64;
                    Ok(PointerSample {
                        x: x * scale,
                        y: y * scale,
                        primary_down: state.contains(gdk::ModifierType::BUTTON1_MASK),
                        physical: true,
                    })
                })();
                let _ = send.send(sample);
            })
            .map_err(|e| e.to_string())?;
        receive.await.map_err(|e| e.to_string())?
    }
    #[cfg(target_os = "macos")]
    {
        let scale = window.scale_factor().map_err(|e| e.to_string())?;
        use std::ffi::c_void;
        #[repr(C)]
        struct Point {
            x: f64,
            y: f64,
        }
        #[link(name = "ApplicationServices", kind = "framework")]
        unsafe extern "C" {
            fn CGEventCreate(source: *const c_void) -> *const c_void;
            fn CGEventGetLocation(event: *const c_void) -> Point;
            fn CGEventSourceButtonState(source: i32, button: u32) -> u8;
        }
        #[link(name = "CoreFoundation", kind = "framework")]
        unsafe extern "C" {
            fn CFRelease(value: *const c_void);
        }
        // Read current session state; no event tap, hook or input injection.
        unsafe {
            let event = CGEventCreate(std::ptr::null());
            if event.is_null() {
                return Err("Pointer unavailable".into());
            }
            let point = CGEventGetLocation(event);
            CFRelease(event);
            Ok(PointerSample {
                x: point.x * scale,
                y: point.y * scale,
                primary_down: CGEventSourceButtonState(0, 0) != 0,
                physical: true,
            })
        }
    }
    #[cfg(windows)]
    {
        let _ = window;
        use windows_sys::Win32::{
            Foundation::POINT,
            UI::{
                Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON},
                WindowsAndMessaging::{GetCursorPos, GetSystemMetrics, SM_SWAPBUTTON},
            },
        };
        let mut point = POINT { x: 0, y: 0 };
        unsafe {
            if GetCursorPos(&mut point) == 0 {
                return Err("Pointer unavailable".into());
            }
            Ok(PointerSample {
                x: point.x as f64,
                y: point.y as f64,
                primary_down: GetAsyncKeyState(if GetSystemMetrics(SM_SWAPBUTTON) != 0 {
                    VK_RBUTTON
                } else {
                    VK_LBUTTON
                } as i32)
                    < 0,
                physical: true,
            })
        }
    }
}
