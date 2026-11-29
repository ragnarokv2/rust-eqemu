# Collect struct names used by rof2.cpp -> args for pdbgen (emu:Name / rof2:Name)
import re, sys
src = open(sys.argv[1], encoding='utf-8', errors='replace').read()
src = re.sub(r'#if 0.*?#endif', '', src, flags=re.S)
src = re.sub(r'//[^\n]*', '', src)
src = re.sub(r'/\*.*?\*/', '', src, flags=re.S)
rof2 = set(re.findall(r'structs::(\w+)', src))
emu = set()
for pat in [r'SETUP_DIRECT_ENCODE\((\w+)', r'SETUP_VAR_ENCODE\((\w+)', r'ENCODE_LENGTH_(?:EXACT|ATLEAST)\((\w+)',
            r'SETUP_DIRECT_DECODE\((\w+)', r'SETUP_VAR_DECODE\((\w+)', r'DECODE_LENGTH_(?:EXACT|ATLEAST)\((\w+)',
            r'\((\w+)\s*\*\)', r'sizeof\((\w+)\)', r'cast<(\w+)\s*\*', r'cast<const (\w+)\s*\*', r'^\s*(\w+_Struct)\s+\w+\{\}', r'EQ::(\w+)']:
    emu |= set(re.findall(pat, src, flags=re.M))
emu = {e for e in emu if e[0].isupper() and e not in ('EQApplicationPacket',)}
print(' '.join(sorted('rof2:'+r for r in rof2) + sorted('emu:'+e for e in emu)))
