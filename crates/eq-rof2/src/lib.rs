//! Port of EQEmu's RoF2 client patch layer (`common/patches/rof2.cpp` of the NMS-Release tree):
//! translates between the server's internal ("emu") packet structs and the RoF2 client's wire
//! format.
//!
//! * [`encode`] takes an emu opcode + emu struct bytes (what world/zone hand to the stream) and
//!   returns the packets the C++ `RoF2::Strategy` would queue (zero, one or several).
//! * [`decode`] takes a wire opcode + client bytes and returns the emu opcode + emu struct bytes.
//!
//! Byte layouts are the MSVC x64 layouts of the server build (see `structs.rs`, generated from
//! zone.pdb with compile-time size/offset asserts). Client input is untrusted: decoding never
//! panics; malformed input returns `Err`.
//!
//! A server fork with its own opcodes adds them with [`register`] (an [`Extension`]) instead of
//! patching this crate.
//!
//! Generated files (re-run after server header changes; see README.md for the oracle build):
//! * `structs.rs`: `tools/pdbgen <zone.pdb> src/structs.rs $(cat tools/names.txt)` (names from
//!   `tools/names.py rof2.cpp`)
//! * `ops.rs`: `tools/gen_ops.py` (data/emu_oplist.h + mail_oplist.h)
//! * `consts.rs`: `tools/gen_consts.py`, `harness/build.bat`, `oracle.exe consts > data/consts.txt`,
//!   `tools/gen_consts_rs.py`
//! * `tests/vectors/rof2.txt`: `oracle.exe tests/vectors/rof2.txt` (the C++ oracle)

pub mod buf;
pub mod cereal;
pub mod consts;
mod decode;
mod encode;
pub mod item;
pub mod ops;
pub mod pod;
pub mod slots;
#[rustfmt::skip]
pub mod structs;
pub mod structs_extra;

#[cfg(not(target_endian = "little"))]
compile_error!("emu structs are little-endian (MSVC x64 layouts)");

use std::sync::OnceLock;

pub use item::{ItemInstance, ItemResolver};

/// An EQEmu internal opcode (`EmuOpcode` enum value from emu_oplist.h + mail_oplist.h).
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct EmuOp(pub u16);

impl EmuOp {
    pub fn name(self) -> &'static str {
        all_names().nth(self.0 as usize).unwrap_or("OP_Unknown")
    }
    pub fn from_name(n: &str) -> Option<EmuOp> {
        all_names().position(|x| x == n).map(|i| EmuOp(i as u16))
    }
}

impl std::fmt::Debug for EmuOp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Error {
    /// Input shorter than the struct the handler reads.
    Short {
        need: usize,
        got: usize,
    },
    /// The C++ checks the exact/minimum size and drops (encode) or invalidates (decode).
    BadSize {
        op: EmuOp,
        got: usize,
        want: usize,
    },
    /// Output would overrun the packet the C++ allocated (UB in the C++).
    Overflow {
        need: usize,
        cap: usize,
    },
    /// Item pointer in an item packet that the resolver does not know.
    NoItem(u64),
    Malformed(&'static str),
    /// The C++ decoder invalidates the packet (sets OP_Unknown).
    Invalid(EmuOp),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;

/// Server-side state the C++ reads from globals.
#[derive(Clone, Copy, Default)]
pub struct Context<'a> {
    /// `time(nullptr)` (OP_TaskDescription sends elapsed time).
    pub now: i64,
    /// Resolves `EQ::ItemInstance*` values carried inside item packets.
    pub items: Option<&'a dyn ItemResolver>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Packet {
    pub emu: EmuOp,
    /// RoF2 wire opcode (0 when patch_RoF2.conf has no mapping, as the C++ stream sends).
    pub wire: u16,
    pub data: Vec<u8>,
}

/// Opcode tables loaded the way `RegularOpcodeManager::LoadOpcodes` reads patch_RoF2.conf.
pub struct OpcodeMap {
    emu_to_eq: Vec<u16>,
    eq_to_emu: Vec<u16>,
}

impl OpcodeMap {
    pub fn parse(conf: &str) -> OpcodeMap {
        let mut by_name = std::collections::HashMap::new();
        for line in conf.split('\n') {
            if !line.starts_with("OP_") {
                continue;
            }
            let Some(eqpos) = line.find('=') else {
                continue;
            };
            let (name, rest) = (&line[..eqpos], &line[eqpos + 1..]);
            // sscanf("0x%hx")
            let Some(hex) = rest.strip_prefix("0x") else {
                continue;
            };
            let digits: String = hex.chars().take_while(|c| c.is_ascii_hexdigit()).collect();
            let Ok(v) = u32::from_str_radix(&digits, 16) else {
                continue;
            };
            by_name.insert(name.to_string(), v as u16);
        }
        let mut m = OpcodeMap {
            emu_to_eq: vec![0; all_names().count()],
            eq_to_emu: vec![0; 0xFFFF],
        };
        for (i, n) in all_names().enumerate() {
            if let Some(&eq) = by_name.get(n)
                && (eq as usize) < 0xFFFF
            {
                m.emu_to_eq[i] = eq;
                m.eq_to_emu[eq as usize] = i as u16;
            }
        }
        m
    }
    pub fn emu_to_eq(&self, op: EmuOp) -> u16 {
        self.emu_to_eq.get(op.0 as usize).copied().unwrap_or(0)
    }
    pub fn eq_to_emu(&self, wire: u16) -> EmuOp {
        EmuOp(self.eq_to_emu.get(wire as usize).copied().unwrap_or(0))
    }
}

/// utils/patches/patch_RoF2.conf of the NMS-Release tree (copied into data/), plus the
/// extension's lines.
pub fn opcodes() -> &'static OpcodeMap {
    static M: OnceLock<OpcodeMap> = OnceLock::new();
    M.get_or_init(|| {
        let conf = include_str!("../data/patch_RoF2.conf");
        OpcodeMap::parse(&format!("{conf}\n{}", extension().map_or("", |e| e.conf)))
    })
}

