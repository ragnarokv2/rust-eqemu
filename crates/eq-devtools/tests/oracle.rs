//! The tools against the programs they replace. The files of `tests/data` are inputs and what
//! upstream's own `oplist_to_conf.pl`, `conf_to_oplist.pl` (perl 5) and `struct_fields.sh` (GNU sed,
//! `LC_ALL=C`) wrote for them, in that order: `conf_to_oplist.pl` ran in the folder
//! `oplist_to_conf.pl` had run in. Each output must be the same bytes.
//!
//! * `up_*`: upstream's `utils/scripts/opcode_scripts/opcodelist.txt` and `patch_OLD.conf`
//! * `named_*`: an opcode list with names (two blanks after the number) and `patch_RoF2.conf`
//! * `odd_*`: lines the two scripts were not written for (no number, no name, lower case, a line
//!   without a line break at the end, bytes above 0x7f)
//!
//! Further down: `parse_crashes.pl`, `import_showeq` (perl 5), the Go program `xmltojson` and the page
//! `combat-sim` (node 22), each with its own files.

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
        "parse-crashes",
        "import-showeq",
        "xmltojson",
        "import-13th-floor",
        "combat-sim",
    ] {
        assert!(text.contains(tool), "{tool} is not in the list");
    }
}

/// parse_crashes.pl. `tests/data/crashes/<case>`: a `logs` folder, the names in the order Perl's
/// `readdir` listed them when the script ran (`order.txt`: the output depends on it), and what the
/// script printed (`expected.txt`).
#[test]
fn parse_crashes_prints_what_the_perl_printed() {
    use eq_devtools::crashes;
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/crashes");
    for case in ["one", "two", "none"] {
        let dir = root.join(case);
        let order = String::from_utf8(std::fs::read(dir.join("order.txt")).unwrap()).unwrap();
        let files: Vec<(String, Option<Vec<u8>>)> = order
            .lines()
            .map(|name| {
                (
                    name.to_string(),
                    std::fs::read(dir.join("logs").join(name)).ok(),
                )
            })
            .collect();
        let want = std::fs::read(dir.join("expected.txt")).unwrap();
        same(case, "parse-crashes", &crashes::report(&files), &want);

        // the program, in a folder of its own: what the library gives for the order that folder lists
        let d = scratch(&format!("crashes-{case}"));
        std::fs::create_dir(d.join("logs")).unwrap();
        for (name, bytes) in &files {
            if let Some(b) = bytes.as_ref().filter(|_| name != "." && name != "..") {
                std::fs::write(d.join("logs").join(name), b).unwrap();
            }
        }
        let o = Command::new(env!("CARGO_BIN_EXE_eq-devtools"))
            .arg("parse-crashes")
            .current_dir(&d)
            .output()
            .unwrap();
        assert!(o.status.success());
        same(
            case,
            "program",
            &o.stdout,
            &crashes::report(&crashes::folder(&d.join("logs"))),
        );
        std::fs::remove_dir_all(&d).unwrap();
    }
    // without a logs folder: nothing, as the Perl
    let d = scratch("crashes-nologs");
    let o = Command::new(env!("CARGO_BIN_EXE_eq-devtools"))
        .arg("parse-crashes")
        .current_dir(&d)
        .output()
        .unwrap();
    assert!(o.status.success() && o.stdout.is_empty());
    std::fs::remove_dir_all(&d).unwrap();
}

/// import_showeq. `tests/data/showeq`: the two ShowEQ files, a patch file and what the Perl printed for
/// `import_showeq 10/21/09 patch.conf`, its `# Unmatched:` lines sorted (the Perl prints those in the
/// order of a hash).
#[test]
fn import_showeq_prints_what_the_perl_printed() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/showeq");
    let read = |f: &str| std::fs::read(dir.join(f)).unwrap();
    let want = read("expected.txt");
    let got = eq_devtools::showeq::import(
        "10/21/09",
        &read("worldopcodes.xml"),
        &read("zoneopcodes.xml"),
        &read("patch.conf"),
    );
    same("showeq", "library", &got.unwrap(), &want);

    let exe = env!("CARGO_BIN_EXE_eq-devtools");
    let o = Command::new(exe)
        .args(["import-showeq", "10/21/09", "patch.conf"])
        .current_dir(&dir)
        .output()
        .unwrap();
    assert!(o.status.success());
    same("showeq", "program", &o.stdout, &want);
    // a date no line carries: the patch file as it is (less its ShowEQ notes)
    let o = Command::new(exe)
        .args(["import-showeq", "01/01/01", "patch.conf"])
        .current_dir(&dir)
        .output()
        .unwrap();
    assert!(o.status.success());
    assert!(!String::from_utf8_lossy(&o.stdout).contains("# ShowEQ 0"));
    // its 19 lines (the last has no line break in the file and gets one)
    assert_eq!(o.stdout.iter().filter(|&&b| b == b'\n').count(), 19);
    // without the patch file, and in a folder without the ShowEQ files
    let o = Command::new(exe)
        .args(["import-showeq", "10/21/09"])
        .current_dir(&dir)
        .output()
        .unwrap();
    assert!(!o.status.success());
    let d = scratch("showeq-empty");
    let o = Command::new(exe)
        .args(["import-showeq", "10/21/09", "patch.conf"])
        .current_dir(&d)
        .output()
        .unwrap();
    assert!(!o.status.success());
    assert!(String::from_utf8_lossy(&o.stderr).contains("Unable to open worldopcodes.xml"));
    std::fs::remove_dir_all(&d).unwrap();
}

