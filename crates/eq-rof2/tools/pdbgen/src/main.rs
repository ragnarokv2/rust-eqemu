//! Generates Rust #[repr(C, packed)] mirrors of C++ structs from an MSVC PDB.
//! Usage: pdbgen <zone.pdb> <out.rs> emu:Name rof2:Name ...
//! Every struct gets explicit padding so the Rust layout is byte-identical, and
//! compile-time asserts pin size and every field offset to what the PDB records.
use pdb::{FallibleIterator, PrimitiveKind, TypeData, TypeFinder, TypeIndex};
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write;

const KEYWORDS: &[&str] = &[
    "type", "match", "ref", "move", "loop", "fn", "impl", "use", "mod", "where", "as", "box", "in", "let", "mut",
    "pub", "static", "struct", "trait", "unsafe", "while", "yield", "override", "final", "do", "abstract", "become",
    "macro", "priv", "typeof", "unsized", "virtual", "async", "await", "dyn", "try", "gen", "crate", "super",
    "extern", "const", "enum", "false", "true", "for", "if", "else", "return", "break", "continue",
];

struct Gen<'a> {
    finder: TypeFinder<'a>,
    by_name: HashMap<String, TypeIndex>,
    done: BTreeMap<String, String>, // rust path -> code
    order: Vec<String>,
}

fn rust_ident(n: &str) -> String {
    if KEYWORDS.contains(&n) { format!("r#{n}") } else { n.to_string() }
}

fn rust_type_name(full: &str) -> (String, String) {
    // returns (module, name)
    let (module, rest) = if let Some(r) = full.strip_prefix("RoF2::structs::") {
        ("rof2", r)
    } else {
        ("emu", full.rsplit("::").next().unwrap_or(full))
    };
    let mut s: String = rest.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' }).collect();
    while s.contains("__") { s = s.replace("__", "_"); }
    (module.to_string(), s.trim_matches('_').to_string())
}

impl<'a> Gen<'a> {
    fn size_of(&self, i: TypeIndex) -> u64 {
        match self.finder.find(i).and_then(|t| t.parse()) {
            Ok(TypeData::Primitive(p)) => {
                if p.indirection.is_some() { return 8; }
                prim(p.kind).1
            }
            Ok(TypeData::Pointer(_)) => 8,
            Ok(TypeData::Class(c)) => {
                if c.properties.forward_reference() { self.size_of(self.resolve(&c.name.to_string())) } else { c.size }
            }
            Ok(TypeData::Union(u)) => {
                if u.properties.forward_reference() { self.size_of(self.resolve(&u.name.to_string())) } else { u.size }
            }
            Ok(TypeData::Enumeration(e)) => self.size_of(e.underlying_type),
            Ok(TypeData::Array(a)) => a.dimensions[0] as u64,
            Ok(TypeData::Modifier(m)) => self.size_of(m.underlying_type),
            Ok(TypeData::Bitfield(b)) => self.size_of(b.underlying_type),
            other => panic!("size_of {other:?}"),
        }
    }

    fn resolve(&self, name: &str) -> TypeIndex {
        *self.by_name.get(name).unwrap_or_else(|| panic!("type {name} not in PDB"))
    }

    /// Rust type expression for a field type, generating nested structs on demand.
    fn rust_ty(&mut self, i: TypeIndex, ctx: &str) -> String {
        match self.finder.find(i).and_then(|t| t.parse()).unwrap() {
            TypeData::Primitive(p) => {
                if p.indirection.is_some() { return "u64".into(); }
                prim(p.kind).0.to_string()
            }
            TypeData::Pointer(_) => "u64".into(),
            TypeData::Modifier(m) => self.rust_ty(m.underlying_type, ctx),
            TypeData::Enumeration(e) => self.rust_ty(e.underlying_type, ctx),
            TypeData::Array(a) => {
                let esz = self.size_of(a.element_type);
                let n = if esz == 0 { 0 } else { a.dimensions[0] as u64 / esz };
                let et = self.rust_ty(a.element_type, ctx);
                format!("[{et}; {n}]")
            }
            TypeData::Class(c) => {
                let mut name = c.name.to_string().to_string();
                if name.contains("<unnamed") || name.contains("<anonymous") {
                    name = format!("{ctx}_anon{}", i.0);
                }
                let idx = if c.properties.forward_reference() { self.resolve(&c.name.to_string()) } else { i };
                self.gen_struct(idx, &name)
            }
            TypeData::Union(u) => {
                // opaque bytes; unions are handled by hand where used
                let _ = u;
                format!("[u8; {}]", self.size_of(i))
            }
            other => panic!("rust_ty {other:?}"),
        }
    }

