use super::RnAppWindow;
use adw::prelude::*;
use gtk4::{PickFlags, gdk, glib, glib::translate::ToGlibPtr};
use std::{cell::Cell, rc::Rc, sync::OnceLock};
use tracing::warn;
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
    Graphics::{
        Dwm::{
            DWMNCRENDERINGPOLICY, DWMNCRP_DISABLED, DWMNCRP_USEWINDOWSTYLE,
            DWMWA_NCRENDERING_POLICY, DwmSetWindowAttribute,
        },
        Gdi::ScreenToClient,
    },
    System::LibraryLoader::{GetModuleHandleA, GetProcAddress},
    UI::{
        HiDpi::GetDpiForWindow,
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::{
            DefWindowProcW, GWL_STYLE, GetClientRect, GetWindowLongW, HTCAPTION, HTCLIENT,
            IsIconic, IsZoomed, MINMAXINFO, STYLESTRUCT, SWP_FRAMECHANGED, SWP_HIDEWINDOW,
            SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_NOZORDER,
            SWP_SHOWWINDOW, SetWindowLongW, WINDOWPOS, WM_CAPTURECHANGED, WM_ENTERSIZEMOVE,
            WM_GETMINMAXINFO, WM_NCACTIVATE, WM_NCCALCSIZE, WM_NCDESTROY, WM_NCHITTEST,
            WM_NCLBUTTONDBLCLK, WM_NCLBUTTONDOWN, WM_NCPAINT, WM_STYLECHANGING,
            WM_WINDOWPOSCHANGED, WM_WINDOWPOSCHANGING, WS_CAPTION, WS_MAXIMIZEBOX, WS_THICKFRAME,
            WVR_REDRAW,
        },
    },
};

const SNAP_STYLES: u32 = WS_CAPTION | WS_THICKFRAME | WS_MAXIMIZEBOX;
const GDK_RESIZE_FLAGS: u32 = SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOMOVE;
const GDK_FRAME_FLAGS: u32 = SWP_NOACTIVATE | SWP_NOZORDER | SWP_FRAMECHANGED | SWP_NOOWNERZORDER;

#[link(name = "gtk-4")]
unsafe extern "C" {
    fn gdk_win32_surface_get_handle(surface: *mut gdk::ffi::GdkSurface) -> HWND;
}

struct WindowState {
    window: glib::WeakRef<RnAppWindow>,
    native_move: Cell<Option<NativeMove>>,
    destroyed: Cell<bool>,
    snap_update_pending: Cell<bool>,
    decoration_before_snap: Cell<Option<WindowDecoration>>,
}

impl WindowState {
    fn is_moving(&self) -> bool {
        self.native_move.get().is_some()
    }
}

#[derive(Clone, Copy)]
struct NativeMove {
    added_styles: u32,
    entered: bool,
}

#[derive(Clone, Copy)]
struct WindowDecoration {
    enabled: bool,
    width: i32,
    height: i32,
}

