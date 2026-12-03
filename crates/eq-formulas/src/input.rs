//! Setting input fields by their C++ names (`skill[28]`, `itembonuses.HitChance`), which is how the
//! oracle vectors and rule tables name them.

/// A value that can be set from text: `12`, `-3`, `1`/`0`/`true`/`false`, or a float as decimal or as
/// `f<hex bits>` / `d<hex bits>` (the oracle's exact form).
pub trait Field {
    /// `rest` is what follows the field name: empty, `[n]...` or `.name...`.
    fn set(&mut self, rest: &str, v: &str) -> bool;
}

fn int_of(v: &str) -> Option<i64> {
    match v {
        "true" => Some(1),
        "false" => Some(0),
        _ => v.parse().ok(),
    }
}

macro_rules! int_field {
    ($($t:ty),*) => {$(
        impl Field for $t {
            fn set(&mut self, rest: &str, v: &str) -> bool {
                match int_of(v) {
                    Some(n) if rest.is_empty() => {
                        *self = n as $t;
                        true
                    }
                    _ => false,
                }
            }
        }
    )*};
}
int_field!(i8, i16, i32, i64, u8, u16, u32, u64);

impl Field for bool {
    fn set(&mut self, rest: &str, v: &str) -> bool {
        match int_of(v) {
            Some(n) if rest.is_empty() => {
                *self = n != 0;
                true
            }
            _ => false,
        }
    }
}

impl Field for f32 {
    fn set(&mut self, rest: &str, v: &str) -> bool {
        let parsed = match v.strip_prefix('f') {
            Some(h) => u32::from_str_radix(h, 16).ok().map(f32::from_bits),
            None => v.parse().ok(),
        };
        match parsed {
            Some(f) if rest.is_empty() => {
                *self = f;
                true
            }
            _ => false,
        }
    }
}

impl Field for f64 {
    fn set(&mut self, rest: &str, v: &str) -> bool {
        let parsed = match v.strip_prefix('d') {
            Some(h) => u64::from_str_radix(h, 16).ok().map(f64::from_bits),
            None => v.parse().ok(),
        };
        match parsed {
            Some(f) if rest.is_empty() => {
                *self = f;
                true
            }
            _ => false,
        }
    }
}

impl<T: Field> Field for Box<T> {
    fn set(&mut self, rest: &str, v: &str) -> bool {
        (**self).set(rest, v)
    }
}

impl<T: Field, const N: usize> Field for [T; N] {
    fn set(&mut self, rest: &str, v: &str) -> bool {
        let Some(r) = rest.strip_prefix('[') else {
            return false;
        };
        let Some((idx, tail)) = r.split_once(']') else {
            return false;
        };
        match idx.parse::<usize>().ok().and_then(|i| self.get_mut(i)) {
            Some(slot) => slot.set(tail, v),
            None => false,
        }
    }
}

/// Splits `name[3].x` into `("name", "[3].x")`.
pub fn split_key(key: &str) -> (&str, &str) {
    let end = key.find(['[', '.']).unwrap_or(key.len());
    key.split_at(end)
}

/// Declares an input struct whose fields can be set by their C++ names.
macro_rules! input_struct {
    ($(#[$m:meta])* pub struct $name:ident { $($(#[doc = $d:literal])* $cname:literal $field:ident : $ty:ty = $def:expr),* $(,)? }) => {
        $(#[$m])*
        #[derive(Clone, Debug, PartialEq)]
        pub struct $name { $($(#[doc = $d])* pub $field: $ty),* }
        impl Default for $name {
            fn default() -> Self { Self { $($field: $def),* } }
        }
        impl $crate::input::Field for $name {
            fn set(&mut self, rest: &str, v: &str) -> bool {
                match rest.strip_prefix('.') {
                    Some(key) => self.set_by_name(key, v),
                    None => false,
                }
            }
        }
        impl $name {
            /// Sets a field by its C++ name (`skill[28]`, `itembonuses.HitChance`); false if unknown.
            pub fn set_by_name(&mut self, key: &str, v: &str) -> bool {
                let (base, rest) = $crate::input::split_key(key);
                match base {
                    $($cname => $crate::input::Field::set(&mut self.$field, rest, v),)*
                    _ => false,
                }
            }
        }
    };
}
pub(crate) use input_struct;
