//! # IronCalcBase engine API
//!
//! This is the documentation for the base engine API.
//!
//! # Basic usage
//!
//! Add the dependency in Cargo.toml:
//!
//! ```toml
//! [dependencies]
//! ironcalc_base = { git = "https://github.com/ironcalc/IronCalc" }
//! ```
//!
//! <small> until version 1.0.0 you should use the git dependencies as stated </small>
//!
//! In this example we use the excel function `CONCAT` to concatenate strings in cells `A1` and `B1`:
//!
//! ```rust
#![doc = include_str!("../examples/hello_world.rs")]
//! ```
//!
//! In this example, we demonstrate our ability to handle formulas and errors:
//!
//! ```rust
#![doc = include_str!("../examples/formulas_and_errors.rs")]
//! ```

#![warn(clippy::print_stdout)]

pub mod builtin_styles;
pub mod calc_result;
pub mod calculation;
pub mod cell;
pub mod cf_types;
pub mod clock;
pub mod colors;
pub mod date_system;
pub mod dependencies;
pub mod expressions;
pub mod formatter;
pub mod host;
pub mod language;
pub mod locale;
pub mod new_empty;
pub mod number_format;
pub mod phonetic;
pub mod pivot;
pub mod row_visibility;
pub mod themes;
pub mod types;
pub mod worksheet;

pub use crate::constants::COLUMN_WIDTH_FACTOR;
pub use crate::constants::ROW_HEIGHT_FACTOR;

mod actions;
mod affected;
mod arithmetic;
mod cast;
mod conditional_formatting;
mod constants;
mod cut_paste;
mod deep;
mod functions;
mod implicit_intersection;
mod model;
mod shift;
mod styles;
mod tz;
mod units;
mod user_model;
mod utils;
mod workbook;

#[cfg(test)]
mod test;

#[cfg(any(test, feature = "mock_time"))]
pub mod mock_time;

pub use affected::FormulaReads;
pub use shift::{Shift, Shifted};

mod anchored_formula;
pub use anchored_formula::{AnchoredColumns, AnchoredFormula, AnchoredReads, AnchoredValue};
pub use functions::xlsx_function_prefix;

/// The English names registered by this engine, for compatibility audits.
pub fn supported_function_names() -> Vec<String> {
    let mut names: Vec<_> = functions::Function::into_iter()
        .map(|f| f.to_localized_name(language::get_default_language()))
        .collect();
    names.sort();
    names.dedup();
    names
}
pub use locale::get_supported_locales;
pub use model::get_milliseconds_since_epoch;
pub use model::FmtSettings;
pub use model::Model;
pub use user_model::BorderArea;
pub use user_model::ClipboardData;
pub use user_model::UserModel;
pub use utils::get_all_timezones;
