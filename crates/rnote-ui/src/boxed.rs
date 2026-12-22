// Imports
use crate::shortcuts::Accel;
use gtk4::glib;
use rnote_engine::WidgetFlags;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, glib::Boxed)]
#[boxed_type(name = "WidgetFlagsBoxed")]
pub(crate) struct WidgetFlagsBoxed(WidgetFlags);

impl From<WidgetFlags> for WidgetFlagsBoxed {
    fn from(value: WidgetFlags) -> Self {
        Self(value)
    }
}

impl From<WidgetFlagsBoxed> for WidgetFlags {
    fn from(WidgetFlagsBoxed(value): WidgetFlagsBoxed) -> Self {
        value
    }
}

impl WidgetFlagsBoxed {
    pub(crate) fn inner(self) -> WidgetFlags {
        self.0
    }
}

#[derive(Clone, Debug, PartialEq, Eq, glib::Boxed)]
#[boxed_type(name = "AccelsBoxed")]
pub(crate) struct AccelsBoxed(Vec<Accel>);

impl From<Vec<Accel>> for AccelsBoxed {
    fn from(value: Vec<Accel>) -> Self {
        Self(value)
    }
}

impl From<AccelsBoxed> for Vec<Accel> {
    fn from(AccelsBoxed(value): AccelsBoxed) -> Self {
        value
    }
}

impl AccelsBoxed {
    pub(crate) fn inner(self) -> Vec<Accel> {
        self.0
    }
}
