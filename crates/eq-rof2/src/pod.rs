//! Plain-old-data views of the generated `#[repr(C, packed)]` structs.

use crate::{Error, Result};

/// # Safety
/// Implemented only for the generated packed structs: every field is an integer, float or
/// array/struct of those, so any byte pattern is a valid value and there is no padding.
pub unsafe trait Pod: Copy + 'static {}

macro_rules! prim_pod {
    ($($t:ty)*) => { $(
        // SAFETY: the primitive numbers: any byte pattern is a value, no padding.
        unsafe impl Pod for $t {}
    )* };
}
prim_pod!(u8 i8 u16 i16 u32 i32 u64 i64 f32 f64);
// SAFETY: an array has no padding between elements, and each element is Pod.
unsafe impl<T: Pod, const N: usize> Pod for [T; N] {}

pub(crate) fn is_pod<T: Pod>(_: T) {}

/// The size of the field a `|x: Struct| x.field` names
pub(crate) const fn field_size<S, F>(_: fn(S) -> F) -> usize {
    core::mem::size_of::<F>()
}

/// `Pod` for a `repr(C, packed)` struct. Compiles only if every field is listed and is `Pod`,
/// and nothing lies between them.
macro_rules! pod {
    ($t:ident { $($f:ident),* }) => {
        const _: () = {
            fn _fields(x: $t) {
                let $t { $($f),* } = x;
                $($crate::pod::is_pod($f);)*
            }
            // no padding: `bytes` would read it uninitialized
            assert!(core::mem::size_of::<$t>() == 0 $(+ $crate::pod::field_size(|x: $t| x.$f))*);
        };
        // SAFETY: checked above: every field is Pod, and their sizes add up to the struct's, so no padding.
        unsafe impl $crate::pod::Pod for $t {}
    };
}
pub(crate) use pod;

pub fn size<T: Pod>() -> usize {
    core::mem::size_of::<T>()
}

pub fn zeroed<T: Pod>() -> T {
    // SAFETY: all-zero bytes are a valid T (see trait contract).
    unsafe { core::mem::zeroed() }
}

/// Reads a `T` from the start of `b`; errors if `b` is shorter than `T`.
pub fn read<T: Pod>(b: &[u8]) -> Result<T> {
    read_at(b, 0)
}

pub fn read_at<T: Pod>(b: &[u8], off: usize) -> Result<T> {
    let n = size::<T>();
    match off.checked_add(n) {
        Some(end) if end <= b.len() => {
            // SAFETY: bounds checked above; T is Pod and read unaligned.
            Ok(unsafe { core::ptr::read_unaligned(b.as_ptr().add(off) as *const T) })
        }
        _ => Err(Error::Short {
            need: off.saturating_add(n),
            got: b.len(),
        }),
    }
}

pub fn bytes<T: Pod>(t: &T) -> &[u8] {
    // SAFETY: T is Pod (no padding), so all size_of::<T>() bytes are initialised.
    unsafe { core::slice::from_raw_parts(t as *const T as *const u8, size::<T>()) }
}

pub fn to_vec<T: Pod>(t: &T) -> Vec<u8> {
    bytes(t).to_vec()
}

/// Overwrites the bytes at `off` with `t` (the buffer must be large enough).
pub fn write_at<T: Pod>(b: &mut [u8], off: usize, t: &T) -> Result<()> {
    let src = bytes(t);
    let dst = b.get_mut(off..off + src.len()).ok_or(Error::Short {
        need: off + src.len(),
        got: 0,
    })?;
    dst.copy_from_slice(src);
    Ok(())
}

/// The bytes of an `i8` (C `char`) array.
pub fn chars(a: &[i8]) -> &[u8] {
    // SAFETY: i8 and u8 have identical size and alignment.
    unsafe { core::slice::from_raw_parts(a.as_ptr() as *const u8, a.len()) }
}

pub fn chars_mut(a: &mut [i8]) -> &mut [u8] {
    // SAFETY: as above.
    unsafe { core::slice::from_raw_parts_mut(a.as_mut_ptr() as *mut u8, a.len()) }
}
