//! The tools against the programs they replace. The files of `tests/data` are inputs and what
//! upstream's own `oplist_to_conf.pl`, `conf_to_oplist.pl` (perl 5) and `struct_fields.sh` (GNU sed,
//! `LC_ALL=C`) wrote for them, in that order: `conf_to_oplist.pl` ran in the folder
//! `oplist_to_conf.pl` had run in. Each output must be the same bytes.
//!
//! * `up_*`: upstream's `utils/scripts/opcode_scripts/opcodelist.txt` and `patch_OLD.conf`
//! * `named_*`: an opcode list with names (two blanks after the number) and `patch_RoF2.conf`
//! * `odd_*`: lines the two scripts were not written for (no number, no name, lower case, a line
//!   without a line break at the end, bytes above 0x7f)

use eq_devtools::oplist;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn data(name: &str) -> Vec<u8> {
    let p = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data")
        .join(name);
    std::fs::read(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

fn same(case: &str, what: &str, got: &[u8], want: &[u8]) {
    if got == want {
        return;
    }
    let (g, w) = (oplist::lines(got), oplist::lines(want));
    let at = g
        .iter()
        .zip(&w)
        .position(|(a, b)| a != b)
        .unwrap_or(g.len().min(w.len()));
    let show = |l: Option<&&[u8]>| l.map(|l| String::from_utf8_lossy(l).into_owned());
    panic!(
        "{case} {what}: line {} differs ({} lines, {} expected)\n  got  {:?}\n  want {:?}",
        at + 1,
        g.len(),
        w.len(),
        show(g.get(at)),
        show(w.get(at))
    );
}

const CASES: [&str; 3] = ["up", "named", "odd"];

#[test]
fn the_opcode_list_tools_write_what_the_perl_wrote() {
    for case in CASES {
        let list = data(&format!("{case}_opcodelist.txt"));
        let patch = data(&format!("{case}_patch_OLD.conf"));
        same(
            case,
            "patch_NEW.conf",
            &oplist::oplist_to_conf(&list, &patch),
            &data(&format!("{case}.expected.patch_NEW.conf")),
        );
        same(
            case,
            "opcodelist.txt",
            &oplist::conf_to_oplist(&list, &patch),
            &data(&format!("{case}.expected.opcodelist.txt")),
        );
    }
}

fn scratch(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("eq-devtools-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// The program itself, run in a folder as the Perl is: it reads and writes the files by their fixed
/// names in the current folder.
#[test]
fn the_program_rewrites_the_files_of_its_folder() {
    let exe = env!("CARGO_BIN_EXE_eq-devtools");
    for case in CASES {
        let d = scratch(case);
        std::fs::write(
            d.join("opcodelist.txt"),
            data(&format!("{case}_opcodelist.txt")),
        )
        .unwrap();
        std::fs::write(
            d.join("patch_OLD.conf"),
            data(&format!("{case}_patch_OLD.conf")),
        )
        .unwrap();
        for (tool, file) in [
            ("oplist-to-conf", "patch_NEW.conf"),
            ("conf-to-oplist", "opcodelist.txt"),
        ] {
            let s = Command::new(exe)
                .arg(tool)
                .current_dir(&d)
                .status()
                .unwrap();
            assert!(s.success(), "{case} {tool}: {s}");
            same(
                case,
                file,
                &std::fs::read(d.join(file)).unwrap(),
                &data(&format!("{case}.expected.{file}")),
            );
        }
        // the patch file it read is as it was
        assert_eq!(
            std::fs::read(d.join("patch_OLD.conf")).unwrap(),
            data(&format!("{case}_patch_OLD.conf"))
        );
        std::fs::remove_dir_all(&d).unwrap();
    }
    // without the files: the Perl's message and a failing exit
    let d = scratch("empty");
    let o = Command::new(exe)
        .arg("conf-to-oplist")
        .current_dir(&d)
        .output()
        .unwrap();
    assert!(!o.status.success());
    assert!(String::from_utf8_lossy(&o.stderr).contains("Failed to open file"));
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn struct_fields_writes_what_sed_wrote() {
    let (input, want) = (data("struct_fields.in"), data("struct_fields.expected"));
    same(
        "struct_fields",
        "library",
        &oplist::struct_fields(&input),
        &want,
    );

    use std::io::Write as _;
    let mut c = Command::new(env!("CARGO_BIN_EXE_eq-devtools"))
        .arg("struct-fields")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = c.stdin.take().unwrap();
    let text = input.clone();
    let w = std::thread::spawn(move || stdin.write_all(&text).unwrap());
    let o = c.wait_with_output().unwrap();
    w.join().unwrap();
    assert!(o.status.success());
    same("struct_fields", "program", &o.stdout, &want);
}

#[test]
fn a_name_that_is_no_tool_fails() {
    let exe = env!("CARGO_BIN_EXE_eq-devtools");
    let o = Command::new(exe).arg("no-such-tool").output().unwrap();
    assert!(!o.status.success());
    // without a name: the list of the tools, one per upstream file
    let o = Command::new(exe).output().unwrap();
    assert!(o.status.success());
    let text = String::from_utf8_lossy(&o.stdout).into_owned();
    for tool in [
        "conf-to-oplist",
        "oplist-to-conf",
        "struct-fields",
        "export-spells",
        "import-spells",
    ] {
        assert!(text.contains(tool), "{tool} is not in the list");
    }
}