/// A JSON text's lines without the comma at their end, sorted: the layout of a file whatever the order
/// of its members.
fn layout(json: &str) -> Vec<&str> {
    let mut l: Vec<&str> = json.split('\n').map(|l| l.trim_end_matches(',')).collect();
    l.sort_unstable();
    l
}

/// xmltojson. `tests/data/xmltojson.json`: 430 texts of an `eqemu_config.xml` (130 written by hand, one
/// of them the old template; 300 damaged at random from those) with what upstream's Go program,
/// built here with go 1.26 and goxml2json 1.1.0, did with each: its exit code, what it printed and the
/// `eqemu_config.json` it wrote. The Go writes the members of an object in the order of a Go map, so
/// the files are compared as JSON values and by their lines.
#[test]
fn xmltojson_does_what_the_go_did() {
    let cases: serde_json::Value =
        serde_json::from_slice(&data("xmltojson.json")).expect("xmltojson.json");
    let cases = cases.as_array().unwrap();
    let (mut written, mut refused) = (0, 0);
    for c in cases {
        let name = c["name"].as_str().unwrap();
        let hex = c["xml"].as_str().unwrap();
        let xml: Vec<u8> = (0..hex.len() / 2)
            .map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap())
            .collect();
        let got = eq_devtools::xmltojson::convert(&xml);
        match c["json"].as_str() {
            Some(want) => {
                let got =
                    got.unwrap_or_else(|e| panic!("{name}: the Go wrote a file, this says {e}"));
                assert_eq!(c["exit"], 0, "{name}");
                assert_eq!(got.locked, c["stdout"] == "Locked!\n", "{name}: Locked!");
                let (a, b): (serde_json::Value, serde_json::Value) = (
                    serde_json::from_str(&got.json).unwrap(),
                    serde_json::from_str(want).unwrap(),
                );
                assert_eq!(a, b, "{name}");
                assert_eq!(layout(&got.json), layout(want), "{name}");
                written += 1;
            }
            None => {
                let e = got
                    .err()
                    .unwrap_or_else(|| panic!("{name}: the Go wrote no file, this does"));
                assert_eq!(c["exit"], 1, "{name}");
                // one message of the Go for all of them; this one names an encoding it does not read
                assert_eq!(c["stdout"], "Server element not found\n", "{name}");
                assert!(
                    e == "Server element not found" || e.contains("encoding"),
                    "{name}: {e}"
                );
                refused += 1;
            }
        }
    }
    assert_eq!((cases.len(), written, refused), (430, 100, 330));
}

/// The program in a server folder: the old template (the first case of the file) becomes the
/// `eqemu_config.json` the servers read.
#[test]
fn xmltojson_writes_the_config_of_the_folder() {
    let cases: serde_json::Value = serde_json::from_slice(&data("xmltojson.json")).unwrap();
    let case = cases
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == "locked")
        .unwrap();
    let hex = case["xml"].as_str().unwrap();
    let xml: Vec<u8> = (0..hex.len() / 2)
        .map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap())
        .collect();
    let exe = env!("CARGO_BIN_EXE_eq-devtools");
    let d = scratch("xmltojson");
    // without the file
    let o = Command::new(exe)
        .arg("xmltojson")
        .current_dir(&d)
        .output()
        .unwrap();
    assert!(!o.status.success());
    assert!(String::from_utf8_lossy(&o.stdout).starts_with("Failed to open eqemu_config.xml:"));
    std::fs::write(d.join("eqemu_config.xml"), &xml).unwrap();
    let o = Command::new(exe)
        .arg("xmltojson")
        .current_dir(&d)
        .output()
        .unwrap();
    assert!(o.status.success());
    assert_eq!(String::from_utf8_lossy(&o.stdout), "Locked!\n");
    let json: serde_json::Value =
        serde_json::from_slice(&std::fs::read(d.join("eqemu_config.json")).unwrap()).unwrap();
    let want: serde_json::Value = serde_json::from_str(case["json"].as_str().unwrap()).unwrap();
    assert_eq!(json, want);
    let s = &json["server"];
    assert_eq!(s["world"]["locked"], "true");
    assert_eq!(s["world"]["tcp"]["-port"], "9000");
    assert_eq!(s["database"]["db"], "eq");
    // the three elements of the template that hold only comments are gone
    assert!(
        s.get("launcher").is_none() && s.get("files").is_none() && s.get("directories").is_none()
    );
    std::fs::remove_dir_all(&d).unwrap();
}

