mod bindings;
mod dialog;
mod install;
mod registry;

use crate::RnApp;
use gtk4::{gdk, prelude::*};

pub(crate) use dialog::open as open_dialog;
pub(crate) use install::ACCEL_INSTALLER;
pub(crate) use registry::Accel;

/// Loads user overrides and installs all accelerators, call once at startup
pub(crate) fn init(app: &RnApp) {
    bindings::OVERRIDES.hydrate(app);
    ACCEL_INSTALLER.apply_all(app);
    app.connect_active_window_notify(|app| ACCEL_INSTALLER.refresh(app));
}

/// Whether `key` and `modifiers` are bound to `id`
pub(crate) fn matches(id: &str, key: gdk::Key, modifiers: gdk::ModifierType) -> bool {
    debug_assert!(
        registry::keys_find(id).is_some(),
        "unknown shortcut id `{id}`"
    );
    let Some(accel) = Accel::from_event(key, modifiers) else {
        return false;
    };
    ACCEL_INSTALLER.allows(&accel) && bindings::OVERRIDES.is_bound_to(id, &accel)
}
