# Copies C++ function definitions verbatim out of the upstream EQEmu source tree, so the oracle compiles the
# real code. Usage: extract.py <source root> <functions.txt> <out.inc>   |   extract.py <root> --list <file>
# functions.txt lines: "<file relative to root> <Qualified::Name> [nth overload, 1-based]"
import re, sys

def find_defs(text, qname):
    # a definition: the name, a parameter list, optional const, then '{' (not ';')
    pat = re.compile(r'(?m)^[^\n;{}]*?\b' + re.escape(qname) + r'\s*\(')
    out = []
    for m in pat.finditer(text):
        i, depth = m.end() - 1, 0
        while True:  # match the parameter list
            c = text[i]
            depth += c == '('
            depth -= c == ')'
            i += 1
            if depth == 0:
                break
        j = i
        while text[j] in ' \t\r\nconstoverridefinal':
            j += 1
        if text[j] != '{':
            continue
        depth = 0
        k = j
        while True:
            c = text[k]
            if c == '"' or c == "'":  # skip literals
                q = c
                k += 1
                while text[k] != q:
                    k += 2 if text[k] == chr(92) else 1
            elif text[k:k + 2] == '//':
                k = text.index('\n', k)
                continue
            elif text[k:k + 2] == '/*':
                k = text.index('*/', k) + 2
                continue
            depth += c == '{'
            depth -= c == '}'
            k += 1
            if depth == 0:
                break
        out.append((m.start(), text[m.start():k]))
    return out

def main():
    root = sys.argv[1]
    if sys.argv[2] == '--list':
        text = open(f'{root}/{sys.argv[3]}', encoding='latin-1').read()
        for m in re.finditer(r'(?m)^[A-Za-z][^\n;(]*?\b([A-Za-z_]\w*::[~A-Za-z_]\w*)\s*\(', text):
            print(text.count('\n', 0, m.start()) + 1, m.group(1))
        return
    out = []
    for line in open(sys.argv[2]):
        line = line.split('#')[0].split()
        if not line:
            continue
        path, name = line[0], line[1]
        if name.startswith('@'):  # a typedef'd enum: "file @Name" copies "typedef enum {...} Name;" and the line after
            text = open(f'{root}/{path}', encoding='latin-1').read()
            end = text.index('} ' + name[1:] + ';')
            start = text.rindex('typedef enum', 0, end)
            stop = text.index(chr(10), text.index(chr(10), end) + 1)
            open(line[2], 'w', encoding='latin-1').write(text[start:stop] + chr(10))
            continue
        nth = int(line[2]) if len(line) > 2 else 1
        text = open(f'{root}/{path}', encoding='latin-1').read()
        defs = find_defs(text, name)
        if len(defs) < nth:
            sys.exit(f'extract.py: {name} not found in {path}')
        pos, body = defs[nth - 1]
        out.append(f'// ---- {path}:{text.count(chr(10), 0, pos) + 1} {name}\n{body}\n')
    open(sys.argv[3], 'w', encoding='latin-1').write('\n'.join(out))

main()