pub(super) fn enable(window: &RnAppWindow) {
    if is_window_arranged().is_none() {
        return;
    }
    let Some(surface) = window.surface() else {
        return;
    };
    // SAFETY: realize has created the GDK surface on the window's GUI thread.
    let hwnd = unsafe { gdk_win32_surface_get_handle(surface.to_glib_none().0) };
    if hwnd.is_null() {
        return;
    }

    let state = Rc::new(WindowState {
        window: window.downgrade(),
        native_move: Cell::new(None),
        destroyed: Cell::new(false),
        snap_update_pending: Cell::new(false),
        decoration_before_snap: Cell::new(None),
    });
    let subclass_state = Box::into_raw(Box::new(Rc::clone(&state)));
    // SAFETY: the subclass owns the reference until WM_NCDESTROY.
    unsafe {
        if SetWindowSubclass(hwnd, Some(window_proc), 0, subclass_state as usize) == 0 {
            drop(Box::from_raw(subclass_state));
            warn!("Failed to enable Windows window snapping");
            return;
        }
    }

    if surface.is::<gdk::Toplevel>() {
        surface.connect_local("compute-size", true, move |values| {
            if state.destroyed.get()
                || (!state.is_moving()
                    && state.decoration_before_snap.get().is_none()
                    && !is_arranged(hwnd))
                || unsafe { IsIconic(hwnd) != 0 || IsZoomed(hwnd) != 0 }
            {
                return None;
            }
            let window = state.window.upgrade()?;
            let surface = window.surface()?;
            let (width, height) = client_size(hwnd, surface.scale())?;
            // GTK's default-size handler has already run. Use the current native
            // size here so a layout during the shell transition can't undo it.
            // SAFETY: compute-size supplies a mutable GdkToplevelSize, valid for
            // the duration of the signal. Borrow it directly from the GValue.
            unsafe {
                let size: *mut gdk::ffi::GdkToplevelSize =
                    glib::gobject_ffi::g_value_get_pointer(values[1].to_glib_none().0).cast();
                if size.is_null() {
                    return None;
                }
                gdk::ffi::gdk_toplevel_size_set_size(size, width, height);
                gdk::ffi::gdk_toplevel_size_set_min_size(
                    size,
                    window.width_request().min(width),
                    window.height_request().min(height),
                );
            }
            None
        });
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    subclass_id: usize,
    data: usize,
) -> LRESULT {
    // SAFETY: the subclass runs on the GTK thread, and Win32 owns the message payloads.
    unsafe {
        let state_ptr = data as *mut Rc<WindowState>;
        let state = Rc::clone(&*state_ptr);
        match message {
            WM_NCDESTROY => {
                state.destroyed.set(true);
                RemoveWindowSubclass(hwnd, Some(window_proc), subclass_id);
                drop(Box::from_raw(state_ptr));
            }
            WM_NCLBUTTONDOWN
                if wparam == HTCAPTION as WPARAM
                    && !state.is_moving()
                    && state.window.upgrade().is_some_and(|w| w.is_resizable()) =>
            {
                let was_snapped = is_arranged(hwnd) || state.decoration_before_snap.get().is_some();
                let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
                // A snapped window can be restored by the system without
                // enabling its native title bar.
                let move_styles = if was_snapped {
                    SNAP_STYLES & !WS_CAPTION
                } else {
                    SNAP_STYLES
                };
                let added_styles = move_styles & !style;
                state.native_move.set(Some(NativeMove {
                    added_styles,
                    entered: false,
                }));
                let suppress_frame = set_native_frame_policy(hwnd, DWMNCRP_DISABLED);
                if added_styles != 0 {
                    SetWindowLongW(hwnd, GWL_STYLE, (style | added_styles) as i32);
                }
                let result = DefSubclassProc(hwnd, message, wparam, lparam);
                if let Some(native_move) = state.native_move.take()
                    && !state.destroyed.get()
                {
                    if native_move.added_styles != 0 {
                        let current_style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
                        SetWindowLongW(
                            hwnd,
                            GWL_STYLE,
                            (current_style & !native_move.added_styles) as i32,
                        );
                    }
                    if suppress_frame {
                        set_native_frame_policy(hwnd, DWMNCRP_USEWINDOWSTYLE);
                    }
                    queue_snap_update(hwnd, &state);
                }
                return result;
            }
            WM_ENTERSIZEMOVE => {
                if let Some(mut native_move) = state.native_move.get() {
                    native_move.entered = true;
                    state.native_move.set(Some(native_move));
                }
            }
            WM_CAPTURECHANGED if lparam == 0 => {
                if let Some(mut native_move) = state.native_move.get()
                    && native_move.entered
                {
                    let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
                    let added_caption = WS_CAPTION & !style;
                    if added_caption != 0 {
                        // Let Windows animate a snap on release while keeping
                        // the native caption disabled during the drag.
                        native_move.added_styles |= added_caption;
                        state.native_move.set(Some(native_move));
                        SetWindowLongW(hwnd, GWL_STYLE, (style | added_caption) as i32);
                    }
                }
            }
            WM_NCCALCSIZE if state.is_moving() => {
                if wparam != 0 && state.decoration_before_snap.get().is_some() {
                    return WVR_REDRAW as LRESULT;
                }
                // Preserve the client image for the compositor's transition.
                return 0;
            }
            WM_NCPAINT if state.is_moving() => return 0,
            WM_NCACTIVATE if state.is_moving() && IsIconic(hwnd) == 0 => {
                // Update activation without drawing the temporary native caption.
                return DefSubclassProc(hwnd, message, wparam, -1);
            }
            WM_STYLECHANGING if state.is_moving() && wparam as i32 == GWL_STYLE => {
                let style = &mut *(lparam as *mut STYLESTRUCT);
                if style.styleNew == style.styleOld & !SNAP_STYLES {
                    style.styleNew = style.styleOld;
                }
            }
            WM_WINDOWPOSCHANGING if state.is_moving() => {
                let position = &mut *(lparam as *mut WINDOWPOS);
                // GDK can update its frame and preferred size while painting in
                // the move loop. Windows owns the actual bounds until the drop.
                match position.flags {
                    GDK_RESIZE_FLAGS => position.flags |= SWP_NOSIZE,
                    GDK_FRAME_FLAGS => {
                        // The GTK frame is already included in the client area.
                        // Avoid recalculating the native frame while dragging it.
                        position.flags =
                            (position.flags & !SWP_FRAMECHANGED) | SWP_NOSIZE | SWP_NOMOVE;
                    }
                    _ => {}
                }
            }
            WM_GETMINMAXINFO if state.is_moving() => {
                let result = DefSubclassProc(hwnd, message, wparam, lparam);
                let dpi = GetDpiForWindow(hwnd);
                if let Some(window) = state.window.upgrade().filter(|_| dpi != 0) {
                    // A snap zone only needs to fit the window content. GTK's
                    // normal shadow is removed once Windows arranges the window.
                    let info = &mut *(lparam as *mut MINMAXINFO);
                    let scale = f64::from(dpi) / 96.0;
                    info.ptMinTrackSize.x = info
                        .ptMinTrackSize
                        .x
                        .min((f64::from(window.width_request()) * scale).ceil() as i32);
                    info.ptMinTrackSize.y = info
                        .ptMinTrackSize
                        .y
                        .min((f64::from(window.height_request()) * scale).ceil() as i32);
                }
                return result;
            }
            WM_WINDOWPOSCHANGED => {
                queue_snap_update(hwnd, &state);
                let position = &*(lparam as *const WINDOWPOS);
                let move_only = SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER;
                if state.is_moving()
                    && position.flags & move_only == move_only
                    && position.flags
                        & (SWP_NOMOVE | SWP_FRAMECHANGED | SWP_SHOWWINDOW | SWP_HIDEWINDOW)
                        == 0
                {
                    // The compositor already moved the window. GDK only needs
                    // to recompute layout when the client area changes size.
                    return DefWindowProcW(hwnd, message, wparam, lparam);
                }
            }
            WM_NCLBUTTONDBLCLK if wparam == HTCAPTION as WPARAM => {
                if let Some(window) = state.window.upgrade() {
                    let action = window
                        .settings()
                        .property::<Option<String>>("gtk-titlebar-double-click");
                    match action.as_deref() {
                        Some(action) if action.starts_with("toggle-maximize") => {
                            let _ = WidgetExt::activate_action(
                                &window,
                                "window.toggle-maximized",
                                None,
                            );
                        }
                        Some("minimize") => window.minimize(),
                        _ => {}
                    }
                }
                return 0;
            }
            WM_NCHITTEST => {
                let window = state.window.upgrade();
                let result = DefSubclassProc(hwnd, message, wparam, lparam);
                if result == HTCLIENT as LRESULT
                    && window.is_some_and(|window| is_caption(&window, hwnd, lparam))
                {
                    return HTCAPTION as LRESULT;
                }
                return result;
            }
            _ => {}
        }
        DefSubclassProc(hwnd, message, wparam, lparam)
    }
}

fn set_native_frame_policy(hwnd: HWND, policy: DWMNCRENDERINGPOLICY) -> bool {
    // SAFETY: the GUI thread owns hwnd and the attribute takes one policy value.
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_NCRENDERING_POLICY as u32,
            (&raw const policy).cast(),
            std::mem::size_of_val(&policy) as u32,
        ) >= 0
    }
}

