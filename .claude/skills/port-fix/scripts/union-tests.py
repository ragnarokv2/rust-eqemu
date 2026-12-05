# Resolves a merge conflict in a test file by keeping both sides: ours, plus each test fn of theirs that ours lacks.
# Usage (during a conflicted merge): python3 union-tests.py <path>; then check the file builds and git add it.
import re,subprocess,sys
f=sys.argv[1]
o=subprocess.run(['git','show',':2:'+f],capture_output=True,text=True).stdout
t=subprocess.run(['git','show',':3:'+f],capture_output=True,text=True).stdout
pat=r'^(?:pub(?:\(crate\))? )?(?:async )?fn (\w+)'
on=set(re.findall(pat,o,re.M)); add=[]
for p in re.split(r'\n\n(?=(?:///|#\[))', t)[1:]:
    m=re.search(pat,p,re.M)
    if m and m.group(1) not in on: add.append(p.rstrip('\n'))
print(f, 'added', [re.search(pat,p,re.M).group(1) for p in add])
open(f,'w').write(o.rstrip('\n')+('\n\n'+'\n\n'.join(add) if add else '')+'\n')
