//! Plain-old-data views of the generated `#[repr(C, packed)]` structs (structs.rs).

/// # Safety
/// Implemented only for the generated packed structs: every field is an integer, float or an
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

pub fn zeroed<T: Pod>() -> T {
    // SAFETY: all-zero bytes are a valid T (see the trait contract).
    unsafe { core::mem::zeroed() }
}

/// A `T` from the start of `b`; None when `b` is shorter than `T`.
pub fn read<T: Pod>(b: &[u8]) -> Option<T> {
    if b.len() < size_of::<T>() {
        return None;
    }
    // SAFETY: length checked above; T is Pod and is read unaligned.
    Some(unsafe { core::ptr::read_unaligned(b.as_ptr() as *const T) })
}

pub fn bytes<T: Pod>(t: &T) -> &[u8] {
    // SAFETY: T is Pod (no padding), so all size_of::<T>() bytes are initialised.
    unsafe { core::slice::from_raw_parts(t as *const T as *const u8, size_of::<T>()) }
}

pub fn to_vec<T: Pod>(t: &T) -> Vec<u8> {
    bytes(t).to_vec()
}

/// The bytes of a C `char` array up to the first NUL (all of it when there is none).
pub fn cstr(a: &[i8]) -> Vec<u8> {
    a.iter()
        .take_while(|&&c| c != 0)
        .map(|&c| c as u8)
        .collect()
}

/// A C string in a byte buffer: up to the first NUL, or all of it.
pub fn cstr_u8(a: &[u8]) -> Vec<u8> {
    a.iter().take_while(|&&c| c != 0).copied().collect()
}

/// `strn0cpy(dst, src, sizeof(dst))`: copy at most len-1 bytes and always NUL terminate.
pub fn strn0cpy(dst: &mut [i8], src: &[u8]) {
    if dst.is_empty() {
        return;
    }
    let n = src
        .iter()
        .take(dst.len() - 1)
        .take_while(|&&c| c != 0)
        .count();
    for (d, &s) in dst.iter_mut().zip(&src[..n]) {
        *d = s as i8;
    }
    dst[n] = 0;
}

/// `strcpy` into a fixed array: like strn0cpy, but the C++ would overflow where we truncate.
pub fn strcpy(dst: &mut [i8], src: &[u8]) {
    strn0cpy(dst, src)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strn0cpy_truncates_and_terminates() {
        let mut a = [0x7f_i8; 4];
        strn0cpy(&mut a, b"abcdef");
        assert_eq!(a, [b'a' as i8, b'b' as i8, b'c' as i8, 0]);
        strn0cpy(&mut a, b"x\0yz");
        assert_eq!(cstr(&a), b"x");
        assert_eq!(read::<u32>(&[1, 0, 0]), None);
        assert_eq!(read::<u32>(&[1, 0, 0, 0, 9]), Some(1));
    }
}