/// What an encoder queues: (emu opcode, bytes) per packet.
pub type Encoded = Vec<(EmuOp, Vec<u8>)>;
/// What a decoder hands the server: (emu opcode, emu struct bytes).
pub type Decoded = (EmuOp, Vec<u8>);

/// Opcodes and handlers a server fork adds on top of the stock rof2.cpp. Default: none.
pub struct Extension {
    /// Extra emu opcode names: `names[i]` is `EmuOp(ops::MAX_EMU_OPCODE + i)`.
    pub names: &'static [&'static str],
    /// patch_RoF2.conf lines for them, read after the stock file.
    pub conf: &'static str,
    /// Tried before the stock encoders; `None` falls through to them.
    pub encode: fn(&Context, EmuOp, &[u8]) -> Option<Result<Encoded>>,
    /// Tried before the stock decoders; `None` falls through to them.
    pub decode: fn(EmuOp, &[u8]) -> Option<Result<Decoded>>,
    /// The `Placeable` flag SerializeItem writes for an item id (stock rof2.cpp: always 0).
    pub placeable: fn(u32) -> bool,
}

static EXT: OnceLock<Option<&'static Extension>> = OnceLock::new();

/// Installs the extension. Call it once, before anything else in this crate: the first
/// encode, decode or opcode lookup fixes the set (then this returns `Err`).
pub fn register(ext: &'static Extension) -> std::result::Result<(), &'static str> {
    EXT.set(Some(ext))
        .map_err(|_| "eq_rof2::register: already registered or already in use")
}

/// The registered extension, if any.
pub fn extension() -> Option<&'static Extension> {
    *EXT.get_or_init(|| None)
}

fn all_names() -> impl Iterator<Item = &'static str> {
    ops::NAMES
        .iter()
        .copied()
        .chain(extension().map_or(&[][..], |e| e.names).iter().copied())
}

/// Server -> client. Mirrors `RoF2::Strategy::Encode` (pass-through for untranslated opcodes).
pub fn encode(ctx: &Context, op: EmuOp, data: &[u8]) -> Result<Vec<Packet>> {
    let ext = extension().and_then(|e| (e.encode)(ctx, op, data));
    let out = match ext {
        Some(r) => r?,
        None => encode::encode(ctx, op, data)?,
    };
    Ok(out
        .into_iter()
        .map(|(emu, data)| Packet {
            emu,
            wire: opcodes().emu_to_eq(emu),
            data,
        })
        .collect())
}

/// Client -> server. Maps the wire opcode then runs the decoder; returns the (possibly changed)
/// emu opcode and the emu struct bytes. `Err` where the C++ invalidates the packet.
pub fn decode(wire: u16, data: &[u8]) -> Result<(EmuOp, Vec<u8>)> {
    decode_emu(opcodes().eq_to_emu(wire), data)
}

/// Like [`decode`] but with the emu opcode already resolved (what `Strategy::Decode` receives).
pub fn decode_emu(op: EmuOp, data: &[u8]) -> Result<(EmuOp, Vec<u8>)> {
    extension()
        .and_then(|e| (e.decode)(op, data))
        .unwrap_or_else(|| decode::decode(op, data))
}

/// Whether rof2.cpp has a translator for this opcode (otherwise it passes through unchanged).
/// Extension handlers are not counted.
pub fn has_encoder(op: EmuOp) -> bool {
    encode::ENCODERS.contains(&op)
}

pub fn has_decoder(op: EmuOp) -> bool {
    decode::DECODERS.contains(&op)
}
