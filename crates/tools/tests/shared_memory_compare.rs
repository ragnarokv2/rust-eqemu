//! Runs upstream EQEmu's shared_memory.exe and the Rust shared_memory against the local
//! server's database, each writing into its own scratch dir under target/, and compares the
//! items and spells files byte for byte. Both take the named mutex `EQEmuMutex_<name>` for the
//! duration of a load, so do not run it while a server is loading shared memory.
use std::io::Read;
use std::path::Path;
use std::process::Command;

fn server() -> String {
    std::env::var("EQEMU_SERVER_DIR").unwrap_or_else(|_| r"C:\eqdev\server".into())
}

/// shared_memory.exe built from upstream EQEmu 1d9cb5c (its DLLs sit beside it).
fn upstream_exe() -> String {
    std::env::var("EQEMU_UPSTREAM_SHARED_MEMORY").unwrap_or_else(|_| {
        r"C:\eqdev\scratch-upstream-build\build\bin\RelWithDebInfo\shared_memory.exe".into()
    })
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
fn output_is_byte_identical_to_upstream() {
    let cfg = Path::new(&server()).join("eqemu_config.json");
    if !cfg.is_file() || !Path::new(&upstream_exe()).is_file() {
        eprintln!("skipped: needs a local server config and the upstream shared_memory.exe");
        return;
    }
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("shm-test");
    let _ = std::fs::remove_dir_all(&root);
    let (up, rs) = (root.join("up"), root.join("rs"));
    std::fs::create_dir_all(up.join("out")).unwrap();
    std::fs::create_dir_all(rs.join("out")).unwrap();
    // The upstream exe has no output flag: it reads eqemu_config.json from its working
    // directory, so give it a copy of the server's whose shared_memory dir is the scratch one.
    let mut j: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&cfg).unwrap()).unwrap();
    j["server"]["directories"]["shared_memory"] =
        format!("{}/out/", up.display().to_string().replace('\\', "/")).into();
    let up_cfg = up.join("eqemu_config.json");
    std::fs::write(&up_cfg, serde_json::to_string(&j).unwrap()).unwrap();
    let status = Command::new(upstream_exe())
        .current_dir(&up)
        .status()
        .unwrap();
    std::fs::remove_file(&up_cfg).unwrap(); // holds the database login
    assert!(status.success(), "upstream shared_memory failed");

    let status = Command::new(env!("CARGO_BIN_EXE_shared_memory"))
        .current_dir(server()) // for eqemu_config.json only; output goes to --shared-dir
        .arg(format!(
            "--shared-dir={}/out/",
            rs.display().to_string().replace('\\', "/")
        ))
        .status()
        .unwrap();
    assert!(status.success());
    for f in ["spells", "items"] {
        let d = first_diff(&up.join("out").join(f), &rs.join("out").join(f));
        assert_eq!(
            d, None,
            "{f} differs from the upstream output at byte {d:?}"
        );
    }
    let _ = std::fs::remove_dir_all(&root);
}
