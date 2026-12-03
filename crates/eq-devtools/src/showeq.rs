//! `utils/scripts/import_showeq`: the opcode numbers of ShowEQ's `worldopcodes.xml` and
//! `zoneopcodes.xml` (the lines updated on one date) written into a patch file. The patch file comes
//! out on stdout: a line whose opcode ShowEQ has gets its number and `# ShowEQ <date>`, the others stay
//! (less an older `# ShowEQ <date>` note).
//!
//! Differences from the Perl: the `# Unmatched:` lines at the end are in name order (the Perl prints
//! them in the order of its hash, which changes from run to run); a name is compared as text (the Perl
//! uses it as a pattern, which is the same for a name of letters, digits and `_`).

use regex::bytes::Regex;
use std::collections::BTreeMap;

/// ShowEQ's name for an opcode and the server's.
const FIXES: [(&str, &str); 11] = [
    ("OP_TributeInfo", "OP_SendTributes"),
    ("OP_CancelInvite", "OP_GroupCancelInvite"),
    ("OP_GMFind", "OP_FindPersonRequest"),
    ("OP_CommonMessage", "OP_ChannelMessage"),
    ("OP_FindResponse", "OP_FindPersonReply"),
    ("OP_SpawnRename", "OP_MobRename"),
    ("OP_SendZonePoints", "OP_SendZonepoints"),
    ("OP_RequestZoneChange", "OP_RequestClientZoneChange"),
    ("OP_Lockouts", "OP_LockoutTimerInfo"),
    ("OP_GuildList", "OP_ZoneGuildList"),
    ("OP_Action2", "OP_Damage"),
];

fn chomp(line: &[u8]) -> &[u8] {
    line.strip_suffix(b"\n").unwrap_or(line)
}

/// The opcodes of the two ShowEQ files that carry `updated="<date>"`: name to number (hex digits as
/// written), under the server's names. The date is a pattern, as in the Perl.
pub fn opcodes(date: &str, files: [&[u8]; 2]) -> Result<BTreeMap<Vec<u8>, Vec<u8>>, String> {
    let updated = Regex::new(&format!("(?-u)updated=\"{date}\"")).map_err(|e| e.to_string())?;
    let opcode = Regex::new(r#"(?-u)^.*id="([0-9a-fA-F]+)".*name="(OP_[^"]+)".*$"#).unwrap();
    let mut out = BTreeMap::new();
    for file in files {
        for line in crate::oplist::lines(file) {
            let line = chomp(line);
            if !updated.is_match(line) {
                continue;
            }
            if let Some(c) = opcode.captures(line) {
                out.insert(c[2].to_vec(), c[1].to_vec());
            }
        }
    }
    for (showeq, server) in FIXES {
        if let Some(number) = out.remove(showeq.as_bytes()) {
            out.insert(server.as_bytes().to_vec(), number);
        }
    }
    Ok(out)
}

/// import_showeq: the patch file with ShowEQ's numbers.
pub fn import(date: &str, world: &[u8], zone: &[u8], patch: &[u8]) -> Result<Vec<u8>, String> {
    let mut opcodes = opcodes(date, [world, zone])?;
    let note = Regex::new(r"(?-u)# ShowEQ [0-9/]+").unwrap();
    let mut out = Vec::new();
    for line in crate::oplist::lines(patch) {
        let line = note.replace_all(chomp(line), &b""[..]);
        let found = opcodes
            .keys()
            .find(|op| {
                line.strip_prefix(op.as_slice())
                    .is_some_and(|rest| rest.starts_with(b"=0x"))
            })
            .cloned();
        match found {
            Some(op) => {
                let number = opcodes.remove(&op).unwrap();
                out.extend_from_slice(&op);
                out.extend_from_slice(b"=0x");
                out.extend_from_slice(&number);
                out.extend_from_slice(format!("\t\t\t# ShowEQ {date}\n").as_bytes());
            }
            None => {
                out.extend_from_slice(&line);
                out.push(b'\n');
            }
        }
    }
    for (op, number) in &opcodes {
        out.extend_from_slice(b"# Unmatched: ");
        out.extend_from_slice(op);
        out.extend_from_slice(b"=0x");
        out.extend_from_slice(number);
        out.push(b'\n');
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_by_date_under_the_servers_names() {
        let world = b"<opcode id=\"0aB1\" name=\"OP_SendCharInfo\" updated=\"10/21/09\">\n\
                      <opcode id=\"1111\" name=\"OP_Old\" updated=\"05/12/08\">\n";
        let zone = b"  <opcode id=\"2222\" name=\"OP_GuildList\" implicitlen=\"4\" updated=\"10/21/09\">\r\n\
                     <opcode id=\"zz\" name=\"OP_NotHex\" updated=\"10/21/09\">\n";
        let o = opcodes("10/21/09", [world, zone]).unwrap();
        let text: Vec<(String, String)> = o
            .iter()
            .map(|(k, v)| {
                (
                    String::from_utf8_lossy(k).into_owned(),
                    String::from_utf8_lossy(v).into_owned(),
                )
            })
            .collect();
        assert_eq!(
            text,
            vec![
                ("OP_SendCharInfo".into(), "0aB1".into()),
                ("OP_ZoneGuildList".into(), "2222".into())
            ]
        );
        let patch = b"# a comment\nOP_SendCharInfo=0x0000 # ShowEQ 01/02/03\nOP_Other=0x1234\t# ShowEQ 01/02/03 kept\nOP_SendCharInfo=0x9999";
        assert_eq!(
            String::from_utf8(import("10/21/09", world, zone, patch).unwrap()).unwrap(),
            "# a comment\nOP_SendCharInfo=0x0aB1\t\t\t# ShowEQ 10/21/09\nOP_Other=0x1234\t kept\nOP_SendCharInfo=0x9999\n# Unmatched: OP_ZoneGuildList=0x2222\n"
        );
    }
}