    /// true if the type is plain data we can mirror (no std:: members, no vtables/bases).
    fn is_pod(&self, i: TypeIndex) -> bool {
        match self.finder.find(i).and_then(|t| t.parse()) {
            Ok(TypeData::Class(c)) => {
                let name = c.name.to_string();
                if name.starts_with("std::") { return false; }
                let idx = if c.properties.forward_reference() {
                    match self.by_name.get(&*name) { Some(x) => *x, None => return false }
                } else { i };
                let Ok(TypeData::Class(c)) = self.finder.find(idx).unwrap().parse() else { return false };
                let Some(fl) = c.fields else { return true };
                let mut stack = vec![fl];
                while let Some(fi) = stack.pop() {
                    if let Ok(TypeData::FieldList(list)) = self.finder.find(fi).unwrap().parse() {
                        for f in list.fields {
                            match f {
                                TypeData::Member(m) if !self.is_pod(m.field_type) => return false,
                                TypeData::BaseClass(b) if !self.is_pod(b.base_class) => return false,
                                TypeData::VirtualBaseClass(_) | TypeData::VirtualFunctionTablePointer(_) => return false,
                                _ => {}
                            }
                        }
                        if let Some(cn) = list.continuation { stack.push(cn); }
                    }
                }
                true
            }
            Ok(TypeData::Array(a)) => self.is_pod(a.element_type),
            Ok(TypeData::Modifier(m)) => self.is_pod(m.underlying_type),
            _ => true,
        }
    }

