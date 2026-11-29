use pdb::{FallibleIterator, TypeData, TypeIndex, TypeFinder};
fn name_of(f: &TypeFinder, i: TypeIndex) -> String {
    match f.find(i).and_then(|t| t.parse()) {
        Ok(TypeData::Primitive(p)) => format!("{:?}", p.kind),
        Ok(TypeData::Array(a)) => format!("[{} ; {:?}]", name_of(f, a.element_type), a.dimensions),
        Ok(TypeData::Class(c)) => format!("struct {} size {}", c.name, c.size),
        Ok(TypeData::Union(c)) => format!("union {} size {}", c.name, c.size),
        Ok(TypeData::Enumeration(e)) => format!("enum {} : {}", e.name, name_of(f, e.underlying_type)),
        Ok(TypeData::Modifier(m)) => name_of(f, m.underlying_type),
        Ok(t) => format!("{:?}", t),
        Err(e) => format!("err {e}"),
    }
}
fn main() -> pdb::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let file = std::fs::File::open(&args[1])?;
    let mut pdb = pdb::PDB::open(file)?;
    let ti = pdb.type_information()?;
    let mut finder = ti.finder();
    let mut iter = ti.iter();
    let mut found = vec![];
    while let Some(t) = iter.next()? {
        finder.update(&iter);
        if let Ok(TypeData::Class(c)) = t.parse() {
            if args[2..].iter().any(|n| c.name.to_string() == *n) && !c.properties.forward_reference() {
                found.push((c.name.to_string(), c.size, c.fields));
            }
        }
    }
    for (name, size, fields) in found {
        println!("== {name} size {size}");
        let Some(fl) = fields else { continue };
        let mut stack = vec![fl];
        while let Some(fi) = stack.pop() {
            if let Ok(TypeData::FieldList(list)) = finder.find(fi)?.parse() {
                for f in list.fields {
                    match f {
                        TypeData::Member(m) => println!("{}\t{}\t{}", m.offset, m.name, name_of(&finder, m.field_type)),
                        TypeData::Union(u) => println!("nested union {}", u.name),
                        _ => {}
                    }
                }
                if let Some(c) = list.continuation { stack.push(c); }
            }
        }
    }
    Ok(())
}
