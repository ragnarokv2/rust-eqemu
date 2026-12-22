//! loginserver/encryption.cpp: eqcrypt_block (DES-CBC, zero key/IV) and the password hash modes.

use des::Des;
use des::cipher::generic_array::GenericArray;
use des::cipher::{BlockDecrypt, BlockEncrypt, KeyInit};
use md5::Md5;
use sha1::Sha1;
use sha2::{Digest, Sha512};

pub const MODE_ARGON2: i32 = 13;
pub const MODE_SCRYPT: i32 = 14;
pub const MD5_LEN: usize = 32;
pub const SHA1_LEN: usize = 40;
pub const SHA512_LEN: usize = 128;

pub fn mode_name(mode: i32) -> &'static str {
    const NAMES: [&str; 14] = [
        "MD5",
        "MD5PassUser",
        "MD5UserPass",
        "MD5Triple",
        "SHA",
        "SHAPassUser",
        "SHAUserPass",
        "SHATriple",
        "SHA512",
        "SHA512PassUser",
        "SHA512UserPass",
        "SHA512Triple",
        "Argon2",
        "SCrypt",
    ];
    usize::try_from(mode - 1)
        .ok()
        .and_then(|i| NAMES.get(i))
        .copied()
        .unwrap_or("")
}

/// eqcrypt_block encrypt: a trailing partial block is zero padded.
pub fn des_encrypt(input: &[u8]) -> Vec<u8> {
    let cipher = Des::new(&GenericArray::from([0u8; 8]));
    let mut buf = input.to_vec();
    buf.resize(input.len().div_ceil(8) * 8, 0);
    let mut prev = [0u8; 8];
    for chunk in buf.chunks_mut(8) {
        for (b, p) in chunk.iter_mut().zip(prev) {
            *b ^= p;
        }
        let block = GenericArray::from_mut_slice(chunk);
        cipher.encrypt_block(block);
        prev.copy_from_slice(chunk);
    }
    buf
}

/// eqcrypt_block decrypt: None unless the input is a whole number of blocks.
pub fn des_decrypt(input: &[u8]) -> Option<Vec<u8>> {
    if !input.len().is_multiple_of(8) {
        return None;
    }
    let cipher = Des::new(&GenericArray::from([0u8; 8]));
    let mut out = input.to_vec();
    let mut prev = [0u8; 8];
    for (chunk, orig) in out.chunks_mut(8).zip(input.chunks(8)) {
        cipher.decrypt_block(GenericArray::from_mut_slice(chunk));
        for (b, p) in chunk.iter_mut().zip(prev) {
            *b ^= p;
        }
        prev.copy_from_slice(orig);
    }
    Some(out)
}

fn hex(d: &[u8]) -> String {
    d.iter().map(|b| format!("{b:02x}")).collect()
}
fn md5(s: &[u8]) -> String {
    hex(&Md5::digest(s))
}
fn sha1(s: &[u8]) -> String {
    hex(&Sha1::digest(s))
}
fn sha512(s: &[u8]) -> String {
    hex(&Sha512::digest(s))
}

