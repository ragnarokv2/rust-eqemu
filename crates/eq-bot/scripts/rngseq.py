#!/usr/bin/env python3
"""Both draw sequences with their callers, one line per draw: rngseq.py <rust.trace> <zone.log> [from] [to]
(the traces are those of rngdiff.py)."""
import sys,re,subprocess,collections
rust=[];
for l in open(sys.argv[1]):
    p=l.split()
    if len(p)==5 and p[0]=='RNG': rust.append([p[1],p[2],p[3],p[4],''])
    elif l.startswith('  @ ') and rust: rust[-1][4]=l[4:].strip()
lines=open(sys.argv[2],errors='replace').read().split('\n')
cpp=[];cur=None
for l in lines:
    m=re.search(r'RNG (0x\S+) ([ir]) (\S+) (\S+) (\S+)\s*$',l)
    if m: cur=[m.group(1),m.group(2),m.group(3),m.group(4),m.group(5),[]]; cpp.append(cur)
    elif cur is not None and '(+0x' in l: cur[5].append(l.strip())
addr=collections.Counter(d[0] for d in cpp).most_common(1)[0][0]
cpp=[d for d in cpp if d[0]==addr]
cache={}
def res(l):
    m=re.match(r'(\S+)\(\+(0x[0-9a-f]+)\)',l)
    k=(m.group(1),m.group(2))
    if k not in cache:
        r=subprocess.run(['addr2line','-f','-i','-C','-e',k[0],k[1]],capture_output=True,text=True).stdout.split('\n')
        cache[k]=" < ".join(f"{re.sub(r'\(.*','',r[i]).split('::')[-1]}:{r[i+1].split('/')[-1].split(':')[-1].split(' ')[0]}" for i in range(0,min(len(r)-1,4),2))
    return cache[k]
def short(c):
    c=re.sub(r'<alloc::boxed::Box<(rust_zone::)?','<',c); c=re.sub(r'rust_zone::','',c); c=re.sub(r'\{async_fn_env#0\}[^<]*','',c); return c[:150]
lo=int(sys.argv[3]) if len(sys.argv)>3 else 0; hi=int(sys.argv[4]) if len(sys.argv)>4 else 10**9
print("== C++ (%d)"%len(cpp))
for i,d in enumerate(cpp[lo:hi],lo): print(i,d[1],d[2],d[3],'->',d[4][:12],'|',res(d[5][0]) if d[5] else '')
print("== Rust (%d)"%len(rust))
for i,d in enumerate(rust[lo:hi],lo): print(i,d[0],d[1],d[2],'->',d[3][:12],'|',short(d[4]))
