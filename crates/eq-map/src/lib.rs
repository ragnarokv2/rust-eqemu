//! Zone geometry, ported from the EQEmu zone server:
//! - [`map`]: `.map` files (V1 and V2) and the raycast mesh queries (zone/map.cpp, raycast_mesh.cpp)
//! - [`water`]: `.wtr` water/region maps V1 (BSP) and V2 (oriented boxes) (zone/water_map*.cpp)
//! - [`pathfinder`]: the navmesh (`.nav`), waypoint (`.path`) and null pathfinders
//!   (zone/pathfinder_*.cpp), on [`detour`], a port of the recastnavigation Detour runtime
//! - [`position`]: the geometry helpers of zone/position.cpp
//!
//! Map files are untrusted: every loader returns [`Error`] on truncated or corrupt data and
//! never panics. Results are bit-identical to the C++ (see tests/oracle.rs).

// A line-by-line port: keep the C++ loop and comparison shapes (and its 3.14159) so they can be
// checked against the source.
#![allow(
    clippy::needless_range_loop,
    clippy::manual_clamp,
    clippy::approx_constant,
    clippy::manual_range_contains,
    clippy::int_plus_one
)]

pub mod detour;
pub mod map;
pub mod pathfinder;
pub mod position;
pub mod raycast;
pub mod vec;
pub mod water;

pub use map::{BEST_Z_INVALID, Map, ZoneLimits};
pub use vec::{Vec2, Vec3, Vec4};

#[derive(Debug)]
pub enum Error {
    Io(std::io::Error),
    /// The file ends (or a count points) past the data.
    Truncated,
    /// Bad magic/version or inconsistent contents.
    Format(&'static str),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Io(e) => write!(f, "{e}"),
            Error::Truncated => write!(f, "truncated file"),
            Error::Format(s) => write!(f, "{s}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}

/// Bounds-checked little-endian reader over a byte slice.
pub(crate) struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    pub(crate) fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }
    pub(crate) fn remaining(&self) -> usize {
        self.data.len() - self.pos
    }
    pub(crate) fn bytes(&mut self, n: usize) -> Result<&'a [u8], Error> {
        if n > self.remaining() {
            return Err(Error::Truncated);
        }
        let s = &self.data[self.pos..self.pos + n];
        self.pos += n;
        Ok(s)
    }
    pub(crate) fn skip(&mut self, n: usize) -> Result<(), Error> {
        self.bytes(n).map(|_| ())
    }
    fn arr<const N: usize>(&mut self) -> Result<[u8; N], Error> {
        let mut a = [0u8; N];
        a.copy_from_slice(self.bytes(N)?);
        Ok(a)
    }
    pub(crate) fn u8(&mut self) -> Result<u8, Error> {
        Ok(self.arr::<1>()?[0])
    }
    pub(crate) fn u16(&mut self) -> Result<u16, Error> {
        Ok(u16::from_le_bytes(self.arr()?))
    }
    pub(crate) fn u32(&mut self) -> Result<u32, Error> {
        Ok(u32::from_le_bytes(self.arr()?))
    }
    pub(crate) fn i32(&mut self) -> Result<i32, Error> {
        Ok(i32::from_le_bytes(self.arr()?))
    }
    pub(crate) fn f32(&mut self) -> Result<f32, Error> {
        Ok(f32::from_le_bytes(self.arr()?))
    }
    pub(crate) fn vec3(&mut self) -> Result<Vec3, Error> {
        Ok(Vec3::new(self.f32()?, self.f32()?, self.f32()?))
    }
    /// A NUL-terminated string (without the NUL).
    pub(crate) fn cstr(&mut self) -> Result<&'a [u8], Error> {
        let rest = &self.data[self.pos..];
        let n = rest.iter().position(|&b| b == 0).ok_or(Error::Truncated)?;
        self.pos += n + 1;
        Ok(&rest[..n])
    }
    /// A capacity for `count` items of `size` bytes that the remaining data could hold.
    pub(crate) fn capped(&self, count: u32, size: usize) -> usize {
        (count as usize).min(self.remaining() / size.max(1))
    }
}

/// EQ::InflateData into a zeroed buffer of `out_len` bytes, keeping whatever was inflated when
/// the stream is short or corrupt: the map and navmesh loaders ignore its result.
pub(crate) fn inflate_like_cpp(data: &[u8], out_len: usize) -> Vec<u8> {
    let mut out = vec![0u8; out_len];
    let mut z = flate2::Decompress::new(true);
    let _ = z.decompress(data, &mut out, flate2::FlushDecompress::Finish);
    out
}
