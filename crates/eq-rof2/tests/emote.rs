//! `/emote`: the zone sends the emote at its real length (type, name and text) and the RoF2 encoder reads the text
//! as a C string, like `ENCODE(OP_Emote)` (it used to demand a whole 1028 byte `Emote_Struct`, so nobody saw an emote).

use eq_rof2::{Context, encode, ops};

#[test]
fn an_emote_at_its_real_length_is_encoded() {
    let mut d = 0u32.to_le_bytes().to_vec();
    d.extend(b"Walker waves\0");
    let out = encode(&Context::default(), ops::OP_Emote, &d).unwrap();
    assert_eq!(out.len(), 1);
    assert_eq!(
        out[0].data,
        [&[0u8, 0, 0, 0][..], b"Walker waves\0"].concat()
    );
    // a packet with no room for the type is refused, not read past its end
    assert!(encode(&Context::default(), ops::OP_Emote, &[1, 2]).is_err());
}