/// combat-sim. `tests/data/combat/expected.txt` is what `oracle.js` (same folder) printed under node
/// 22: it runs upstream's `utils/combat-sim/app.js` as it is, with a stand-in for angular and the
/// two values of `Math.random` given, one round at a time. 19 x 19 pairs of offense and mitigation,
/// 12 x 12 pairs of random numbers for each, and 28 values for `parseInt`.
#[test]
fn combat_sim_rolls_what_the_page_rolled() {
    use eq_devtools::combat;
    let text = String::from_utf8(data("combat/expected.txt")).unwrap();
    let num = |t: &str| t.parse::<f64>().unwrap_or_else(|_| panic!("{t}"));
    let mut randoms = Vec::new();
    let (mut rounds, mut none, mut ints) = (0, 0, 0);
    for line in text.lines() {
        let f: Vec<&str> = line.split(' ').collect();
        match f[0] {
            "randoms" => randoms = f[1..].iter().map(|t| num(t)).collect(),
            "round" => {
                let (offense, mitigation) = (num(f[1]), num(f[2]));
                let want: Vec<&str> = f[3].split(',').collect();
                assert_eq!(want.len(), randoms.len() * randoms.len());
                for (i, want) in want.iter().enumerate() {
                    let (r1, r2) = (randoms[i / randoms.len()], randoms[i % randoms.len()]);
                    let got = match combat::round(offense, mitigation, r1, r2) {
                        Some(roll) => roll.to_string(),
                        None => "none".to_string(),
                    };
                    assert_eq!(
                        &got, want,
                        "offense {offense} mitigation {mitigation} randoms {r1} {r2}"
                    );
                    rounds += 1;
                    none += usize::from(got == "none");
                }
            }
            "parseint" => {
                let (got, want) = (combat::parse_int(num(f[1])), num(f[2]));
                assert!(
                    got == want || (got.is_nan() && want.is_nan()),
                    "parseInt({}): {got}, not {want}",
                    f[1]
                );
                ints += 1;
            }
            _ => assert!(line.starts_with('#'), "{line}"),
        }
    }
    assert_eq!((rounds, ints), (19 * 19 * 144, 28));
    // the rounds of the page that fail are in the file too
    assert!(none > 0 && none < rounds, "{none}");
}

#[test]
fn combat_sim_counts_the_rounds_it_is_asked_for() {
    use eq_devtools::combat;
    // every round of 100 against 100 gives a roll
    let mut state = 0x2545_f491_4f6c_dd1du64;
    let random = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 11) as f64 / (1u64 << 53) as f64
    };
    let (counts, none) = combat::run(100.0, 100.0, 5000, random);
    assert_eq!((counts.iter().sum::<u64>(), none), (5000, 0));
    assert!(counts.iter().all(|n| *n > 0), "{counts:?}");
    let report = combat::report(&counts, none);
    assert_eq!(report.lines().count(), 20);
    assert_eq!(report.lines().next().unwrap(), format!("D1\t{}", counts[0]));
    // -5 and -5: offense + mitigation + 10 is 0 and the page's round fails every time
    let (counts, none) = combat::run(-5.0, -5.0, 7, || 0.5);
    assert_eq!((counts.iter().sum::<u64>(), none), (0, 7));
    assert!(combat::report(&counts, none).ends_with("D20\t0\n7 rounds gave no roll\n"));

    // the program
    let exe = env!("CARGO_BIN_EXE_eq-devtools");
    let o = Command::new(exe)
        .args(["combat-sim", "100", "100", "300"])
        .output()
        .unwrap();
    assert!(o.status.success());
    let text = String::from_utf8(o.stdout).unwrap();
    let total: u64 = text
        .lines()
        .map(|l| l.split('\t').nth(1).unwrap().parse::<u64>().unwrap())
        .sum();
    assert_eq!((text.lines().count(), total), (20, 300));
    for bad in [
        &["combat-sim"][..],
        &["combat-sim", "100", "x"],
        &["combat-sim", "1", "1", "-3"],
    ] {
        assert!(
            !Command::new(exe)
                .args(bad)
                .output()
                .unwrap()
                .status
                .success(),
            "{bad:?}"
        );
    }
}
