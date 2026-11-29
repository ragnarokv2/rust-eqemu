import re,sys,glob
gen=open(sys.argv[1]).read()
hdrs=""
for f in glob.glob(sys.argv[2]+"/common/**/*.h",recursive=True):
    hdrs+=open(f,errors="replace").read()+"\n"
hdrs=re.sub(r"//[^\n]*","",hdrs); hdrs=re.sub(r"/\*.*?\*/","",hdrs,flags=re.S)
bad=0
for m in re.finditer(r"/// `([^`]+)` \((\d+) bytes\)\s*#\[repr\(C, packed\)\]\s*#\[derive\(Clone, Copy\)\]\s*pub struct (\w+) \{(.*?)\n    \}",gen,re.S):
    full,size,name,body=m.groups()
    gf=[x for x in re.findall(r"pub (?:r#)?(\w+):",body) if not re.match(r"_(pad|base|bits)\d+",x)]
    short=full.split("::")[-1]
    hm=re.search(r"struct\s+"+re.escape(short)+r"\s*(?::[^{]*)?\{",hdrs)
    if not hm: print("NOHDR",full); continue
    i=hm.end(); d=1; j=i
    while d: 
        c=hdrs[j]; d+= (c=='{')-(c=='}'); j+=1
    b=hdrs[i:j-1]
    b=re.sub(r"template\s*<[^>]*>\s*void\s+serialize[^{]*\{.*?\n\t\}","",b,flags=re.S)
    b=re.sub(r"\b\w+\s*\([^;{]*\)\s*(const)?\s*\{[^}]*\}","",b)
    hf=[]
    for decl in b.split(";"):
        decl=decl.strip()
        if not decl or decl.startswith("#") or "(" in decl or decl.startswith("union") or decl.startswith("struct") and "{" in decl: 
            if decl.startswith("union") or "{" in decl:
                for mm in re.findall(r"(\w+)\s*(?:\[[^\]]*\])*\s*$",decl.split("{")[-1]): hf.append(mm)
            continue
        decl=re.sub(r"\[[^\]]*\]","",decl); decl=re.sub(r":\s*\d+$","",decl).strip()
        mm=re.findall(r"(\w+)\s*$",decl.split("=")[0].strip())
        if mm: hf.append(mm[0])
    if [x.lower() for x in gf]!=[x.lower() for x in hf]:
        bad+=1; print("DIFF",full,size,"\n  pdb:",gf,"\n  hdr:",hf)
print("checked, diffs:",bad)
