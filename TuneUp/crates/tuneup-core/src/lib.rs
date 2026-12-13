//! Platform-independent domain types shared by every Tune Up crate.
//! Contains no UI and no OS calls.

mod crashes;
mod disk_analysis;
mod drivers;
mod duplicates;
mod module;
mod network;
mod platform;
mod registry;
mod scan;
mod shortcuts;
mod software;
mod startup;
mod system;

pub use crashes::*;
pub use disk_analysis::*;
pub use drivers::*;
pub use duplicates::*;
pub use module::{Availability, Module};
pub use network::*;
pub use platform::Platform;
pub use registry::*;
pub use scan::*;
pub use shortcuts::*;
pub use software::*;
pub use startup::*;
pub use system::*;
