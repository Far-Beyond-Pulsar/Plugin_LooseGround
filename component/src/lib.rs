//! Loose ground (`pulsar.loose_ground`): the component crate.
//!
//! - [`component`]: [`LooseGroundComponent`], what lies on the ground of a
//!   level or of a planet, and how deep.
//! - [`marks`]: what feet and wheels did to it. They are worked out beside the
//!   game, and anybody may read them.
//! - [`place`]: where a cell of it is, on flat ground and round a planet.
//! - [`site`]: what lies where nobody trod: the component's word over whatever
//!   is solid there.
//! - [`shown`]: both together around whoever looks, for what draws it.
//!
//! The ground itself is `loose_ground_sim`, which knows no engine. This crate
//! registers nothing: the plugin's root crate does.

pub mod component;
pub mod marks;
pub mod place;
pub mod settings;
#[cfg(feature = "gpu")]
pub mod shown;
mod site;

pub use component::{LooseGroundComponent, LooseSubstance};
pub use marks::Marks;
