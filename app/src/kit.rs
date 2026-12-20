//! The kit shared by the grigals apps. Source of truth: paste-history ui.rs kit. Change there first.

/// How a button looks: the one thing to press, or one of the others.
#[derive(Clone, Copy, PartialEq)]
pub enum Look {
    Primary,
    Secondary,
}
