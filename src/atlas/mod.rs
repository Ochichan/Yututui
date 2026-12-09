pub mod fetch;
pub mod geometry;
pub mod mask;
pub mod raster;
pub mod stations;
pub mod view;

/// Degrees; `lon` is normalized to (-180, 180].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LatLon {
    pub lat: f32,
    pub lon: f32,
}

impl LatLon {
    pub const fn new(lat: f32, lon: f32) -> Self {
        Self { lat, lon }
    }

    /// Sphere unit vector: +x at (lat 0, lon 0), +z at north pole.
    pub fn to_unit(self) -> [f32; 3] {
        let (lat, lon) = (self.lat.to_radians(), self.lon.to_radians());
        let c = lat.cos();
        [c * lon.cos(), c * lon.sin(), lat.sin()]
    }
}

pub fn wrap_longitude(lon: f32) -> f32 {
    let mut w = lon % 360.0;
    if w > 180.0 {
        w -= 360.0;
    } else if w <= -180.0 {
        w += 360.0;
    }
    w
}

pub trait LandLookup {
    fn is_land(&self, at: LatLon) -> bool;
}

impl<F: Fn(LatLon) -> bool> LandLookup for F {
    fn is_land(&self, at: LatLon) -> bool {
        self(at)
    }
}

/// Variant order defines cell collision priority (higher wins).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MarkerKind {
    Estimated,
    Normal,
    Favorite,
    Highlight,
    Selected,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Marker {
    pub index: usize,
    pub unit: [f32; 3],
    pub kind: MarkerKind,
}
