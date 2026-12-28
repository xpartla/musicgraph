//! Stateless terminal widgets: pure functions of data and an area.
//!
//! Every widget implements [`ratatui::widgets::Widget`] by value, clips itself
//! to the buffer, and draws nothing when it has no room or no data. Colours are
//! 24-bit; call [`theme::ColorDepth::quantize`] on the finished frame to
//! support terminals with only 256 colours.
#![forbid(unsafe_code)]

pub mod axis;
pub mod bars;
pub mod cursor;
pub mod envelope;
pub mod equation;
pub mod event_lane;
pub mod heatmap;
pub mod lane_frame;
pub mod line;
pub mod marker;
pub mod ruler;
mod text;
pub mod theme;

pub use axis::TimeAxis;
pub use bars::BarsWidget;
pub use cursor::CursorOverlay;
pub use envelope::EnvelopeWidget;
pub use equation::EquationLine;
pub use event_lane::{EventLaneWidget, EventRow};
pub use heatmap::{ColorMap, HeatmapWidget};
pub use lane_frame::LaneFrame;
pub use line::LineWidget;
pub use marker::Marker;
pub use ruler::TimeRuler;
pub use theme::{ColorDepth, Theme};
