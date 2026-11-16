//! Native context menus retain system symbol images instead of bitmap copies.
//! This desktop-only command is not part of the provider or remote-chat APIs.
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub struct ContextItem {
    id: String,
    label: String,
    icon: Option<String>,
    #[serde(default)]
    disabled: bool,
    #[serde(default)]
    separator_before: bool,
    items: Option<Vec<ContextItem>>,
}

fn validate(items: &[ContextItem], x: f64, y: f64) -> Result<(), String> {
    fn visit(items: &[ContextItem], depth: usize, count: &mut usize) -> Result<(), String> {
        if depth > 8 {
            return Err("The context menu is too deeply nested.".into());
        }
        for item in items {
            *count += 1;
            // A supported 512-variant model also needs parent/action entries.
            if *count > 1024
                || item.id.is_empty()
                || item.id.len() > 512
                || item.label.len() > 2048
                || item.id.chars().any(char::is_control)
            {
                return Err("The context menu contains an invalid item.".into());
            }
            if let Some(children) = &item.items {
                visit(children, depth + 1, count)?;
            }
        }
        Ok(())
    }
    if !x.is_finite() || !y.is_finite() || x.abs() > 65536.0 || y.abs() > 65536.0 {
        return Err("The context menu position is invalid.".into());
    }
    visit(items, 0, &mut 0)
}

#[tauri::command]
pub async fn show_system_context_menu(
    window: tauri::WebviewWindow,
    items: Vec<ContextItem>,
    x: f64,
    y: f64,
    viewport_width: Option<f64>,
    viewport_height: Option<f64>,
) -> Result<Option<String>, String> {
    validate(&items, x, y)?;
    for size in [viewport_width, viewport_height].into_iter().flatten() {
        if !size.is_finite() || !(1.0..=65536.0).contains(&size) {
            return Err("The context menu viewport is invalid.".into());
        }
    }
    #[cfg(target_os = "macos")]
    {
        let (send, receive) = tokio::sync::oneshot::channel();
        let owner = window.clone();
        window
            .run_on_main_thread(move || {
                let _ = send.send(macos::popup(
                    &owner,
                    &items,
                    x,
                    y,
                    viewport_width,
                    viewport_height,
                ));
            })
            .map_err(|error| error.to_string())?;
        receive
            .await
            .map_err(|_| "The context menu was interrupted.".to_string())?
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (window, items);
        Err("System-symbol context menus are available on macOS.".into())
    }
}

#[cfg(target_os = "macos")]
pub(crate) mod macos {
    use super::ContextItem;
    use objc2::rc::Retained;
    use objc2::{define_class, msg_send, sel, ClassType, DefinedClass, MainThreadOnly};
    use objc2_app_kit::{NSImage, NSMenu, NSMenuItem, NSView};
    use objc2_foundation::{
        MainThreadMarker, NSCopying, NSObject, NSObjectProtocol, NSPoint, NSSize, NSString,
    };
    use std::cell::RefCell;

    #[derive(Default)]
    struct Selection {
        selected: RefCell<Option<usize>>,
    }
    define_class!(
        #[unsafe(super = NSObject)]
        #[name = "HStudioContextMenuTarget"]
        #[thread_kind = MainThreadOnly]
        #[ivars = Selection]
        struct MenuTarget;
        unsafe impl NSObjectProtocol for MenuTarget {}
        impl MenuTarget {
            #[unsafe(method(selectContextItem:))]
            fn select(&self, sender: &NSMenuItem) {
                if sender.isEnabled() && sender.submenu().is_none() {
                    if let Ok(index) = usize::try_from(sender.tag()) { self.ivars().selected.replace(Some(index)); }
                }
            }
        }
    );
    impl MenuTarget {
        fn new(mtm: MainThreadMarker) -> Retained<Self> {
            let this = Self::alloc(mtm).set_ivars(Selection::default());
            // SAFETY: NSObject's initializer has the declared signature.
            unsafe { msg_send![super(this), init] }
        }
    }
    thread_local! { static TRACKING: RefCell<Option<Retained<NSMenu>>> = const { RefCell::new(None) }; }

