//! `operator<<(std::ostream&, const Json::Value&)` of the jsoncpp the C++ server ships (common/json/jsoncpp.cpp,
//! `StyledStreamWriter`, tab indent, right margin 74): the telnet `api` command prints its answer this way.
//! Keys come out in byte order (`std::map`), which is `serde_json`'s order without `preserve_order`.

use serde_json::Value;

const RIGHT_MARGIN: usize = 74;

struct Writer {
    out: String,
    indent_string: String,
    indented: bool,
    add_child_values: bool,
    child_values: Vec<String>,
}

/// The text jsoncpp writes for `root`, with the final newline.
pub fn styled(root: &Value) -> String {
    let mut w = Writer {
        out: String::new(),
        indent_string: String::new(),
        indented: true,
        add_child_values: false,
        child_values: vec![],
    };
    w.value(root);
    w.out.push('\n');
    w.out
}

/// `valueToString(double)`: `%.17g`, and a `.0` when it came out as an integer
fn double(v: f64) -> String {
    let s = format_g17(v);
    if s.contains('.') || s.contains('e') {
        s
    } else {
        s + ".0"
    }
}

/// C's `%.17g` of a finite number
fn format_g17(v: f64) -> String {
    if v == 0.0 {
        return if v.is_sign_negative() { "-0" } else { "0" }.into();
    }
    // 17 significant digits in scientific form give the decimal exponent
    let sci = format!("{v:.16e}");
    let (mant, exp) = sci.split_once('e').unwrap_or((&sci, "0"));
    let exp: i32 = exp.parse().unwrap_or(0);
    if !(-4..17).contains(&exp) {
        let mant = mant.trim_end_matches('0').trim_end_matches('.');
        return format!("{mant}e{}{:02}", if exp < 0 { '-' } else { '+' }, exp.abs());
    }
    let decimals = (16 - exp).max(0) as usize;
    let fixed = format!("{v:.decimals$}");
    if fixed.contains('.') {
        fixed
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_string()
    } else {
        fixed
    }
}

/// `valueToQuotedString`: the quote, backslash and C escapes, other control characters as `\u00XX`
fn quoted(s: &str) -> String {
    let mut r = String::with_capacity(s.len() + 2);
    r.push('"');
    for c in s.chars() {
        match c {
            '"' => r.push_str("\\\""),
            '\\' => r.push_str("\\\\"),
            '\u{8}' => r.push_str("\\b"),
            '\u{c}' => r.push_str("\\f"),
            '\n' => r.push_str("\\n"),
            '\r' => r.push_str("\\r"),
            '\t' => r.push_str("\\t"),
            '\u{1}'..='\u{1f}' => r.push_str(&format!("\\u{:04X}", c as u32)),
            c => r.push(c),
        }
    }
    r.push('"');
    r
}

impl Writer {
    fn push_value(&mut self, v: String) {
        if self.add_child_values {
            self.child_values.push(v);
        } else {
            self.out += &v;
        }
    }

    fn write_indent(&mut self) {
        self.out.push('\n');
        self.out += &self.indent_string.clone();
    }

    fn write_with_indent(&mut self, v: &str) {
        if !self.indented {
            self.write_indent();
        }
        self.out += v;
        self.indented = false;
    }

    fn value(&mut self, v: &Value) {
        match v {
            Value::Null => self.push_value("null".into()),
            Value::Bool(b) => self.push_value(b.to_string()),
            Value::Number(n) => {
                let t = if let Some(i) = n.as_i64() {
                    i.to_string()
                } else if let Some(u) = n.as_u64() {
                    u.to_string()
                } else {
                    double(n.as_f64().unwrap_or(0.0))
                };
                self.push_value(t);
            }
            Value::String(s) => self.push_value(quoted(s)),
            Value::Array(a) => self.array(a),
            Value::Object(m) if m.is_empty() => self.push_value("{}".into()),
            Value::Object(m) => {
                self.write_with_indent("{");
                self.indent_string.push('\t');
                let n = m.len();
                for (i, (k, child)) in m.iter().enumerate() {
                    self.write_with_indent(&quoted(k));
                    self.out += " : ";
                    self.value(child);
                    if i + 1 < n {
                        self.out.push(',');
                    }
                    self.indented = false;
                }
                self.indent_string.pop();
                self.write_with_indent("}");
            }
        }
    }

