//! Loose ground (`pulsar.loose_ground`): the component crate.
//!
//! - [`component`]: [`LooseGroundComponent`], what lies on the ground of a
//!   level or of a planet, and how deep.
//! - [`marks`]: what feet and wheels did to it. They are worked out beside the
//!   game, and anybody may read them.
//! - [`kept`]: what of them a saved game has.
//! - [`place`]: where a cell of it is, on flat ground and round a planet.
//! - [`site`]: what lies where nobody trod: the component's word over whatever
//!   is solid there.
//! - `weathered`: what the weather made of that.
//! - [`wet`]: how wet the rain makes what is hard, with a layer or without.
//! - [`shown`]: both together around whoever looks, for what draws it.
//!
//! The ground itself is `loose_ground_sim`, which knows no engine. This crate
//! registers nothing: the plugin's root crate does.

mod beside;
pub mod component;
pub mod kept;
pub mod marks;
pub mod place;
pub mod settings;
#[cfg(feature = "gpu")]
pub mod shown;
mod site;
mod weathered;
pub mod wet;

pub use component::{LooseGroundComponent, LooseSubstance};
pub use kept::LooseGroundMarksComponent;
pub use marks::Marks;