/// eqcrypt_hash. Modes 13/14 produce the same string formats as libsodium's crypto_pwhash_str
/// (argon2id, OPSLIMIT/MEMLIMIT_INTERACTIVE) and crypto_pwhash_scryptsalsa208sha256_str ($7$, N=2^14 r=8 p=1).
/// `user` and `pass` are the raw bytes the C++ std::strings hold (a packet's bytes as sent).
pub fn hash<U, P>(user: &U, pass: &P, mode: i32) -> String
where
    U: AsRef<[u8]> + ?Sized,
    P: AsRef<[u8]> + ?Sized,
{
    let (user, pass) = (user.as_ref(), pass.as_ref());
    let join = |a: &[u8], b: &[u8]| [a, b":", b].concat();
    match mode {
        1 => md5(pass),
        2 => md5(&join(pass, user)),
        3 => md5(&join(user, pass)),
        4 => md5((md5(user) + &md5(pass)).as_bytes()),
        5 => sha1(pass),
        6 => sha1(&join(pass, user)),
        7 => sha1(&join(user, pass)),
        8 => sha1((sha1(user) + &sha1(pass)).as_bytes()),
        9 => sha512(pass),
        10 => sha512(&join(pass, user)),
        11 => sha512(&join(user, pass)),
        12 => sha512((sha512(user) + &sha512(pass)).as_bytes()),
        MODE_ARGON2 => {
            use argon2::password_hash::{PasswordHasher, SaltString};
            let params = argon2::Params::new(65536, 2, 1, Some(32)).expect("static params");
            let a =
                argon2::Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, params);
            let salt: [u8; 16] = rand::random();
            SaltString::encode_b64(&salt)
                .and_then(|s| a.hash_password(pass, &s).map(|h| h.to_string()))
                .unwrap_or_default()
        }
        MODE_SCRYPT => {
            use scrypt::password_hash::CustomizedPasswordHasher;
            let salt: [u8; 32] = rand::random();
            let params = scrypt::Params::new(14, 8, 1).expect("static params");
            let h: Result<scrypt::mcf::PasswordHash, _> =
                scrypt::Scrypt::default().hash_password_customized(pass, &salt, None, None, params);
            h.map(|h| h.to_string()).unwrap_or_default()
        }
        _ => String::new(),
    }
}

/// Password hashes running at once. The memory hard modes take 64 MB (argon2id) or 16 MB (scrypt)
/// and tens of milliseconds each; without a limit a burst of logins is as many of them at once.
static HASHERS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(4);

/// glibc raises its mmap threshold to the size of the last freed block (up to 32 MB), so after the
/// first scrypt (16 MB scratch) every later one comes from a per-thread arena that is never trimmed:
/// 4 hashers on the blocking pool held 200 MB after a burst of logins. A fixed threshold makes
/// the scratch an mmap that goes back to the OS when the hash is done. Call once at start.
pub fn return_big_blocks_to_os() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    // SAFETY: mallopt only sets an allocator parameter.
    unsafe {
        libc::mallopt(libc::M_MMAP_THRESHOLD, 1 << 20);
    }
}

/// `hash` off the async runtime. Fixed vs a call in place: a hash took the runtime's thread for
/// its whole run, and every other login, world server and API request waited behind it.
pub async fn hash_bg(user: &[u8], pass: &[u8], mode: i32) -> String {
    let (user, pass) = (user.to_vec(), pass.to_vec());
    let _slot = HASHERS.acquire().await;
    tokio::task::spawn_blocking(move || hash(&user, &pass, mode))
        .await
        .unwrap_or_default()
}

/// `verify` off the async runtime (see `hash_bg`).
pub async fn verify_bg(user: &[u8], pass: &[u8], pwhash: &str, mode: i32) -> bool {
    let (user, pass, pwhash) = (user.to_vec(), pass.to_vec(), pwhash.to_string());
    let _slot = HASHERS.acquire().await;
    tokio::task::spawn_blocking(move || verify(&user, &pass, &pwhash, mode))
        .await
        .unwrap_or(false)
}

