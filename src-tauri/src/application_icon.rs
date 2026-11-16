#[tauri::command]
pub async fn application_icon(app: tauri::AppHandle) -> Result<Option<String>, String> {
    #[cfg(target_os = "macos")]
    {
        let (send, receive) = tokio::sync::oneshot::channel();
        app.run_on_main_thread(move || {
            let result = objc2::rc::autoreleasepool(|_| unsafe { mac_icon() });
            let _ = send.send(result);
        }).map_err(|e| e.to_string())?;
        receive.await.map_err(|e| e.to_string())
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = app;
        Ok(None)
    }
}

#[cfg(target_os = "macos")]
unsafe fn mac_icon() -> Option<String> {
    use objc2::{class, msg_send, runtime::AnyObject};
    let bundle: *mut AnyObject = msg_send![class!(NSBundle), mainBundle];
    let path: *mut AnyObject = msg_send![bundle, bundlePath];
    let suffix = objc2_foundation::NSString::from_str(".app");
    let packaged: bool = msg_send![path, hasSuffix: &*suffix];
    let icon: *mut AnyObject = if packaged {
        let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
        msg_send![workspace, iconForFile: path]
    } else {
        let application: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        msg_send![application, applicationIconImage]
    };
    if icon.is_null() { return None; }
    let tiff: *mut AnyObject = msg_send![icon, TIFFRepresentation];
    if tiff.is_null() { return None; }
    let bitmap: *mut AnyObject = msg_send![class!(NSBitmapImageRep), alloc];
    let bitmap: *mut AnyObject = msg_send![bitmap, initWithData: tiff];
    if bitmap.is_null() { return None; }
    let properties: *mut AnyObject = msg_send![class!(NSDictionary), dictionary];
    let png: *mut AnyObject = msg_send![bitmap, representationUsingType: 4usize, properties: properties];
    let result = if png.is_null() { None } else {
        let encoded: *mut AnyObject = msg_send![png, base64EncodedStringWithOptions: 0usize];
        let bytes: *const std::ffi::c_char = msg_send![encoded, UTF8String];
        if bytes.is_null() { None } else {
            Some(format!("data:image/png;base64,{}", std::ffi::CStr::from_ptr(bytes).to_string_lossy()))
        }
    };
    let _: () = msg_send![bitmap, release];
    result
}
