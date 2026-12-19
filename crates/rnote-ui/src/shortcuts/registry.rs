use crate::config;
use gettextrs::gettext;
use gtk4::gdk;
use once_cell::sync::Lazy;
use std::fmt;
use tracing::warn;

/// Shortcut sections in display order
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum Section {
    General,
    Navigation,
    View,
    Document,
    Drawing,
    MouseGestures,
    TouchGestures,
}

impl Section {
    pub(crate) const ALL: [Section; 7] = [
        Self::General,
        Self::Navigation,
        Self::View,
        Self::Document,
        Self::Drawing,
        Self::MouseGestures,
        Self::TouchGestures,
    ];

    pub(crate) fn title(self) -> String {
        match self {
            Self::General => gettext("General"),
            Self::Navigation => gettext("Navigation"),
            Self::View => gettext("View"),
            Self::Document => gettext("Document"),
            Self::Drawing => gettext("Drawing"),
            Self::MouseGestures => gettext("Mouse Gestures"),
            Self::TouchGestures => gettext("Touch Gestures"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Accel {
    key: gdk::Key,
    modifiers: gdk::ModifierType,
}

impl Accel {
    pub(super) fn parse(value: &str) -> Option<Self> {
        gtk4::accelerator_parse(value).map(|(key, modifiers)| Self { key, modifiers })
    }

    /// On failure, returns the first failing value as the error
    pub(super) fn parse_iter<'a>(
        values: impl IntoIterator<Item = &'a str>,
    ) -> Result<Vec<Self>, &'a str> {
        values
            .into_iter()
            .map(|value| Self::parse(value).ok_or(value))
            .collect()
    }

    pub(super) fn from_event(key: gdk::Key, modifiers: gdk::ModifierType) -> Option<Self> {
        let modifiers = modifiers & gtk4::accelerator_get_default_mod_mask();
        gtk4::accelerator_valid(key, modifiers).then_some(Self { key, modifiers })
    }

    pub(crate) fn label(self) -> String {
        gtk4::accelerator_get_label(self.key, self.modifiers).to_string()
    }

    pub(crate) fn types_character(self) -> bool {
        self.modifiers
            .difference(gdk::ModifierType::SHIFT_MASK)
            .is_empty()
            && self.key.to_unicode().is_some()
    }
}

impl fmt::Display for Accel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", gtk4::accelerator_name(self.key, self.modifiers))
    }
}

#[derive(Copy, Clone, Debug)]
pub(crate) enum Dispatch {
    /// GTK detailed action (name)
    Action(&'static str),
    /// Checked in code
    Code,
}

/// Rebindable keyboard shortcut
#[derive(Debug)]
pub(crate) struct Key {
    /// ID and settings key of the user override
    pub id: &'static str,
    pub title: String,
    pub section: Section,
    pub dispatch: Dispatch,
    pub defaults: Vec<Accel>,
    pub hint: Option<String>,
    /// Only registered and shown in devel builds
    pub devel: bool,
}

impl Key {
    pub(crate) fn visible(&self) -> bool {
        !self.devel || config::PROFILE == "devel"
    }
}

/// Display only gesture that cannot be rebound
#[derive(Debug)]
pub(crate) struct Gesture {
    pub title: String,
    pub section: Section,
    /// Modifiers held during the gesture
    pub modifiers: Option<Accel>,
    pub hint: Option<String>,
    pub icon: &'static str,
}

#[derive(Debug)]
pub(crate) enum Shortcut {
    Key(Key),
    Gesture(Gesture),
}

impl Shortcut {
    /// Shortcut that triggers a GTK detailed action (`action`)
    fn action(
        id: &'static str,
        title: String,
        section: Section,
        action: &'static str,
        defaults: &'static [&'static str],
    ) -> Self {
        Self::Key(Key {
            id,
            title,
            section,
            dispatch: Dispatch::Action(action),
            defaults: Accel::parse_iter(defaults.iter().copied()).unwrap_or_else(|accel| {
                panic!("shortcut `{id}` has unparseable default accel `{accel}`")
            }),
            hint: None,
            devel: false,
        })
    }