    // Semantic names are local UI tokens. No symbol/file name is supplied by a
    // model, downloaded package or arbitrary URL.
    fn symbol(icon: &str) -> Option<(&'static str, &'static str)> {
        Some(match icon {
            "close" => ("xmark", "NSStopProgressFreestandingTemplate"),
            "trash" => ("trash", "NSTrashEmpty"),
            "edit" => ("pencil", "NSActionTemplate"),
            "folder" | "folderOpen" => ("folder", "NSFolder"),
            "plus" => ("plus", "NSAddTemplate"),
            "check" => ("checkmark", "NSMenuOnStateTemplate"),
            "disabled" => ("nosign", "NSRemoveTemplate"),
            "settings" => ("gearshape", "NSActionTemplate"),
            "download" => ("arrow.down.to.line", "NSGoDownTemplate"),
            "upload" => ("arrow.up.to.line", "NSGoUpTemplate"),
            "copy" => ("doc.on.doc", "NSMultipleDocuments"),
            "file" => ("doc", "NSMultipleDocuments"),
            "attachment" => ("paperclip", "NSPaperClip"),
            "info" | "help" => ("info.circle", "NSInfo"),
            "external" => ("arrow.up.right.square", "NSFollowLinkFreestandingTemplate"),
            "arrowLeft" => ("arrow.left", "NSGoLeftTemplate"),
            "arrowRight" => ("arrow.right", "NSGoRightTemplate"),
            "compose" => ("square.and.pencil", "NSActionTemplate"),
            "plug" => ("powerplug", "NSActionTemplate"),
            "layers" => ("square.stack.3d.up", "NSMultipleDocuments"),
            "model" => ("cube", "NSMultipleDocuments"),
            "apiProfile" => ("slider.horizontal.3", "NSActionTemplate"),
            "search" => ("magnifyingglass", "NSQuickLookTemplate"),
            "refresh" => ("arrow.clockwise", "NSRefreshTemplate"),
            _ => return None,
        })
    }
    pub(crate) fn system_icon(icon: &str) -> Option<Retained<NSImage>> {
        let (symbol, legacy) = symbol(icon)?;
        // SF Symbols were introduced after some WebKit/macOS baselines. Keep a
        // real named NSImage fallback instead of baking the glyph into pixels.
        let supports: bool = unsafe {
            msg_send![NSImage::class(), respondsToSelector: sel!(imageWithSystemSymbolName:accessibilityDescription:)]
        };
        let image = if supports {
            NSImage::imageWithSystemSymbolName_accessibilityDescription(
                &NSString::from_str(symbol),
                None,
            )
        } else {
            None
        }
        .or_else(|| NSImage::imageNamed(&NSString::from_str(legacy)))?
        .copy();
        image.setTemplate(true);
        image.setSize(NSSize::new(18.0, 18.0));
        Some(image)
    }
    fn menu(
        items: &[ContextItem],
        target: &MenuTarget,
        ids: &mut Vec<String>,
        inherited_disabled: bool,
        mtm: MainThreadMarker,
    ) -> Retained<NSMenu> {
        let menu = NSMenu::initWithTitle(NSMenu::alloc(mtm), &NSString::from_str(""));
        menu.setAutoenablesItems(false);
        for (position, entry) in items.iter().enumerate() {
            if position > 0 && entry.separator_before {
                menu.addItem(&NSMenuItem::separatorItem(mtm));
            }
            let label = entry.label.replace(['\n', '\r'], " ");
            // SAFETY: The target class declares precisely this action selector.
            let item = unsafe {
                NSMenuItem::initWithTitle_action_keyEquivalent(
                    NSMenuItem::alloc(mtm),
                    &NSString::from_str(&label),
                    Some(sel!(selectContextItem:)),
                    &NSString::from_str(""),
                )
            };
            item.setEnabled(!entry.disabled && !inherited_disabled);
            item.setTag(ids.len() as isize);
            ids.push(entry.id.clone());
            // SAFETY: target remains retained until the popup's modal tracking
            // finishes; no NSMenuItem outlives its menu during this function.
            unsafe {
                item.setTarget(Some(target));
            }
            if let Some(image) = entry.icon.as_deref().and_then(system_icon) {
                item.setImage(Some(&image));
            }
            if let Some(children) = &entry.items {
                let submenu = self::menu(
                    children,
                    target,
                    ids,
                    inherited_disabled || entry.disabled,
                    mtm,
                );
                submenu.setTitle(&NSString::from_str(&label));
                item.setSubmenu(Some(&submenu));
            }
            menu.addItem(&item);
        }
        menu
    }
    pub(crate) fn popup(
        window: &tauri::WebviewWindow,
        items: &[ContextItem],
        x: f64,
        y: f64,
        viewport_width: Option<f64>,
        viewport_height: Option<f64>,
    ) -> Result<Option<String>, String> {
        let mtm = MainThreadMarker::new().ok_or("Native menus must run on the main thread.")?;
        let pointer = window.ns_view().map_err(|error| error.to_string())?;
        // SAFETY: Tauri owns the content view and this closure runs on its main
        // thread; the borrowed pointer is not retained after popup completion.
        let view = unsafe { &*pointer.cast::<NSView>() };
        let bounds = view.bounds();
        let (x, y) = super::view_point(
            x,
            y,
            bounds.size.width,
            bounds.size.height,
            viewport_width.unwrap_or(bounds.size.width),
            viewport_height.unwrap_or(bounds.size.height),
            view.isFlipped(),
        )?;
        let location = NSPoint::new(bounds.origin.x + x, bounds.origin.y + y);
        let target = MenuTarget::new(mtm);
        let mut ids = Vec::new();
        let menu = menu(items, &target, &mut ids, false, mtm);
        TRACKING.with(|tracking| {
            if let Some(previous) = tracking.replace(Some(menu.clone())) {
                previous.cancelTracking();
            }
        });
        menu.popUpMenuPositioningItem_atLocation_inView(None, location, Some(view));
        TRACKING.with(|tracking| {
            if tracking
                .borrow()
                .as_ref()
                .is_some_and(|value| std::ptr::eq(&**value, &*menu))
            {
                tracking.take();
            }
        });
        let selected = *target.ivars().selected.borrow();
        Ok(selected.and_then(|index| ids.get(index).cloned()))
    }
}