type IsWindowArranged = unsafe extern "system" fn(HWND) -> windows_sys::core::BOOL;

fn is_window_arranged() -> Option<IsWindowArranged> {
    static API: OnceLock<Option<IsWindowArranged>> = OnceLock::new();
    // SAFETY: User32 is already loaded, and the optional export uses the signature above.
    *API.get_or_init(|| unsafe {
        let user32 = GetModuleHandleA(c"user32.dll".as_ptr().cast());
        if user32.is_null() {
            return None;
        }
        GetProcAddress(user32, c"IsWindowArranged".as_ptr().cast())
            .map(|address| std::mem::transmute::<_, IsWindowArranged>(address))
    })
}

fn is_arranged(hwnd: HWND) -> bool {
    // SAFETY: the caller uses a live window on its GUI thread.
    is_window_arranged().is_some_and(|query| unsafe { query(hwnd) } != 0)
}

fn queue_snap_update(hwnd: HWND, state: &Rc<WindowState>) {
    if state.destroyed.get()
        || (state.is_moving()
            && (state.decoration_before_snap.get().is_none() || is_arranged(hwnd)))
        || state.snap_update_pending.replace(true)
    {
        return;
    }

    let state = Rc::clone(state);
    // Apply the native bounds before GTK calculates its next frame.
    glib::idle_add_local_full(glib::Priority::HIGH_IDLE, move || {
        update_snap_layout(hwnd, &state);
        glib::ControlFlow::Break
    });
}

