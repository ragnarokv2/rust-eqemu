//! Generates Rust #[repr(C, packed)] mirrors of C++ structs from an MSVC PDB, or from the JSON
//! layout dump of the layoutdump tool (header-only MSVC sizeof/offsetof).
//! Usage: pdbgen <zone.pdb> <out.rs> emu:Name rof2:Name ...
//!        pdbgen --json <dump.json> <out.rs> emu:Name rof2:Name ...
//! Every struct gets explicit padding so the Rust layout is byte-identical, and
//! compile-time asserts pin size and every field offset to what the PDB (or dump) records.
use pdb::{FallibleIterator, PrimitiveKind, TypeData, TypeFinder, TypeIndex};
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write;

const KEYWORDS: &[&str] = &[
    "type", "match", "ref", "move", "loop", "fn", "impl", "use", "mod", "where", "as", "box", "in", "let", "mut",
    "pub", "static", "struct", "trait", "unsafe", "while", "yield", "override", "final", "do", "abstract", "become",
    "macro", "priv", "typeof", "unsized", "virtual", "async", "await", "dyn", "try", "gen", "crate", "super",
    "extern", "const", "enum", "false", "true", "for", "if", "else", "return", "break", "continue",
];

/// A field type, from either source.
#[derive(Clone, Debug)]
enum Ty {
    Prim(&'static str, u64),
    Ptr,
    /// element type, total bytes
    Arr(Box<Ty>, u64),
    /// a named class (key into `Model::defs`, or absent: std:: or unresolved)
    Class(String),
    /// an unnamed class: (key into defs, PDB type index used in its Rust name)
    Anon(String, u32),
    Union(u64),
}

#[derive(Clone, Debug)]
struct Member {
    off: u64,
    name: String,
    ty: Ty,
    /// bitfield (position, length); `ty` is then the storage type
    bf: Option<(u8, u8)>,
}

#[derive(Debug)]
struct Def {
    size: u64,
    members: Vec<Member>,
    /// no vtable/virtual base and not std::
    plain: bool,
}

#[derive(Default)]
struct Model {
    defs: HashMap<String, Def>,
}

impl Model {
    fn size_of(&self, t: &Ty) -> u64 {
        match t {
            Ty::Prim(_, s) => *s,
            Ty::Ptr => 8,
            Ty::Arr(_, n) => *n,
            Ty::Class(k) | Ty::Anon(k, _) => self.defs.get(k).unwrap_or_else(|| panic!("type {k} not in source")).size,
            Ty::Union(s) => *s,
        }
    }

    /// true if the type is plain data we can mirror (no std:: members, no vtables/bases).
    fn is_pod(&self, t: &Ty) -> bool {
        match t {
            Ty::Class(k) | Ty::Anon(k, _) => {
                if k.starts_with("std::") {
                    return false;
                }
                let Some(d) = self.defs.get(k) else { return false };
                d.plain && d.members.iter().all(|m| self.is_pod(&m.ty))
            }
            Ty::Arr(e, _) => self.is_pod(e),
            _ => true,
        }
    }
}

// ---- PDB source ----

struct PdbSrc<'a> {
    finder: TypeFinder<'a>,
    by_name: HashMap<String, TypeIndex>,
}

