//! Plain-old-data views of the generated `#[repr(C, packed)]` structs (structs.rs, structs_zone.rs).
//! Same contract as eq-rof2's `pod` module.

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

pub const fn size<T: Pod>() -> usize {
    core::mem::size_of::<T>()
}

pub fn zeroed<T: Pod>() -> T {
    // SAFETY: all-zero bytes are a valid T (see trait contract).
    unsafe { core::mem::zeroed() }
}

/// Reads a `T` from the start of `b`; None if `b` is shorter than `T`.
pub fn read<T: Pod>(b: &[u8]) -> Option<T> {
    if b.len() < size::<T>() {
        return None;
    }
    // SAFETY: bounds checked above; T is Pod and read unaligned.
    Some(unsafe { core::ptr::read_unaligned(b.as_ptr() as *const T) })
}

/// Reads a `T` from `b`, zero-filling what `b` lacks: the C++ casting a short buffer reads past it
/// (UB); this reads zeros instead.
pub fn read_padded<T: Pod>(b: &[u8]) -> T {
    let mut v = vec![0u8; size::<T>()];
    let n = b.len().min(v.len());
    v[..n].copy_from_slice(&b[..n]);
    read(&v).unwrap_or_else(zeroed)
}

pub fn bytes<T: Pod>(t: &T) -> &[u8] {
    // SAFETY: T is Pod (no padding), so all size_of::<T>() bytes are initialised.
    unsafe { core::slice::from_raw_parts(t as *const T as *const u8, size::<T>()) }
}

pub fn to_vec<T: Pod>(t: &T) -> Vec<u8> {
    bytes(t).to_vec()
}

/// The bytes of a C `char` array up to the first NUL (or the whole array).
pub fn cstr(a: &[i8]) -> Vec<u8> {
    a.iter()
        .take_while(|&&c| c != 0)
        .map(|&c| c as u8)
        .collect()
}

/// strn0cpy(dst, src, sizeof(dst)): copy at most len-1 bytes and NUL-terminate (zero the rest).
pub fn set_cstr(dst: &mut [i8], src: &[u8]) {
    dst.fill(0);
    let n = src.len().min(dst.len().saturating_sub(1));
    for (d, s) in dst.iter_mut().zip(&src[..n]) {
        *d = *s as i8;
    }
}
