//! Loose ground (snow, mud, sand) in the frame.
//!
//! * [`SurfacePass`]: near by it is a surface of its own over the ground, with
//!   the footprints and tracks in it (`shaders/loose_ground_surface.wgsl`).
//! * [`CoverPass`]: everything else that is open to the sky takes its colour,
//!   as far as one sees (`shaders/loose_ground_cover.wgsl`).
//! * The rays' tracer: the frame's light rays meet what is drawn near by
//!   (`shaders/loose_ground_rays.wgsl`), so prints and tracks lie in their own
//!   shadow and snow lights what is around it.
//!
//! * [`WetMaskPass`] and [`WetGroundPass`]: the rain on every other surface that
//!   it reaches, and its puddles (`shaders/wet_ground_*.wgsl`).
//!
//! All but the last read the patches that the scene keeps around the eye
//! (`helio_loose_ground_api`), which are on the graphics card once
//! ([`frame`]): a patch is sent when it changes, and nothing is sent, drawn or
//! compiled in a scene without loose ground.

mod feature;
mod frame;
mod pass;
mod rays;
mod wet;

pub use feature::LooseGroundFeature;
pub use frame::Reach;
pub use pass::{CoverPass, SurfacePass};
pub use wet::{WetGroundPass, WetMaskPass};

#[cfg(test)]
mod tests;
