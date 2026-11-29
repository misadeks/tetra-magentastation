//! Protocol admission, independent of any platform or transport.

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum AdmissionMode {
    #[default]
    Active,
    ReceiveOnly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdmissionError {
    /// Drain or explicitly reset existing work before changing admission.
    Busy,
}