impl PdbSrc<'_> {
    fn resolve(&self, name: &str) -> Option<TypeIndex> {
        self.by_name.get(name).copied()
    }

    fn ty(&self, i: TypeIndex, m: &mut Model) -> Ty {
        match self.finder.find(i).and_then(|t| t.parse()).unwrap() {
            TypeData::Primitive(p) => {
                if p.indirection.is_some() {
                    return Ty::Ptr;
                }
                let (n, s) = prim(p.kind);
                Ty::Prim(n, s)
            }
            TypeData::Pointer(_) => Ty::Ptr,
            TypeData::Modifier(x) => self.ty(x.underlying_type, m),
            TypeData::Enumeration(e) => self.ty(e.underlying_type, m),
            TypeData::Bitfield(b) => self.ty(b.underlying_type, m),
            TypeData::Array(a) => Ty::Arr(Box::new(self.ty(a.element_type, m)), a.dimensions[0] as u64),
            TypeData::Class(c) => {
                let name = c.name.to_string().to_string();
                let anon = name.contains("<unnamed") || name.contains("<anonymous");
                let idx = if c.properties.forward_reference() { self.resolve(&name) } else { Some(i) };
                let key = if anon { format!("<anon>#{}", i.0) } else { name.clone() };
                if !key.starts_with("std::") && !m.defs.contains_key(&key) {
                    if let Some(idx) = idx {
                        self.def(idx, &key, m);
                    }
                }
                if anon { Ty::Anon(key, i.0) } else { Ty::Class(key) }
            }
            TypeData::Union(u) => {
                let size = if u.properties.forward_reference() {
                    match self.finder.find(self.resolve(&u.name.to_string()).expect("union")).unwrap().parse().unwrap() {
                        TypeData::Union(u) => u.size,
                        _ => unreachable!(),
                    }
                } else {
                    u.size
                };
                Ty::Union(size)
            }
            other => panic!("ty {other:?}"),
        }
    }

    fn def(&self, idx: TypeIndex, key: &str, m: &mut Model) {
        let TypeData::Class(c) = self.finder.find(idx).unwrap().parse().unwrap() else { panic!("{key} not a class") };
        // reserve (recursion guard)
        m.defs.insert(key.to_string(), Def { size: c.size, members: vec![], plain: true });
        let mut members = vec![];
        let mut plain = !c.properties.forward_reference();
        if let Some(fl) = c.fields {
            let mut stack = vec![fl];
            while let Some(fi) = stack.pop() {
                if let Ok(TypeData::FieldList(list)) = self.finder.find(fi).unwrap().parse() {
                    for f in list.fields {
                        match f {
                            TypeData::Member(x) => {
                                let bf = match self.finder.find(x.field_type).unwrap().parse().unwrap() {
                                    TypeData::Bitfield(b) => Some((b.position, b.length)),
                                    _ => None,
                                };
                                let ty = self.ty(x.field_type, m);
                                members.push(Member { off: x.offset, name: x.name.to_string().to_string(), ty, bf });
                            }
                            TypeData::BaseClass(b) => {
                                let ty = self.ty(b.base_class, m);
                                members.push(Member { off: b.offset as u64, name: "_base".into(), ty, bf: None });
                            }
                            TypeData::VirtualBaseClass(_) | TypeData::VirtualFunctionTablePointer(_) => plain = false,
                            _ => {}
                        }
                    }
                    if let Some(cn) = list.continuation {
                        stack.push(cn);
                    }
                }
            }
        }
        m.defs.insert(key.to_string(), Def { size: c.size, members, plain });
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

/// All classes of the PDB by name, converted lazily from the requested ones.
fn pdb_model(path: &str, names: &[String]) -> pdb::Result<(Model, Vec<String>)> {
    let mut pdb = pdb::PDB::open(std::fs::File::open(path)?)?;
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
    let src = PdbSrc { finder, by_name };
    let mut m = Model::default();
    for n in names {
        if let Some(i) = src.resolve(n) {
            if !m.defs.contains_key(n) {
                src.def(i, n, &mut m);
            }
        }
    }
    let known = src.by_name.keys().cloned().collect();
    Ok((m, known))
}

// ---- JSON source (tools/layoutdump) ----

fn json_ty(v: &serde_json::Value) -> Ty {
    let s = |k: &str| v[k].as_u64().unwrap_or_else(|| panic!("{k} in {v}"));
    match v["k"].as_str().expect("k") {
        "p" => {
            let signed = v["sg"].as_bool().unwrap();
            let n = match (v["c"].as_str().unwrap(), s("s"), signed) {
                ("f", 4, _) => "f32",
                ("f", 8, _) => "f64",
                ("bool", 1, _) => "u8",
                (_, 1, true) => "i8",
                (_, 1, false) => "u8",
                (_, 2, true) => "i16",
                (_, 2, false) => "u16",
                (_, 4, true) => "i32",
                (_, 4, false) => "u32",
                (_, 8, true) => "i64",
                (_, 8, false) => "u64",
                _ => panic!("primitive {v}"),
            };
            Ty::Prim(n, s("s"))
        }
        "enum" => json_ty(&v["u"]),
        "ptr" => Ty::Ptr,
        "a" => Ty::Arr(Box::new(json_ty(&v["e"])), s("n")),
        "u" => Ty::Union(s("s")),
        "s" => Ty::Class(v["n"].as_str().unwrap().to_string()),
        other => panic!("type kind {other}"),
    }
}

fn json_model(path: &str) -> (Model, Vec<String>) {
    let txt = std::fs::read_to_string(path).expect("read dump");
    let v: serde_json::Value = serde_json::from_str(&txt).expect("dump json");
    let mut m = Model::default();
    for s in v["structs"].as_array().expect("structs") {
        let name = s["n"].as_str().unwrap().to_string();
        let mut members = vec![];
        for f in s["f"].as_array().unwrap() {
            let bf = f.get("bit").map(|b| (b[0].as_u64().unwrap() as u8, b[1].as_u64().unwrap() as u8));
            let base = f.get("base").and_then(|b| b.as_bool()).unwrap_or(false);
            members.push(Member {
                off: f["o"].as_u64().unwrap(),
                name: if base { "_base".into() } else { f["name"].as_str().unwrap().to_string() },
                ty: json_ty(&f["t"]),
                bf,
            });
        }
        let plain = !s["poly"].as_bool().unwrap_or(false);
        m.defs.insert(name, Def { size: s["size"].as_u64().unwrap(), members, plain });
    }
    let known = m.defs.keys().cloned().collect();
    (m, known)
}

// ---- generator ----

struct Gen<'m> {
    m: &'m Model,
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

impl Gen<'_> {
    /// Rust type expression for a field type, generating nested structs on demand.
    fn rust_ty(&mut self, t: &Ty, ctx: &str) -> String {
        match t {
            Ty::Prim(n, _) => n.to_string(),
            Ty::Ptr => "u64".into(),
            Ty::Arr(e, total) => {
                let esz = self.m.size_of(e);
                let n = if esz == 0 { 0 } else { total / esz };
                let et = self.rust_ty(e, ctx);
                format!("[{et}; {n}]")
            }
            Ty::Class(k) => self.gen_struct(k, k),
            Ty::Anon(k, i) => self.gen_struct(k, &format!("{ctx}_anon{i}")),
            // opaque bytes; unions are handled by hand where used
            Ty::Union(s) => format!("[u8; {s}]"),
        }
    }

    fn gen_struct(&mut self, key: &str, full: &str) -> String {
        let (module, name) = rust_type_name(full);
        let path = format!("{module}::{name}");
        if self.done.contains_key(&path) { return format!("crate::structs::{path}"); }
        self.done.insert(path.clone(), String::new()); // reserve (recursion guard)
        let m = self.m;
        let def = m.defs.get(key).unwrap_or_else(|| panic!("type {key} not in source"));
        let size = def.size;
        let members = &def.members;
        // (offset, field line, assert line)
        let mut fl: Vec<(u64, String, String)> = vec![];
        let mut bit_impls = String::new();
        let mut pos = 0u64;
        let mut i = 0;
        while i < members.len() {
            let Member { off, name: ref mname, ref ty, bf } = members[i];
            if off < pos {
                // union alternative: take it if it exactly spans the fields emitted from `off`
                let sz = m.size_of(ty);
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
                let st = self.rust_ty(ty, &name);
                let sz = m.size_of(ty);
                let store = format!("_bits{off}");
                fl.push((off, format!("    pub {store}: {st},"), String::new()));
                let mut j = i;
                while j < members.len() && members[j].off == off && members[j].bf.is_some() {
                    let (p, l) = members[j].bf.unwrap();
                    let n = &members[j].name;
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
            let sz = m.size_of(ty);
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
        let names: Vec<&str> = fl.iter().filter_map(|f| f.1.trim().strip_prefix("pub ")?.split(':').next()).collect();
        writeln!(code, "crate::pod::pod!({name} {{ {} }});", names.join(", ")).unwrap();
        if !bit_impls.is_empty() {
            writeln!(code, "impl {name} {{\n{bit_impls}}}").unwrap();
        }
        self.done.insert(path.clone(), code);
        self.order.push(path.clone());
        format!("crate::structs::{path}")
    }
}

fn candidates(a: &str) -> Vec<String> {
    let (kind, n) = a.split_once(':').expect("emu:Name or rof2:Name");
    if kind == "rof2" { vec![format!("RoF2::structs::{n}")] } else { vec![n.to_string(), format!("EQ::{n}")] }
}

fn main() -> pdb::Result<()> {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let json = args.first().is_some_and(|a| a == "--json");
    if json {
        args.remove(0);
    }
    let (src, out, wanted) = (&args[0], &args[1], &args[2..]);
    let all: Vec<String> = wanted.iter().flat_map(|a| candidates(a)).collect();
    let (model, known) = if json { json_model(src) } else { pdb_model(src, &all)? };
    let known: std::collections::HashSet<String> = known.into_iter().collect();
    let mut g = Gen { m: &model, done: BTreeMap::new(), order: vec![] };
    let mut missing = vec![];
    for a in wanted {
        match candidates(a).into_iter().find(|c| known.contains(c)) {
            Some(full) if !model.is_pod(&Ty::Class(full.clone())) => eprintln!("SKIP non-POD {full}"),
            Some(full) => {
                g.gen_struct(&full, &full);
            }
            None => missing.push(a.clone()),
        }
    }
    let from = if json { "a layoutdump JSON" } else { "zone.pdb" };
    let mut out_s = format!("// @generated by tools/pdbgen from {from}. Do not edit.\n");
    for m in ["emu", "rof2"] {
        writeln!(out_s, "\n#[allow(non_camel_case_types, non_snake_case, dead_code, clippy::all)]\npub mod {m} {{").unwrap();
        for p in &g.order {
            if p.starts_with(&format!("{m}::")) {
                for l in g.done[p].lines() {
                    if l.is_empty() { out_s.push('\n') } else { writeln!(out_s, "    {l}").unwrap() }
                }
            }
        }
        out_s.push_str("}\n");
    }
    std::fs::write(out, out_s).unwrap();
    for m in missing { eprintln!("MISSING {m}"); }
    Ok(())
}
