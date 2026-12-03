//! `utils/scripts/opcode_scripts/conf_to_oplist.pl` and `oplist_to_conf.pl`: the opcode list of the
//! opcode spreadsheet (`opcodelist.txt`: a number, then a name) and a patch file (`patch_OLD.conf`:
//! `OP_Name=0x1234`), one written from the other. Both work on the files of the current folder, as the
//! Perl does, and on bytes: what is not ASCII passes through unchanged.

/// Perl's `split(/sep/, $line)`: the fields between the separators, the empty ones at the end dropped.
fn split<'a>(line: &'a [u8], sep: &[u8]) -> Vec<&'a [u8]> {
    let mut out = Vec::new();
    let (mut start, mut i) = (0, 0);
    while i + sep.len() <= line.len() {
        if &line[i..i + sep.len()] == sep {
            out.push(&line[start..i]);
            i += sep.len();
            start = i;
        } else {
            i += 1;
        }
    }
    out.push(&line[start..]);
    while out.last().is_some_and(|f| f.is_empty()) {
        out.pop();
    }
    out
}

/// The lines of a file as Perl's `<FILE>` gives them: each with its line break, the last maybe without.
pub fn lines(text: &[u8]) -> Vec<&[u8]> {
    text.split_inclusive(|&b| b == b'\n').collect()
}

/// The first six bytes (what `$a[0].$a[1]...$a[5]` of `split(//, ...)` joins), in lower case.
fn first6(s: &[u8]) -> Vec<u8> {
    s[..s.len().min(6)].to_ascii_lowercase()
}

/// A Perl string is false when it is empty or `"0"`.
fn truthy(s: &[u8]) -> bool {
    !(s.is_empty() || s == b"0")
}

/// conf_to_oplist.pl: the new `opcodelist.txt`. Every line of the old one keeps its first six bytes (the
/// number, in lower case), followed by three spaces and the name the patch file has for that number
/// (the last line of the patch file with it), or by nothing.
pub fn conf_to_oplist(opcodelist: &[u8], patch: &[u8]) -> Vec<u8> {
    let mut names: std::collections::HashMap<Vec<u8>, &[u8]> = std::collections::HashMap::new();
    for line in lines(patch) {
        let f = split(line, b"=");
        if f.len() > 1 {
            names.insert(first6(f[1]), f[0]);
        }
    }
    let mut out = Vec::new();
    for line in lines(opcodelist) {
        let cur = first6(line);
        out.extend_from_slice(&cur);
        out.extend_from_slice(b"   ");
        if let Some(name) = names.get(&cur).filter(|n| truthy(n)) {
            out.extend_from_slice(name);
        }
        out.push(b'\n');
    }
    out
}

/// `\s` of a Perl byte string.
fn is_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0c | 0x0b)
}

/// `/^OP_(.*)/i` on a field: the name with its prefix in capitals, up to the line break.
fn op_name(field: &[u8]) -> Option<Vec<u8>> {
    if field.len() < 3 || !field[..3].eq_ignore_ascii_case(b"OP_") {
        return None;
    }
    let rest = &field[3..];
    let end = rest.iter().position(|&b| b == b'\n').unwrap_or(rest.len());
    let mut name = b"OP_".to_vec();
    name.extend_from_slice(&rest[..end]);
    Some(name)
}

/// oplist_to_conf.pl: `patch_NEW.conf`. Every `OP_Name=number` line of the patch file gets the number the
/// opcode list has for the name, or `0x0000`; what follows the number on the line stays, other lines pass
/// through. A line of the list counts when two spaces separate the number from a field that starts with
/// `OP_`.
pub fn oplist_to_conf(opcodelist: &[u8], patch: &[u8]) -> Vec<u8> {
    let mut numbers: std::collections::HashMap<Vec<u8>, Vec<u8>> = std::collections::HashMap::new();
    for line in lines(opcodelist) {
        let f = split(line, b"  ");
        if f.len() > 1 {
            let number: Vec<u8> = f[0]
                .iter()
                .copied()
                .filter(u8::is_ascii_alphanumeric)
                .collect();
            if let Some(name) = op_name(f[1])
                && truthy(&number)
            {
                numbers.insert(name, number.to_ascii_lowercase());
            }
        }
    }
    let mut out = Vec::new();
    for line in lines(patch) {
        // /^OP_([^\=]+)=([^\s]+)(.*)/i
        let rewritten = (|| {
            if line.len() < 3 || !line[..3].eq_ignore_ascii_case(b"OP_") {
                return None;
            }
            let eq = line.iter().position(|&b| b == b'=')?;
            if eq == 3 {
                return None;
            }
            let after = &line[eq + 1..];
            let number_len = after
                .iter()
                .position(|&b| is_space(b))
                .unwrap_or(after.len());
            if number_len == 0 {
                return None;
            }
            let rest = &after[number_len..];
            let rest = &rest[..rest.iter().position(|&b| b == b'\n').unwrap_or(rest.len())];
            let mut name = b"OP_".to_vec();
            name.extend_from_slice(&line[3..eq]);
            let mut l = name.clone();
            l.push(b'=');
            match numbers.get(&name).filter(|n| truthy(n)) {
                Some(n) => l.extend_from_slice(n),
                None => l.extend_from_slice(b"0x0000"),
            }
            l.extend_from_slice(rest);
            l.push(b'\n');
            Some(l)
        })();
        match rewritten {
            Some(l) => out.extend_from_slice(&l),
            None => out.extend_from_slice(line),
        }
    }
    out
}

/// `utils/scripts/struct_fields.sh` (`sed 's#^.*[ \t]\([^ \t]*\);.*$#\tOUT(\1);#g'`): a line with a
/// struct member becomes `<tab>OUT(member);`. The member is what stands between the last blank that has
/// a `;` after it without another blank between them, and the last `;` before the next blank. Other
/// lines pass through.
pub fn struct_fields(text: &[u8]) -> Vec<u8> {
    let blank = |b: u8| b == b' ' || b == b'\t';
    let mut out = Vec::new();
    for line in lines(text) {
        let (body, eol) = match line.last() {
            Some(b'\n') => (&line[..line.len() - 1], &b"\n"[..]),
            _ => (line, &b""[..]),
        };
        let member = (0..body.len())
            .rev()
            .filter(|&i| blank(body[i]))
            .find_map(|i| {
                let run_end = body[i + 1..]
                    .iter()
                    .position(|&b| blank(b))
                    .map_or(body.len(), |p| i + 1 + p);
                let semi = body[i + 1..run_end].iter().rposition(|&b| b == b';')?;
                Some(&body[i + 1..i + 1 + semi])
            });
        match member {
            Some(m) => {
                out.extend_from_slice(b"\tOUT(");
                out.extend_from_slice(m);
                out.extend_from_slice(b");");
            }
            None => out.extend_from_slice(body),
        }
        out.extend_from_slice(eol);
    }
    out
}
