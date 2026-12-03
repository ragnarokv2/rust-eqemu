//! `utils/scripts/parse_crashes.pl`: the crash logs of the zones (`logs/*crash_zone*`), one block per
//! different crash with the number of times it is there. Two crashes are the same when their texts have
//! the same length, as in the Perl.
//!
//! The text of a crash is what its log has between a line that names `dbghelp.dll` and the next line
//! that names `CRTStartup`: of each of those lines the part between its first and its second `]`.
//!
//! The Perl goes through the folder in the order the system lists it and stops at the first crash log
//! that gives no text; so does this. A log that cannot be read gives no text.

/// `/needle/i` on bytes; `needle` in lower case.
fn contains_ci(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len())
        .any(|w| w.eq_ignore_ascii_case(needle))
}

/// `/dbghelp.dll/i`: the dot is any byte but a line break.
fn names_dbghelp(line: &[u8]) -> bool {
    line.windows(11).any(|w| {
        w[..7].eq_ignore_ascii_case(b"dbghelp")
            && w[7] != b'\n'
            && w[8..].eq_ignore_ascii_case(b"dll")
    })
}

/// `(split(']', $line))[1]`: what is between the first and the second `]`; nothing when the fields
/// after the first are all empty (Perl drops the empty fields at the end).
fn second_field(line: &[u8]) -> &[u8] {
    let mut fields: Vec<&[u8]> = line.split(|&b| b == b']').collect();
    while fields.last().is_some_and(|f| f.is_empty()) {
        fields.pop();
    }
    fields.get(1).copied().unwrap_or(b"")
}

/// The text of one crash log.
pub fn crash_text(log: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut in_stack = false;
    for line in crate::oplist::lines(log) {
        if contains_ci(line, b"crtstartup") {
            in_stack = false;
        }
        if in_stack {
            out.extend_from_slice(second_field(line));
        }
        if names_dbghelp(line) {
            in_stack = true;
        }
    }
    out
}

/// A Perl string is false when it is empty or `"0"`.
fn truthy(s: &[u8]) -> bool {
    !(s.is_empty() || s == b"0")
}

/// What parse_crashes.pl prints for the files of `logs`, given in the order the folder lists them:
/// (file name, its bytes or `None` when it cannot be read).
pub fn report(files: &[(String, Option<Vec<u8>>)]) -> Vec<u8> {
    let crashes: Vec<Vec<u8>> = files
        .iter()
        .filter(|(name, _)| contains_ci(name.as_bytes(), b"crash_zone"))
        .map(|(_, bytes)| bytes.as_deref().map(crash_text).unwrap_or_default())
        .take_while(|c| truthy(c))
        .collect();
    let mut count: std::collections::HashMap<usize, usize> = std::collections::HashMap::new();
    for c in &crashes {
        *count.entry(c.len()).or_default() += 1;
    }
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for c in &crashes {
        if seen.insert(c.len()) {
            out.extend_from_slice(
                format!(
                    "Crash Occurrence {} Time(s) Length ({}) \n\n",
                    count[&c.len()],
                    c.len()
                )
                .as_bytes(),
            );
            out.extend_from_slice(c);
            out.extend_from_slice(b"\n=========================================\n");
        }
    }
    out
}

/// The files of a folder in the order the system lists them, as `readdir` gives them to the Perl.
pub fn folder(dir: &std::path::Path) -> Vec<(String, Option<Vec<u8>>)> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .map(|e| {
            (
                e.file_name().to_string_lossy().into_owned(),
                std::fs::read(e.path()).ok(),
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_text_of_a_crash() {
        let log = b"[t] [Crash] one\n[t] [Crash] DbgHelp.DLL ...\n[t] [Crash] a]tail\n[t] b\nno bracket\n[t]]x\n[t] __tmainCRTStartup\n[t] [Crash] after\n";
        assert_eq!(crash_text(log), b" [Crash b\n".to_vec());
        // the line that names CRTStartup is not part of it, the one that names dbghelp.dll is not either
        assert_eq!(crash_text(b"dbghelpXdll]a]\nq]w\n"), b"w\n".to_vec());
        assert_eq!(crash_text(b"dbghelp\ndll\nq]w\n"), b"".to_vec());
    }

    #[test]
    fn crashes_of_one_length_are_one_crash() {
        let f = |name: &str, text: &str| {
            (
                name.to_string(),
                Some(format!("dbghelp.dll\n]{text}]\n").into_bytes()),
            )
        };
        let out = report(&[
            f("crash_zone_1.log", "aaa"),
            f("zone_1.log", "not a crash log"),
            f("CRASH_ZONE_2.log", "bbb"),
            f("crash_zone_3.log", "cc"),
            ("crash_zone_4.log".into(), None),
            f("crash_zone_5.log", "never reached"),
        ]);
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "Crash Occurrence 2 Time(s) Length (3) \n\naaa\n=========================================\n\
             Crash Occurrence 1 Time(s) Length (2) \n\ncc\n=========================================\n"
        );
    }
}
