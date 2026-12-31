//!use helio_prelude
//!use frame_surface
//!use gbuffer_output
//!use frame_motion
//!use loose_ground_place
//!use loose_ground_noise
//!use loose_ground_look
//!use frame_wind
//!use loose_ground_flies
//!use loose_ground_patches
//!use loose_ground_surface
//! The loose ground near the eye in the G-buffer.

@fragment
fn fs_smooth(in: LooseVertex) -> GBufferOutput {
    let shaded = loose_smooth(in);
    return gbuffer_output(shaded.surface, GBUFFER_TAG_PLAIN, shaded.motion);
}

@fragment
fn fs_cubes(in: LooseVertex) -> GBufferOutput {
    let shaded = loose_cubes(in);
    return gbuffer_output(shaded.surface, GBUFFER_TAG_PLAIN, shaded.motion);
}