    fn array(&mut self, a: &[Value]) {
        let size = a.len();
        if size == 0 {
            self.push_value("[]".into());
            return;
        }
        if self.is_multiline(a) {
            self.write_with_indent("[");
            self.indent_string.push('\t');
            let children = std::mem::take(&mut self.child_values);
            for (i, child) in a.iter().enumerate() {
                if let Some(text) = children.get(i) {
                    self.write_with_indent(text);
                } else {
                    if !self.indented {
                        self.write_indent();
                    }
                    self.indented = true;
                    self.value(child);
                    self.indented = false;
                }
                if i + 1 < size {
                    self.out.push(',');
                }
                self.indented = false;
            }
            self.indent_string.pop();
            self.write_with_indent("]");
        } else {
            let parts = std::mem::take(&mut self.child_values);
            self.out += &format!("[ {} ]", parts.join(", "));
        }
    }

    /// `isMultineArray`: leaves the rendered children in `child_values` when they are all scalars that fit
    fn is_multiline(&mut self, a: &[Value]) -> bool {
        let size = a.len();
        let mut multi = size * 3 >= RIGHT_MARGIN
            || a.iter().any(|c| match c {
                Value::Array(x) => !x.is_empty(),
                Value::Object(x) => !x.is_empty(),
                _ => false,
            });
        self.child_values.clear();
        if !multi {
            let was = self.add_child_values;
            self.add_child_values = true;
            for c in a {
                self.value(c);
            }
            self.add_child_values = was;
            let line =
                4 + (size - 1) * 2 + self.child_values.iter().map(String::len).sum::<usize>();
            multi = line >= RIGHT_MARGIN;
        }
        multi
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn objects_arrays_and_scalars_like_jsoncpp() {
        assert_eq!(
            styled(&json!({"b": [1, 2, 3], "a": 1, "e": {}, "f": [], "s": "x\"\n\u{1}"})),
            "{\n\t\"a\" : 1,\n\t\"b\" : [ 1, 2, 3 ],\n\t\"e\" : {},\n\t\"f\" : [],\n\t\"s\" : \"x\\\"\\n\\u0001\"\n}\n"
        );
        assert_eq!(styled(&json!(null)), "null\n");
        assert_eq!(styled(&json!([])), "[]\n");
    }

    #[test]
    fn nested_values_and_long_arrays_break_lines() {
        assert_eq!(
            styled(&json!({"l": [{"x": 1}, {"y": [true, null]}]})),
            "{\n\t\"l\" : \n\t[\n\t\t{\n\t\t\t\"x\" : 1\n\t\t},\n\t\t{\n\t\t\t\"y\" : [ true, null ]\n\t\t}\n\t]\n}\n"
        );
        // 25 elements or a line of 74 characters is multi line
        let many: Vec<u32> = (0..25).collect();
        assert!(styled(&json!(many)).starts_with("[\n\t0,\n\t1,"));
        let words = vec!["abcdefghij"; 6];
        let s = styled(&json!(words));
        assert!(s.starts_with("[\n\t\"abcdefghij\",\n"), "{s}");
        assert_eq!(styled(&json!(["ab", "cd"])), "[ \"ab\", \"cd\" ]\n");
    }

    #[test]
    fn doubles_print_like_printf_g17() {
        assert_eq!(double(1.0), "1.0");
        assert_eq!(double(0.5), "0.5");
        assert_eq!(double(0.1), "0.10000000000000001");
        assert_eq!(double(-2.25), "-2.25");
        assert_eq!(double(1e20), "1e+20");
        assert_eq!(double(1.5e-7), "1.4999999999999999e-07");
        assert_eq!(double(123456.789), "123456.789");
        assert_eq!(double(0.0), "0.0");
    }
}