    /// Shortcut matched in code
    fn code(
        id: &'static str,
        title: String,
        section: Section,
        defaults: &'static [&'static str],
    ) -> Self {
        Self::Key(Key {
            id,
            title,
            section,
            dispatch: Dispatch::Code,
            defaults: Accel::parse_iter(defaults.iter().copied()).unwrap_or_else(|accel| {
                panic!("shortcut `{id}` has unparseable default accel `{accel}`")
            }),
            hint: None,
            devel: false,
        })
    }

    fn hint(mut self, hint: String) -> Self {
        match &mut self {
            Self::Key(key) => key.hint = Some(hint),
            Self::Gesture(gesture) => gesture.hint = Some(hint),
        }
        self
    }

    fn devel_only(mut self) -> Self {
        if let Self::Key(key) = &mut self {
            key.devel = true;
        }
        self
    }

    /// Display only gesture that cannot be rebound
    fn gesture(
        title: String,
        section: Section,
        modifiers: Option<&'static str>,
        icon: &'static str,
    ) -> Self {
        let modifiers = modifiers.and_then(|modifiers| {
            let accel = Accel::parse(modifiers);
            if accel.is_none() {
                warn!(
                    "gesture entry `{}` has unparseable modifiers `{}`",
                    title, modifiers
                );
            }
            accel
        });

        Self::Gesture(Gesture {
            title,
            section,
            modifiers,
            hint: None,
            icon,
        })
    }

    pub(crate) fn key(&self) -> Option<&Key> {
        match self {
            Self::Key(key) => Some(key),
            Self::Gesture(_) => None,
        }
    }

    pub(crate) fn section(&self) -> Section {
        match self {
            Self::Key(key) => key.section,
            Self::Gesture(gesture) => gesture.section,
        }
    }

    pub(crate) fn visible(&self) -> bool {
        match self {
            Self::Key(key) => key.visible(),
            Self::Gesture(_) => true,
        }
    }
}

