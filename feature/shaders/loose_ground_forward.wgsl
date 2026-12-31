//!use helio_prelude
//!use frame_surface
//!use forward_output
//!use frame_motion
//!use loose_ground_place
//!use loose_ground_noise
//!use loose_ground_look
//!use frame_wind
//!use loose_ground_flies
//!use loose_ground_patches
//!use loose_ground_surface
//! The loose ground near the eye, lit as it is drawn
//! (`helio_light_api::ForwardLighting`, bind group 3, whose markers come before
//! this).

@fragment
fn fs_smooth(in: LooseVertex) -> ForwardOutput {
    // It takes derivatives: before anything is discarded.
    let face = forward_light_face(in.world, normalize(in.normal));
    let shaded = loose_smooth(in);
    let toward = select(-face, face, dot(face, shaded.surface.normal) >= 0.0);
    return forward_output(forward_light(shaded.surface, in.world, toward, in.clip.xy), shaded.motion);
}

@fragment
fn fs_cubes(in: LooseVertex) -> ForwardOutput {
    let shaded = loose_cubes(in);
    // A cube's side is as flat as it says.
    return forward_output(forward_light(shaded.surface, in.world, normalize(in.normal), in.clip.xy), shaded.motion);
}
