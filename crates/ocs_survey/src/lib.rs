//! Survey data reduction for Open CAD Studio (#4613).
//!
//! Pure logic, testable without a drawing: the survey model and the
//! readers of controller files. The OCS commands sit on top and put the
//! resulting COGO points in the drawing; the observations themselves stay
//! outside it, in the controller file as it came in.
//!
//! Stage 1 reads the reduced points of a Trimble JobXML file
//! ([`jobxml::read`]); stage 2a its raw observations
//! ([`jobxml::read_observations`]), their reduction ([`reduce`]), the raw
//! data tree a panel shows ([`tree`]) and the edits kept beside the
//! controller file ([`edits`]); stage 2b the geoid grids the heights are
//! recomputed with ([`geoid`]). The least squares adjustment and its
//! report come in later stages.

pub mod edits;
pub mod geodesy;
pub mod geoid;
pub mod jobxml;
pub mod model;
pub mod observations;
pub mod reduce;
pub mod tree;

pub use model::{Attribute, Feature, PointSource, Precision, SurveyJob, SurveyPoint};