    fn gen_struct(&mut self, idx: TypeIndex, full: &str) -> String {
        let (module, name) = rust_type_name(full);
        let path = format!("{module}::{name}");
        if self.done.contains_key(&path) { return format!("crate::structs::{path}"); }
        self.done.insert(path.clone(), String::new()); // reserve (recursion guard)
        let TypeData::Class(c) = self.finder.find(idx).unwrap().parse().unwrap() else { panic!("{full} not a class") };
        let size = c.size;
        let mut members: Vec<(u64, String, TypeIndex, Option<(u8, u8)>)> = vec![];
        if let Some(fl) = c.fields {
            let mut stack = vec![fl];
            while let Some(fi) = stack.pop() {
                if let Ok(TypeData::FieldList(list)) = self.finder.find(fi).unwrap().parse() {
                    for f in list.fields {
                        match f {
                            TypeData::Member(m) => {
                                let bf = match self.finder.find(m.field_type).unwrap().parse().unwrap() {
                                    TypeData::Bitfield(b) => Some((b.position, b.length)),
                                    _ => None,
                                };
                                members.push((m.offset, m.name.to_string().to_string(), m.field_type, bf));
                            }
                            TypeData::BaseClass(b) => members.push((b.offset as u64, "_base".into(), b.base_class, None)),
                            TypeData::VirtualBaseClass(_) => panic!("{full}: virtual base"),
                            _ => {}
                        }
                    }
                    if let Some(cn) = list.continuation { stack.push(cn); }
                }
            }
        }
        if c.properties.forward_reference() { panic!("{full}: forward ref") }
        // (offset, field line, assert line)
        let mut fl: Vec<(u64, String, String)> = vec![];
        let mut bit_impls = String::new();
        let mut pos = 0u64;
        let mut i = 0;
        while i < members.len() {
            let (off, ref mname, ty, bf) = members[i];
            if off < pos {
                // union alternative: take it if it exactly spans the fields emitted from `off`
                let sz = self.size_of(ty);
                if bf.is_none() && off + sz == pos && fl.iter().any(|f| f.0 == off) {
                    fl.retain(|f| f.0 < off);
                    let rt = self.rust_ty(ty, &name);
                    let id = rust_ident(mname);
                    fl.push((off, format!("    pub {id}: {rt},"), format!("    assert!(core::mem::offset_of!({name}, {id}) == {off});")));
                    eprintln!("note: {full}.{mname} union alternative preferred at {off}");
                } else {
                    eprintln!("note: {full}.{mname} overlaps at {off} (union member) - skipped");
                }
                i += 1;
                continue;
            }
            if off > pos {
                fl.push((pos, format!("    pub _pad{pos}: [u8; {}],", off - pos), String::new()));
                pos = off;
            }
            if bf.is_some() {
                // group all bitfields sharing this storage unit
                let TypeData::Bitfield(b) = self.finder.find(ty).unwrap().parse().unwrap() else { unreachable!() };
                let st = self.rust_ty(b.underlying_type, &name);
                let sz = self.size_of(b.underlying_type);
                let store = format!("_bits{off}");
                fl.push((off, format!("    pub {store}: {st},"), String::new()));
                let mut j = i;
                while j < members.len() && members[j].0 == off && members[j].3.is_some() {
                    let (p, l) = members[j].3.unwrap();
                    let n = &members[j].1;
                    let w = sz * 8;
                    let mask: u64 = (((1u128 << l) - 1) << p) as u64;
                    if st.starts_with('i') {
                        // signed bitfield: sign-extend like MSVC
                        writeln!(bit_impls, "    pub fn {n}(&self) -> {st} {{ (self.{store} << ({w} - {p} - {l})) >> ({w} - {l}) }}").unwrap();
                    } else {
                        writeln!(bit_impls, "    pub fn {n}(&self) -> {st} {{ ((self.{store} as u64 & {mask:#x}) >> {p}) as {st} }}").unwrap();
                    }
                    writeln!(bit_impls, "    pub fn set_{n}(&mut self, v: {st}) {{ let m = {mask:#x}u64 as {st}; self.{store} = (self.{store} & !m) | (((v as u64) << {p}) as {st} & m); }}").unwrap();
                    j += 1;
                }
                pos = off + sz;
                i = j;
                continue;
            }
            let rt = self.rust_ty(ty, &name);
            let sz = self.size_of(ty);
            let id = if mname == "_base" { format!("_base{off}") } else { rust_ident(mname) };
            fl.push((off, format!("    pub {id}: {rt},"), format!("    assert!(core::mem::offset_of!({name}, {id}) == {off});")));
            pos = off + sz;
            i += 1;
        }
        if pos < size {
            fl.push((pos, format!("    pub _pad{pos}: [u8; {}],", size - pos), String::new()));
        }
        assert!(pos <= size, "{full}: fields overrun size");
        let fields: String = fl.iter().map(|f| format!("{}
", f.1)).collect();
        let asserts: String = fl.iter().filter(|f| !f.2.is_empty()).map(|f| format!("{}
", f.2)).collect();
        let mut code = String::new();
        writeln!(code, "/// `{full}` ({size} bytes)").unwrap();
        writeln!(code, "#[repr(C, packed)]\n#[derive(Clone, Copy)]\npub struct {name} {{\n{fields}}}").unwrap();
        writeln!(code, "const _: () = {{\n    assert!(core::mem::size_of::<{name}>() == {size});\n{asserts}}};").unwrap();
        writeln!(code, "unsafe impl crate::pod::Pod for {name} {{}}").unwrap();
        if !bit_impls.is_empty() {
            writeln!(code, "impl {name} {{\n{bit_impls}}}").unwrap();
        }
        self.done.insert(path.clone(), code);
        self.order.push(path.clone());
        format!("crate::structs::{path}")
    }
}

fn prim(k: PrimitiveKind) -> (&'static str, u64) {
    use PrimitiveKind::*;
    match k {
        Char | RChar | I8 => ("i8", 1),
        UChar | U8 | Bool8 => ("u8", 1),
        Short | I16 => ("i16", 2),
        UShort | U16 | WChar | RChar16 => ("u16", 2),
        Long | I32 | HRESULT => ("i32", 4),
        ULong | U32 | Bool32 | RChar32 => ("u32", 4),
        Quad | I64 => ("i64", 8),
        UQuad | U64 => ("u64", 8),
        F32 => ("f32", 4),
        F64 => ("f64", 8),
        other => panic!("primitive {other:?}"),
    }
}

fn main() -> pdb::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let mut pdb = pdb::PDB::open(std::fs::File::open(&args[1])?)?;
    let ti = pdb.type_information()?;
    let mut finder = ti.finder();
    let mut iter = ti.iter();
    let mut by_name = HashMap::new();
    while let Some(t) = iter.next()? {
        finder.update(&iter);
        if let Ok(TypeData::Class(c)) = t.parse() {
            if !c.properties.forward_reference() {
                by_name.entry(c.name.to_string().to_string()).or_insert(t.index());
            }
        }
    }
    let mut g = Gen { finder, by_name, done: BTreeMap::new(), order: vec![] };
    let mut missing = vec![];
    for a in &args[3..] {
        let (kind, n) = a.split_once(':').expect("emu:Name or rof2:Name");
        let cands: Vec<String> = if kind == "rof2" {
            vec![format!("RoF2::structs::{n}")]
        } else {
            vec![n.to_string(), format!("EQ::{n}")]
        };
        match cands.iter().find(|c| g.by_name.contains_key(*c)) {
            Some(full) if !g.is_pod(g.by_name[full]) => eprintln!("SKIP non-POD {full}"),
            Some(full) => {
                let idx = g.by_name[full];
                g.gen_struct(idx, &full.clone());
            }
            None => missing.push(a.clone()),
        }
    }
    let mut out = String::from("// @generated by tools/pdbgen from zone.pdb. Do not edit.\n");
    for m in ["emu", "rof2"] {
        writeln!(out, "\n#[allow(non_camel_case_types, non_snake_case, dead_code, clippy::all)]\npub mod {m} {{").unwrap();
        for p in &g.order {
            if p.starts_with(&format!("{m}::")) {
                for l in g.done[p].lines() {
                    if l.is_empty() { out.push('\n') } else { writeln!(out, "    {l}").unwrap() }
                }
            }
        }
        out.push_str("}\n");
    }
    std::fs::write(&args[2], out).unwrap();
    for m in missing { eprintln!("MISSING {m}"); }
    Ok(())
}
