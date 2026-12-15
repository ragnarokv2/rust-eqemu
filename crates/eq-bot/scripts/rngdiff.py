#!/usr/bin/env python3
"""Where do the seeded draws of the two stacks first differ?

  EQBOT_RNG_ONCE=1 EQBOT_RNG_TRACE=/tmp/x.trace EQBOT_RNG_CALLERS=1 cargo test -p eq-bot --test diff_cpp <scenario> -- --nocapture
  rngdiff.py /tmp/x.trace /tmp/x.trace.cpp [context]

The Rust trace is `EQBOT_RNG_TRACE`; the harness copies the C++ zone's log (its `RNG ...` lines, from
crates/eq-bot/diff/eqbot-rng-seed.patch) to `<trace>.cpp`. `EQBOT_RNG_CALLERS=1` adds who drew: the C++ side as
addresses (resolved here with addr2line, the build is RelWithDebInfo), the Rust side as function names.
"""
import sys, re, collections, subprocess
rust=[]; rcall=[]
for l in open(sys.argv[1]):
    p=l.split()
    if len(p)==5 and p[0]=='RNG': rust.append((p[1],float(p[2]),float(p[3]),float(p[4]))); rcall.append('')
    elif l.startswith('  @ ') and rcall: rcall[-1]=l[4:].strip()
cpp_by=collections.defaultdict(list); cur=None
for l in open(sys.argv[2],errors='replace'):
    m=re.match(r'.*?RNG (0x[0-9a-f]+|\(nil\)) ([ir]) (\S+) (\S+) (\S+)\s*$',l)
    if m:
        cur=(m.group(2),float(m.group(3)),float(m.group(4)),float(m.group(5)),[])
        cpp_by[m.group(1)].append(cur)
    elif cur is not None and re.match(r'\S+\(\+?0x[0-9a-f]+\)|\S+\(.*\) \[0x',l):
        cur[4].append(l.strip())
if not cpp_by: print("no C++ draws"); sys.exit(1)
addr=max(cpp_by,key=lambda a:len(cpp_by[a])); cpp=cpp_by[addr]
print("C++ instances:",{a:len(v) for a,v in cpp_by.items()}, "using",addr,"| rust draws",len(rust))
def resolve(lines, depth=3):
    out=[]
    for l in lines:
        m=re.match(r'(\S+)\(\+(0x[0-9a-f]+)\)',l)
        if not m: continue
        r=subprocess.run(['addr2line','-f','-i','-C','-e',m.group(1),m.group(2)],capture_output=True,text=True).stdout.split('\n')
        out.append(" <- ".join(f"{r[k]} {r[k+1].split('/')[-1]}" for k in range(0,min(len(r)-1,2*depth),2)))
    return "\n".join(out)
ctx=int(sys.argv[3]) if len(sys.argv)>3 else 3
n=min(len(rust),len(cpp)); 
for i in range(n):
    r=rust[i]; c=cpp[i]
    if (r[0],r[1],r[2])!=(c[0],c[1],c[2]) or abs(r[3]-c[3])>1e-9*max(1,abs(c[3])):
        print("first divergence at draw",i)
        for j in range(max(0,i-ctx),min(n,i+ctx+1)):
            print(("> " if j==i else "  "),j,"rust",rust[j],"| cpp",cpp[j][:4])
        print("Rust callers at divergence:", rcall[i])
        print("C++ callers at divergence:"); print(resolve(cpp[i][4][:6]))
        break
else: print("identical for",n,"draws; rust",len(rust),"cpp",len(cpp))
