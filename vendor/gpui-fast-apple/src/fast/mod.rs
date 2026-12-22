// Modified by Longbridge for gpui-fast.
//! Everything gpui-fast adds to the Metal renderer and text system lives under
//! this module.
//!
//! The rest of this crate is kept as close to upstream GPUI (Zed's
//! `crates/gpui_apple`) as possible, so that pulling in upstream changes stays
//! a matter of merging rather than of rewriting. Upstream files only *call
//! into* this module: a field holding this module's state, a line forwarding a
//! call to it. The logic itself — data structures, algorithms, bookkeeping,
//! tests — is written here, one file per topic.

#[cfg(feature = "font-kit")]
pub(crate) mod color_bitmap_fonts;
pub(crate) mod composition;
pub(crate) mod dynamic_textures;
#[cfg(feature = "font-kit")]
pub(crate) mod font_fallbacks;
pub(crate) mod frame_pace;
pub(crate) mod layers;
pub(crate) mod resting_surfaces;
pub(crate) mod rounded_clip;
pub(crate) mod surface_queue;
#[cfg(feature = "font-kit")]
pub(crate) mod text_system;
#[cfg(feature = "font-kit")]
pub(crate) mod word_shaping;
#[cfg(all(test, feature = "font-kit"))]
mod truncation_tests;

#[cfg(feature = "font-kit")]
pub(crate) mod synthetic_italic;