/// All shortcuts in display order
pub(crate) static SHORTCUTS: Lazy<Vec<Shortcut>> = Lazy::new(|| {
    vec![
        // General
        Shortcut::action(
            "show-shortcuts",
            gettext("Show Keyboard Shortcuts"),
            Section::General,
            "win.keyboard-shortcuts",
            &["<Ctrl>question"],
        ),
        Shortcut::action(
            "new-window",
            gettext("New Window"),
            Section::General,
            "app.new-window",
            &["<Ctrl>n"],
        ),
        Shortcut::action(
            "new-tab",
            gettext("New Tab"),
            Section::General,
            "win.new-tab",
            &["<Ctrl>t"],
        ),
        Shortcut::action(
            "close-tab",
            gettext("Close the Active Tab"),
            Section::General,
            "win.active-tab-close",
            &["<Ctrl>w"],
        ),
        Shortcut::action(
            "quit",
            gettext("Quit the Application"),
            Section::General,
            "app.quit",
            &["<Ctrl>q"],
        ),
        Shortcut::action(
            "toggle-overview",
            gettext("Toggle Tabs Overview"),
            Section::General,
            "win.toggle-overview",
            &["<Ctrl><Shift>o"],
        ),
        Shortcut::action(
            "open-canvas-menu",
            gettext("Open the Canvas-Menu"),
            Section::General,
            "win.open-canvasmenu",
            &["F9"],
        ),
        Shortcut::action(
            "open-app-menu",
            gettext("Open the App-Menu"),
            Section::General,
            "win.open-appmenu",
            &["F10"],
        ),
        Shortcut::action(
            "fullscreen",
            gettext("Toggle Fullscreen"),
            Section::General,
            "win.fullscreen",
            &["F11"],
        ),
        Shortcut::action(
            "visual-debug",
            gettext("Visual Debug"),
            Section::General,
            "win.visual-debug",
            &["<Ctrl><Shift>v"],
        )
        .devel_only(),
        // Navigation
        Shortcut::action(
            "pen-style-brush",
            gettext("Switch to the 'Brush'"),
            Section::Navigation,
            "win.pen-style::brush",
            &["<Ctrl>1", "<Ctrl>KP_1"],
        ),
        Shortcut::action(
            "pen-style-shaper",
            gettext("Switch to the 'Shaper'"),
            Section::Navigation,
            "win.pen-style::shaper",
            &["<Ctrl>2", "<Ctrl>KP_2"],
        ),
        Shortcut::action(
            "pen-style-typewriter",
            gettext("Switch to the 'Typewriter'"),
            Section::Navigation,
            "win.pen-style::typewriter",
            &["<Ctrl>3", "<Ctrl>KP_3"],
        ),
        Shortcut::action(
            "pen-style-eraser",
            gettext("Switch to the 'Eraser'"),
            Section::Navigation,
            "win.pen-style::eraser",
            &["<Ctrl>4", "<Ctrl>KP_4"],
        ),
        Shortcut::action(
            "pen-style-selector",
            gettext("Switch to the 'Selector'"),
            Section::Navigation,
            "win.pen-style::selector",
            &["<Ctrl>5", "<Ctrl>KP_5"],
        ),
        Shortcut::action(
            "pen-style-tools",
            gettext("Switch to the 'Tools'"),
            Section::Navigation,
            "win.pen-style::tools",
            &["<Ctrl>6", "<Ctrl>KP_6"],
        ),
        Shortcut::code(
            "pen-shortcut-keyboard",
            gettext("Keyboard Pen Shortcut"),
            Section::Navigation,
            &["<Ctrl>space"],
        ),
        Shortcut::action(
            "select-color-1",
            gettext("Select Color 1"),
            Section::Navigation,
            "win.set-color-1",
            &["<Ctrl><Alt>1", "<Ctrl><Alt>KP_1"],
        ),
        Shortcut::action(
            "select-color-2",
            gettext("Select Color 2"),
            Section::Navigation,
            "win.set-color-2",
            &["<Ctrl><Alt>2", "<Ctrl><Alt>KP_2"],
        ),
        Shortcut::action(
            "select-color-3",
            gettext("Select Color 3"),
            Section::Navigation,
            "win.set-color-3",
            &["<Ctrl><Alt>3", "<Ctrl><Alt>KP_3"],
        ),
        Shortcut::action(
            "select-color-4",
            gettext("Select Color 4"),
            Section::Navigation,
            "win.set-color-4",
            &["<Ctrl><Alt>4", "<Ctrl><Alt>KP_4"],
        ),
        Shortcut::action(
            "select-color-5",
            gettext("Select Color 5"),
            Section::Navigation,
            "win.set-color-5",
            &["<Ctrl><Alt>5", "<Ctrl><Alt>KP_5"],
        ),
        Shortcut::action(
            "select-color-6",
            gettext("Select Color 6"),
            Section::Navigation,
            "win.set-color-6",
            &["<Ctrl><Alt>6", "<Ctrl><Alt>KP_6"],
        ),
        Shortcut::action(
            "select-color-7",
            gettext("Select Color 7"),
            Section::Navigation,
            "win.set-color-7",
            &["<Ctrl><Alt>7", "<Ctrl><Alt>KP_7"],
        ),
        Shortcut::action(
            "select-color-8",
            gettext("Select Color 8"),
            Section::Navigation,
            "win.set-color-8",
            &["<Ctrl><Alt>8", "<Ctrl><Alt>KP_8"],
        ),
        Shortcut::action(
            "select-color-9",
            gettext("Select Color 9"),
            Section::Navigation,
            "win.set-color-9",
            &["<Ctrl><Alt>9", "<Ctrl><Alt>KP_9"],
        ),
        // View
        Shortcut::action(
            "zoom-in",
            gettext("Zoom in"),
            Section::View,
            "win.zoom-in",
            &["<Ctrl>plus", "<Ctrl>equal", "<Ctrl>KP_Add"],
        ),
        Shortcut::action(
            "zoom-out",
            gettext("Zoom out"),
            Section::View,
            "win.zoom-out",
            &["<Ctrl>minus", "<Ctrl>KP_Subtract"],
        ),
        Shortcut::action(
            "zoom-reset",
            gettext("Reset Zoom"),
            Section::View,
            "win.zoom-reset",
            &["<Ctrl>0", "<Ctrl>KP_0"],
        ),
        Shortcut::action(
            "return-origin-page",
            gettext("Return to Origin Page"),
            Section::View,
            "win.return-origin-page",
            &["<Ctrl>Home"],
        ),
        // Document
        Shortcut::action(
            "open-doc",
            gettext("Open Document"),
            Section::Document,
            "win.open-doc",
            &["<Ctrl>o"],
        ),
        Shortcut::action(
            "save-doc",
            gettext("Save Document"),
            Section::Document,
            "win.save-doc",
            &["<Ctrl>s"],
        ),
        Shortcut::action(
            "save-doc-as",
            gettext("Save Document As"),
            Section::Document,
            "win.save-doc-as",
            &["<Ctrl><Shift>s"],
        ),
        Shortcut::action(
            "print-doc",
            gettext("Print Document"),
            Section::Document,
            "win.print-doc",
            &["<Ctrl>p"],
        ),
        Shortcut::action(
            "import-file",
            gettext("Import File"),
            Section::Document,
            "win.import-file",
            &["<Ctrl><Shift>i"],
        ),
        Shortcut::action(
            "clear-doc",
            gettext("Clear Document"),
            Section::Document,
            "win.clear-doc",
            &["<Ctrl>l"],
        ),
        Shortcut::action(
            "add-page-to-doc",
            gettext("Add Page"),
            Section::Document,
            "win.add-page-to-doc",
            &["<Ctrl><Shift>a"],
        )
        .hint(gettext("When in Fixed-Size Layout")),
        Shortcut::action(
            "remove-page-from-doc",
            gettext("Remove Last Page"),
            Section::Document,
            "win.remove-page-from-doc",
            &["<Ctrl><Shift>r"],
        )
        .hint(gettext("When in Fixed-Size Layout")),
        Shortcut::action(
            "snap-positions",
            gettext("Snap Positions"),
            Section::Document,
            "win.snap-positions",
            &["<Ctrl><Shift>p"],
        ),
        Shortcut::action(
            "text-bold",
            gettext("Bold"),
            Section::Document,
            "win.text-bold",
            &["<Ctrl>b"],
        ),
        Shortcut::action(
            "text-italic",
            gettext("Italic"),
            Section::Document,
            "win.text-italic",
            &["<Ctrl>i"],
        ),
        Shortcut::action(
            "text-underline",
            gettext("Underline"),
            Section::Document,
            "win.text-underline",
            &["<Ctrl>u"],
        ),
        // Drawing
        Shortcut::action(
            "clipboard-copy",
            gettext("Copy to Clipboard"),
            Section::Drawing,
            "win.clipboard-copy",
            &["<Ctrl>c"],
        ),
        Shortcut::action(
            "clipboard-cut",
            gettext("Cut to Clipboard"),
            Section::Drawing,
            "win.clipboard-cut",
            &["<Ctrl>x"],
        ),
        Shortcut::action(
            "clipboard-paste",
            gettext("Paste Clipboard"),
            Section::Drawing,
            "win.clipboard-paste",
            &["<Ctrl>v"],
        ),
        Shortcut::action(
            "selection-duplicate",
            gettext("Duplicate Selection"),
            Section::Drawing,
            "win.selection-duplicate",
            &["<Ctrl>d"],
        ),
        Shortcut::action(
            "undo",
            gettext("Undo"),
            Section::Drawing,
            "win.undo",
            &["<Ctrl>z"],
        ),
        Shortcut::action(
            "redo",
            gettext("Redo"),
            Section::Drawing,
            "win.redo",
            &["<Ctrl><Shift>z"],
        ),
        // Mouse Gestures
        Shortcut::gesture(
            gettext("Move View"),
            Section::MouseGestures,
            Some("<Alt>"),
            "mouse-keys-symbolic",
        )
        .hint(gettext("Mouse drag")),
        Shortcut::gesture(
            gettext("Zoom in/out"),
            Section::MouseGestures,
            Some("<Shift><Alt>"),
            "mouse-keys-symbolic",
        )
        .hint(gettext("Mouse drag")),
        Shortcut::gesture(
            gettext("Zoom in/out"),
            Section::MouseGestures,
            Some("<Ctrl>"),
            "mouse-wheel-scroll-symbolic",
        )
        .hint(gettext("Mouse wheel")),
        // Touch Gestures
        Shortcut::gesture(
            gettext("Zoom in"),
            Section::TouchGestures,
            None,
            "gesture-stretch-symbolic",
        )
        .hint(gettext("Two-finger stretch")),
        Shortcut::gesture(
            gettext("Zoom out"),
            Section::TouchGestures,
            None,
            "gesture-pinch-symbolic",
        )
        .hint(gettext("Two-finger pinch")),
    ]
});

pub(super) fn keys() -> impl Iterator<Item = &'static Key> {
    SHORTCUTS.iter().filter_map(Shortcut::key)
}

pub(crate) fn keys_rebindable() -> impl Iterator<Item = &'static Key> {
    keys().filter(|key| key.visible())
}

pub(super) fn keys_find(id: &str) -> Option<&'static Key> {
    keys().find(|key| key.id == id)
}
