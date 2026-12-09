//! Lost Bitcoin optimal factory planner (library crate).
//!
//! Module map:
//! * `data`        – extracted game data (embedded JSON) and game rounding helpers
//! * `progression` – stats, unlock DAG, spoiler filter, validation
//! * `sim`         – exact port of the game's factory simulation
//! * `save`        – save-file import
//! * `solver`      – rate model, candidate plans, spatial layout, routing, validation
//! * `guide`       – spoiler-safe in-app game guide
//! * `report`      – ASCII diagrams and JSON blueprints
//! * `ui`          – egui desktop application

// Style lints that do not fit simulation code ported 1:1 from the game.
#![allow(
    clippy::too_many_arguments,
    clippy::type_complexity,
    clippy::needless_range_loop,
    clippy::large_enum_variant
)]
#![allow(
    clippy::neg_cmp_op_on_partial_ord,
    clippy::collapsible_match,
    clippy::collapsible_if
)]

pub mod data;
pub mod guide;
pub mod progression;
pub mod report;
pub mod save;
pub mod sim;
pub mod solver;
pub mod ui;