fn update_snap_layout(hwnd: HWND, state: &WindowState) {
    state.snap_update_pending.set(false);
    // SAFETY: the callback runs on the window's GUI thread.
    if state.destroyed.get() || unsafe { IsIconic(hwnd) } != 0 {
        return;
    }
    let Some(window) = state.window.upgrade() else {
        return;
    };
    let Some(surface) = window.surface() else {
        return;
    };

    if is_arranged(hwnd) {
        if !state.is_moving() && state.decoration_before_snap.get().is_none() {
            // The Rnote header bar is part of the application's content.
            state.decoration_before_snap.set(Some(WindowDecoration {
                enabled: window.is_decorated(),
                width: (surface.width() - window.width()).max(0),
                height: (surface.height() - window.height()).max(0),
            }));
            window.set_decorated(false);
        }
    } else if let Some(decorated) = state.decoration_before_snap.get() {
        // Read the restored bounds while the native size override is active.
        let restored_size = client_size(hwnd, surface.scale());
        if unsafe { IsZoomed(hwnd) } == 0
            && !window.is_fullscreen()
            && let Some((width, height)) = restored_size
        {
            window.set_default_size(
                (width - decorated.width).max(1),
                (height - decorated.height).max(1),
            );
        }
        window.set_decorated(decorated.enabled);
        surface.queue_render();
        state.decoration_before_snap.set(None);
    }
}

fn client_size(hwnd: HWND, scale: f64) -> Option<(i32, i32)> {
    let mut rect = RECT::default();
    // SAFETY: the window is still alive on this GUI thread and rect is writable.
    if unsafe { GetClientRect(hwnd, &mut rect) } == 0 {
        return None;
    }
    let width = (f64::from(rect.right - rect.left) / scale).ceil() as i32;
    let height = (f64::from(rect.bottom - rect.top) / scale).ceil() as i32;
    (width > 0 && height > 0).then_some((width, height))
}

fn is_caption(window: &RnAppWindow, hwnd: HWND, lparam: LPARAM) -> bool {
    if window.is_fullscreen() || AdwApplicationWindowExt::visible_dialog(window).is_some() {
        return false;
    }
    let Some(surface) = window.surface() else {
        return false;
    };
    let mut point = POINT {
        x: i32::from(lparam as i16),
        y: i32::from((lparam >> 16) as i16),
    };
    // SAFETY: Win32 supplied the window handle and the point is writable.
    if unsafe { ScreenToClient(hwnd, &mut point) } == 0 {
        return false;
    }
    let (offset_x, offset_y) = window.surface_transform();
    let mut hit = window.pick(
        f64::from(point.x) / surface.scale() - offset_x,
        f64::from(point.y) / surface.scale() - offset_y,
        PickFlags::DEFAULT,
    );
    while let Some(widget) = hit {
        if widget.is::<gtk4::WindowHandle>() {
            return true;
        }
        if widget.is_limit_events()
            || widget.is_focusable()
            || widget.is::<gtk4::Button>()
            || widget.is::<gtk4::MenuButton>()
            || widget.is::<gtk4::WindowControls>()
            || widget.is::<gtk4::Popover>()
        {
            return false;
        }
        hit = widget.parent();
    }
    false
}
