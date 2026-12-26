use super::perch::{ZOrderWindow, RECT};
use core_foundation::{
    base::{CFType, TCFType},
    dictionary::CFDictionary,
    number::CFNumber,
    string::CFStringRef,
};
use core_graphics::{
    event::{CGEvent, CGMouseButton},
    event_source::{CGEventSource, CGEventSourceStateID},
    geometry::CGRect,
    window::*,
};
use tauri::{LogicalPosition, WebviewWindow};

// Quartz reports global coordinates in points, including on non-Retina external
// screens. Tauri's cursor_position uses the primary display's physical scale.
pub(super) fn cursor() -> Option<LogicalPosition<f64>> {
    let source = CGEventSource::new(CGEventSourceStateID::CombinedSessionState).ok()?;
    let point = CGEvent::new(source).ok()?.location();
    Some(LogicalPosition::new(point.x, point.y))
}

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGEventSourceButtonState(state: CGEventSourceStateID, button: CGMouseButton) -> bool;
}

pub(super) async fn drag(window: WebviewWindow) -> Option<(i32, i32)> {
    let start = cursor()?;
    let origin = window
        .outer_position()
        .ok()?
        .to_logical::<f64>(window.scale_factor().ok()?);
    let mut last = start;
    // Poll only the left button during a grab. No event tap or input injection.
    while unsafe {
        CGEventSourceButtonState(
            CGEventSourceStateID::CombinedSessionState,
            CGMouseButton::Left,
        )
    } {
        let current = cursor()?;
        if current != last {
            window
                .set_position(LogicalPosition::new(
                    origin.x + current.x - start.x,
                    origin.y + current.y - start.y,
                ))
                .ok()?;
            last = current;
        }
        tokio::time::sleep(std::time::Duration::from_millis(8)).await;
    }
    window.outer_position().ok().map(|pos| (pos.x, pos.y))
}

// CGWindowListCopyWindowInfo returns retained CF dictionaries front to back.
// Only read geometry and numeric metadata. No screenshots or window titles.
pub(super) fn visible_windows(scale: f64) -> Option<Vec<ZOrderWindow>> {
    let list = copy_window_info(
        kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements,
        kCGNullWindowID,
    )?;
    let mut windows = Vec::new();
    for item in list.iter() {
        // The array owns each borrowed dictionary for the duration of the loop.
        let dict: CFDictionary = unsafe { CFDictionary::wrap_under_get_rule((*item).cast()) };
        let value = |key: CFStringRef| {
            let raw = dict.find(key.cast::<std::ffi::c_void>())?;
            Some(unsafe { CFType::wrap_under_get_rule(*raw) })
        };
        let number = |key| value(key)?.downcast_into::<CFNumber>();
        // The framework exports these keys as immutable CFString globals.
        let (pid, layer, alpha, id, bounds) = unsafe {
            (
                kCGWindowOwnerPID,
                kCGWindowLayer,
                kCGWindowAlpha,
                kCGWindowNumber,
                kCGWindowBounds,
            )
        };
        let Some(owner) = number(pid).and_then(|n| n.to_i64()) else {
            continue;
        };
        let Some(level) = number(layer).and_then(|n| n.to_i32()) else {
            continue;
        };
        if owner == i64::from(std::process::id())
            || level < 0
            || number(alpha).and_then(|n| n.to_f64()) == Some(0.0)
        {
            continue;
        }
        let Some(hwnd) = number(id).and_then(|n| n.to_i64()) else {
            continue;
        };
        let Some(rect) = value(bounds)
            .and_then(|v| v.downcast_into::<CFDictionary>())
            .and_then(|d| CGRect::from_dict_representation(&d))
        else {
            continue;
        };
        if hwnd <= 0 || rect.size.width <= 1. || rect.size.height <= 1. {
            continue;
        }
        let px = |point: f64| (point * scale).round() as i32;
        windows.push(ZOrderWindow {
            hwnd: hwnd as u64,
            title: String::new(),
            rect: RECT {
                left: px(rect.origin.x),
                top: px(rect.origin.y),
                right: px(rect.origin.x + rect.size.width),
                bottom: px(rect.origin.y + rect.size.height),
            },
            // Floating panels can obscure a seat but are never targets.
            is_zoomed: level != 0,
        });
    }
    Some(windows)
}