/// eqcrypt_verify_hash
pub fn verify<U, P>(user: &U, pass: &P, pwhash: &str, mode: i32) -> bool
where
    U: AsRef<[u8]> + ?Sized,
    P: AsRef<[u8]> + ?Sized,
{
    let pass = pass.as_ref();
    // Fixed vs C++: new and changed account passwords are SCrypt whatever `security.mode` says, but
    // were checked in that mode: under the default (13, Argon2) an account logged in once and never
    // again. A world admin stored as Argon2 (every upgraded hash is one) was locked out the same way in modes
    // 1 to 12. Both strings say what they are.
    let mode = if pwhash.starts_with("$7$") {
        MODE_SCRYPT
    } else if pwhash.starts_with("$argon2") {
        MODE_ARGON2
    } else {
        mode
    };
    match mode {
        MODE_ARGON2 => {
            use argon2::password_hash::{PasswordHash, PasswordVerifier};
            PasswordHash::new(pwhash)
                .is_ok_and(|h| argon2::Argon2::default().verify_password(pass, &h).is_ok())
        }
        MODE_SCRYPT => {
            use scrypt::password_hash::PasswordVerifier;
            let Ok(h) = scrypt::mcf::PasswordHashRef::new(pwhash) else {
                return false;
            };
            // shortcut: libsodium has no cap; we refuse N > 2^20 (1 GiB at r=8) rather than hang on a bad row.
            if pwhash.as_bytes().get(3).is_none_or(|&c| c > b'I') {
                return false;
            }
            scrypt::Scrypt::default().verify_password(pass, h).is_ok()
        }
        _ => {
            let h = hash(user, pass, mode);
            // C++ compares "" == "" as a match for unknown modes too
            h == pwhash
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn non_ascii_password_hashes_the_raw_bytes() {
        // eqcrypt_hash hashes the std::string's bytes: md5 of the single byte E9 (python hashlib),
        // not of its UTF-8 form C3 A9
        assert_eq!(hash("u", b"\xe9", 1), "3406877694691ddd1dfb0aca54681407");
        assert_eq!(hash("u", b"\xe9pw", 3), "52c76759d0387ef65a56b6f047aa124c");
        let h = hash("u", b"\xe9", MODE_SCRYPT);
        assert!(verify("u", b"\xe9", &h, MODE_SCRYPT));
        assert!(!verify("u", "\u{e9}", &h, MODE_SCRYPT));
    }

    #[test]
    fn des_known_vectors() {
        // classic DES vector: zero key, zero block
        assert_eq!(
            des_encrypt(&[0; 8]),
            [0x8c, 0xa6, 0x4d, 0xe9, 0xc1, 0xb1, 0x23, 0xa7]
        );
        // openssl enc -des-cbc -K 0 -iv 0 -nopad of "testuser\0secret12\0" zero padded to 24
        let plain = b"testuser\0secret12\0";
        let enc = des_encrypt(plain);
        assert_eq!(
            enc,
            [
                0x45, 0x51, 0x18, 0xb1, 0xa1, 0x49, 0x4e, 0x8e, 0x74, 0xe1, 0xce, 0xac, 0x5b, 0xfc,
                0xe9, 0x88, 0x5a, 0x96, 0x26, 0xb6, 0xda, 0xf7, 0xde, 0x96
            ]
        );
        let dec = des_decrypt(&enc).unwrap();
        assert_eq!(&dec[..plain.len()], plain);
        assert!(dec[plain.len()..].iter().all(|&b| b == 0));
        assert!(des_decrypt(&enc[..7]).is_none());
    }

    /// A stored SCrypt or Argon2 string is checked as what it is in every `security.mode`, a legacy one in the mode asked
    #[test]
    fn a_stored_hash_says_how_it_is_checked() {
        for stored in [MODE_ARGON2, MODE_SCRYPT] {
            let h = hash("u", "pw", stored);
            for mode in [1, 9, MODE_ARGON2, MODE_SCRYPT] {
                assert!(verify("u", "pw", &h, mode), "{stored} in {mode}");
                assert!(!verify("u", "bad", &h, mode), "{stored} in {mode}");
            }
        }
        assert!(verify("u", "pw", &hash("u", "pw", 1), 1));
        assert!(!verify("u", "pw", &hash("u", "pw", 1), MODE_ARGON2));
    }

    #[test]
    fn scrypt_verifies_libsodium_hash() {
        // made with libsodium's crypto_pwhash_scryptsalsa208sha256_str (the server's libsodium.dll)
        let h = "$7$C6..../....3zplS4NvcYBDISG7QT3ku/jC32gzmdA6ZwFTBRcw9R2$NQauy6rbcbHH1Sjl.Kdew.mRv3BRk6oIhcU85etUX66";
        assert!(verify("x", "hunter2", h, MODE_SCRYPT));
        assert!(!verify("x", "hunter3", h, MODE_SCRYPT));
        assert!(!verify("x", "hunter2", "garbage", MODE_SCRYPT));
        assert!(!verify("x", "hunter2", "$7$", MODE_SCRYPT));
        assert!(!verify("x", "hunter2", "$7$z", MODE_SCRYPT));
    }

    #[test]
    fn scrypt_hash_has_libsodium_shape_and_verifies() {
        let h = hash("u", "pw", MODE_SCRYPT);
        eprintln!("generated scrypt: {h}");
        assert!(h.starts_with("$7$C6..../....") && h.len() == 101, "{h}");
        assert!(verify("u", "pw", &h, MODE_SCRYPT));
    }

    #[test]
    fn argon2_verifies_libsodium_hash() {
        // made with libsodium's crypto_pwhash_str (OPSLIMIT/MEMLIMIT_INTERACTIVE)
        let h = "$argon2id$v=19$m=65536,t=2,p=1$GC7K/Q487zot4wOP+f5f6g$qULZQ603c0eFz1fxHrPmbIVNE1BCXOOLLrx2ztofSAw";
        assert!(verify("x", "hunter2", h, MODE_ARGON2));
        assert!(!verify("x", "nope", h, MODE_ARGON2));
        let mine = hash("x", "pw", MODE_ARGON2);
        eprintln!("generated argon2: {mine}");
        assert!(mine.starts_with("$argon2id$v=19$m=65536,t=2,p=1$"));
        assert!(verify("x", "pw", &mine, MODE_ARGON2));
    }

    #[test]
    fn legacy_modes() {
        assert_eq!(hash("u", "p", 1), "83878c91171338902e0fe0fb97a8c47a");
        assert_eq!(hash("u", "p", 3), md5(b"u:p"));
        assert_eq!(hash("u", "p", 5).len(), SHA1_LEN);
        assert_eq!(hash("u", "p", 9).len(), SHA512_LEN);
        assert_eq!(hash("u", "p", 4), md5((md5(b"u") + &md5(b"p")).as_bytes()));
        assert!(verify("u", "p", &hash("u", "p", 7), 7));
        assert_eq!(mode_name(14), "SCrypt");
        assert_eq!(mode_name(0), "");
    }

    fn rss_kb() -> u64 {
        let s = std::fs::read_to_string("/proc/self/status").unwrap();
        let l = s.lines().find(|l| l.starts_with("VmRSS:")).unwrap();
        l.split_whitespace().nth(1).unwrap().parse().unwrap()
    }

    /// Memory held after bursts of logins: `cargo test -p rust-login --release -- --ignored --nocapture rss_after`.
    /// Linux only. The memory hard hash must not leave its working set in the process after the burst.
    #[test]
    #[ignore]
    fn rss_after_login_bursts() {
        return_big_blocks_to_os();
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap();
        let h = hash("u", b"pw", MODE_SCRYPT);
        let before = rss_kb();
        let mut peak = 0;
        for _ in 0..20 {
            rt.block_on(async {
                let mut j = tokio::task::JoinSet::new();
                for _ in 0..30 {
                    let h = h.clone();
                    j.spawn(async move { verify_bg(b"u", b"pw", &h, MODE_SCRYPT).await });
                }
                while let Some(r) = j.join_next().await {
                    assert!(r.unwrap());
                }
            });
            peak = peak.max(rss_kb());
        }
        let after = rss_kb();
        eprintln!("rss_kb before={before} peak={peak} after={after}");
        assert!(
            after < before + 40 * 1024,
            "login hashing keeps {} KB",
            after - before
        );
    }
}
