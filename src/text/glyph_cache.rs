use std::{fmt::Debug, hash::Hash};

use rasterize::scene::LinearTransform;
use util::{
    cache::{Cache, CacheConfiguration, CacheStats, CacheValue},
    math::{I16Dot16, I26Dot6, Vec2},
    TotalF32,
};

use crate::text::Face;

const CACHE_CONFIGURATION: CacheConfiguration = CacheConfiguration {
    // Trim the cache once it reaches 512KiB approximate memory footprint.
    trim_memory_threshold: 512 * 1024,
    // Keep the last three cache generations while trimming.
    trim_kept_generations: 3,
};

#[derive(Debug, Clone)]
#[repr(transparent)]
struct FaceByAddr(Face);

impl PartialEq for FaceByAddr {
    fn eq(&self, other: &Self) -> bool {
        self.0.addr() == other.0.addr()
    }
}

impl Eq for FaceByAddr {}

impl Hash for FaceByAddr {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.0.addr().hash(state)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct Key {
    // It would be nice if this was a weak pointer but
    // it cannot be because `FT_Face` does not support that.
    // TODO: Technically I think face extra data should
    //       allow one to implement weak refs on top of FT_Face.
    face: FaceByAddr,
    point_size: I26Dot6,
    dpi: u32,
    coords: [I16Dot16; text_sys::T1_MAX_MM_AXIS as usize],
    glyph: u32,
    transform: LinearTransform<TotalF32>,
    subpixel_bucket: u8,
}

#[derive(Debug)]
pub struct GlyphCache(Cache<Key>);

impl GlyphCache {
    pub fn new() -> Self {
        Self(Cache::new(CACHE_CONFIGURATION))
    }

    pub fn advance_generation(&mut self) {
        self.0.advance_generation();
    }

    pub fn stats(&self) -> CacheStats {
        self.0.stats()
    }

    pub(super) fn get_or_try_insert_with<V: CacheValue, E>(
        &self,
        key: Key,
        insert: impl FnOnce() -> Result<V, E>,
    ) -> Result<&V, E> {
        self.0.get_or_try_insert_with(key, insert)
    }

    pub(super) fn get<V: CacheValue>(&self, key: Key) -> Option<&V> {
        self.0.get(key)
    }
}

pub(super) struct FontSizeKey {
    point_size: I26Dot6,
    dpi: u32,
    coords: [I16Dot16; text_sys::T1_MAX_MM_AXIS as usize],
}

impl FontSizeKey {
    pub fn new(
        point_size: I26Dot6,
        dpi: u32,
        coords: [I16Dot16; text_sys::T1_MAX_MM_AXIS as usize],
    ) -> Self {
        Self {
            point_size,
            dpi,
            coords,
        }
    }

    pub(super) fn for_glyph(&self, face: Face, glyph: u32) -> GlyphKey {
        GlyphKey(Key {
            face: FaceByAddr(face),
            point_size: self.point_size,
            dpi: self.dpi,
            coords: self.coords,
            glyph,
            transform: LinearTransform::<f32>::IDENTITY.map(TotalF32),
            subpixel_bucket: 0,
        })
    }
}

#[derive(Debug, Clone)]
pub(super) struct GlyphKey(pub(super) Key);

impl GlyphKey {
    pub(super) fn get_subpixel_bucket(offset: f32, y_axis: bool) -> (Vec2<I26Dot6>, u8) {
        // TODO: better impl
        let offset_trunc = I26Dot6::from_raw(I26Dot6::from_f32(offset).into_raw() & 0b110000);
        let bucket = (offset_trunc.into_raw() >> 3) as u8 | y_axis as u8;
        let render_offset = if y_axis {
            Vec2::new(I26Dot6::ZERO, offset_trunc)
        } else {
            Vec2::new(offset_trunc, I26Dot6::ZERO)
        };

        (render_offset, bucket)
    }

    pub(super) fn for_bitmap_strike(self, bitmap_strike_index: u32) -> Key {
        Key {
            point_size: I26Dot6::ZERO,
            dpi: bitmap_strike_index,
            coords: [I16Dot16::ZERO; text_sys::T1_MAX_MM_AXIS as usize],
            ..self.0
        }
    }

    pub(super) fn for_outline(self, subpixel_bucket: u8, transform: LinearTransform<f32>) -> Key {
        Key {
            subpixel_bucket,
            transform: transform.map(TotalF32),
            ..self.0
        }
    }
}
