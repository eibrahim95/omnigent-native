//! The compatibility warning's copy, as the design words it: a line under
//! Connect (`cs-s01?state=version-mismatch-warning`) and a part of a saved
//! server's line in Servers (`hub-servers-01?state=servers`, "Lab box").

use gpui_kit::SharedString;
use rust_i18n::t;

use super::model::{Compatibility, SUPPORTED_VERSION};
use crate::shared;

/// The warning shown beside the connect and sign-in controls, or nothing
/// when discovery proved no difference.
pub fn warning(compatibility: &Compatibility) -> Option<SharedString> {
    let features = !compatibility.capabilities().is_empty();
    let text = match (compatibility.version(), features) {
        (None, false) => return None,
        (Some(reported), false) => t!(
            "compatibility.warning_version",
            reported = reported,
            supported = SUPPORTED_VERSION
        ),
        (Some(reported), true) => t!(
            "compatibility.warning_version_and_features",
            reported = reported,
            supported = SUPPORTED_VERSION
        ),
        (None, true) => t!(
            "compatibility.warning_features",
            supported = SUPPORTED_VERSION
        ),
    };
    Some(shared(text))
}

/// The part of a saved server's line in Servers that names the
/// difference, or nothing when discovery proved none.
pub fn summary(compatibility: &Compatibility) -> Option<SharedString> {
    let features = !compatibility.capabilities().is_empty();
    let text = match (compatibility.version(), features) {
        (None, false) => return None,
        (Some(reported), false) => t!(
            "compatibility.summary_version",
            reported = reported,
            supported = SUPPORTED_VERSION
        ),
        (Some(reported), true) => t!(
            "compatibility.summary_version_and_features",
            reported = reported,
            supported = SUPPORTED_VERSION
        ),
        (None, true) => t!(
            "compatibility.summary_features",
            supported = SUPPORTED_VERSION
        ),
    };
    Some(shared(text))
}
