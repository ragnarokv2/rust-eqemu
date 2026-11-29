//! Runs the Rust shared_memory against the local server's database, writing into
//! target/shm-test, and compares the output byte for byte with the files the C++
//! shared_memory.exe wrote to C:/eqdev/server/shared (read only).
use std::io::Read;
use std::path::Path;
use std::process::Command;

fn server() -> String {
    std::env::var("EQEMU_SERVER_DIR").unwrap_or_else(|_| r"C:\eqdev\server".into())
}

fn first_diff(a: &Path, b: &Path) -> Option<u64> {
    let (mut fa, mut fb) = (
        std::fs::File::open(a).unwrap(),
        std::fs::File::open(b).unwrap(),
    );
    let (mut ba, mut bb) = (vec![0u8; 1 << 22], vec![0u8; 1 << 22]);
    let mut pos = 0u64;
    loop {
        let na = fa.read(&mut ba).unwrap();
        let mut nb = 0;
        while nb < na {
            let n = fb.read(&mut bb[nb..na]).unwrap();
            if n == 0 {
                break;
            }
            nb += n;
        }
        if na != nb {
            return Some(pos + na.min(nb) as u64);
        }
        if na == 0 {
            return if fb.read(&mut bb[..1]).unwrap() == 0 {
                None
            } else {
                Some(pos)
            };
        }
        if let Some(i) = ba[..na].iter().zip(&bb[..na]).position(|(x, y)| x != y) {
            return Some(pos + i as u64);
        }
        pos += na as u64;
    }
}

#[test]
fn output_is_byte_identical_to_cpp() {
    if !Path::new(&server()).join("eqemu_config.json").is_file() {
        eprintln!("skipped: no local server at {}", server());
        return;
    }
    let out = Path::new(env!("CARGO_TARGET_TMPDIR")).join("shm-test");
    std::fs::create_dir_all(&out).unwrap();
    for f in ["items", "spells"] {
        let _ = std::fs::remove_file(out.join(f));
    }
    let status = Command::new(env!("CARGO_BIN_EXE_shared_memory"))
        .current_dir(&server()) // for eqemu_config.json only; output goes to --shared-dir
        // forward slashes: the dir is part of a kernel mutex name, where a backslash is invalid (C++ too)
        .arg(format!(
            "--shared-dir={}/",
            out.display().to_string().replace('\\', "/")
        ))
        .status()
        .unwrap();
    assert!(status.success());
    for f in ["spells", "items"] {
        let d = first_diff(&Path::new(&server()).join("shared").join(f), &out.join(f));
        assert_eq!(d, None, "{f} differs from the C++ output at byte {d:?}");
    }
}