#[cfg(any(target_os = "macos", test))]
fn view_point(
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    viewport_width: f64,
    viewport_height: f64,
    flipped: bool,
) -> Result<(f64, f64), String> {
    if ![width, height, viewport_width, viewport_height]
        .iter()
        .all(|value| value.is_finite() && *value > 0.0)
    {
        return Err("The native context menu view is unavailable.".into());
    }
    let x = x * width / viewport_width;
    let y = y * height / viewport_height;
    Ok((x, if flipped { y } else { height - y }))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn item() -> ContextItem {
        ContextItem {
            id: "edit".into(),
            label: "Design & code".into(),
            icon: Some("edit".into()),
            disabled: false,
            separator_before: false,
            items: None,
        }
    }
    #[test]
    fn native_menu_bounds_preserve_plain_labels_and_reject_invalid_coordinates() {
        assert!(validate(&[item()], 10.0, 20.0).is_ok());
        assert!(validate(&[], f64::NAN, 1.0).is_err());
        assert!(validate(&[], 1.0, f64::INFINITY).is_err());
        assert!(validate(&[], 1e9, 1.0).is_err());
        let supported_variants: Vec<_> = (0..516).map(|_| item()).collect();
        assert!(validate(&supported_variants, 0.0, 0.0).is_ok());
        let entries: Vec<_> = (0..1025).map(|_| item()).collect();
        assert!(validate(&entries, 0.0, 0.0).is_err());
        let mut nested = item();
        for _ in 0..10 {
            nested = ContextItem {
                items: Some(vec![nested]),
                ..item()
            };
        }
        assert!(validate(&[nested], 0.0, 0.0).is_err());
    }
    #[test]
    fn native_menu_position_uses_view_orientation_and_css_zoom_not_retina_pixels() {
        assert_eq!(
            view_point(100.0, 80.0, 1200.0, 900.0, 1200.0, 900.0, false).unwrap(),
            (100.0, 820.0)
        );
        assert_eq!(
            view_point(100.0, 80.0, 1200.0, 900.0, 1200.0, 900.0, true).unwrap(),
            (100.0, 80.0)
        );
        assert_eq!(
            view_point(100.0, 80.0, 1200.0, 900.0, 600.0, 450.0, true).unwrap(),
            (200.0, 160.0)
        );
        assert!(view_point(0.0, 0.0, 0.0, 900.0, 1200.0, 900.0, true).is_err());
    }
}
