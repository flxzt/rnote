use super::bindings::OVERRIDES;
use super::registry::{Accel, Dispatch, Key, keys};
use crate::{RnApp, RnAppWindow};
use gtk4::prelude::*;
use std::sync::atomic::{AtomicBool, Ordering};

/// Installed accelerators for app actions
pub(crate) struct AccelInstaller {
    character_accels_suppressed: AtomicBool,
}

impl AccelInstaller {
    const fn new() -> Self {
        Self {
            character_accels_suppressed: AtomicBool::new(false),
        }
    }

    /// Recomputes whether the active window suppresses character accelerators and reinstalls accelerators when necessary
    pub(crate) fn refresh(&self, app: &RnApp) {
        let is_suppressed = app
            .active_window()
            .and_downcast::<RnAppWindow>()
            .is_some_and(|window| window.suppresses_character_accels());

        if self
            .character_accels_suppressed
            .swap(is_suppressed, Ordering::Relaxed)
            != is_suppressed
        {
            self.apply_all(app);
        }
    }

    pub(super) fn apply_all(&self, app: &RnApp) {
        for key in keys() {
            self.apply(app, key);
        }
    }

    pub(super) fn apply(&self, app: &RnApp, key: &Key) {
        if !key.visible() {
            return;
        }
        if let Dispatch::Action(action) = key.dispatch {
            let accels = OVERRIDES
                .accels(key.id)
                .into_iter()
                .filter(|accel| self.allows(accel))
                .map(|accel| accel.to_string())
                .collect::<Vec<_>>();

            let accel_refs = accels.iter().map(String::as_str).collect::<Vec<_>>();
            app.set_accels_for_action(action, &accel_refs);
        }
    }

    /// Keeps back character accelerators while they are suppressed
    pub(super) fn allows(&self, accel: &Accel) -> bool {
        !self.character_accels_suppressed.load(Ordering::Relaxed) || !accel.types_character()
    }
}

pub(crate) static ACCEL_INSTALLER: AccelInstaller = AccelInstaller::new();
