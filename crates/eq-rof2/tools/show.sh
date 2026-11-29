#!/bin/sh
# tools/show.sh Name... : one-line field lists of generated structs (emu and rof2)
for s in "$@"; do awk -v s="$s" '$0 ~ "^    pub struct "s" [{]" {p=1; printf "%s", NR": "} p {gsub(/^ +/,""); printf "%s ", $0} p && /^}/ {p=0; print ""}' src/structs.rs; done | sed 's/pub //g; s/crate::\(emu\|rof2\):://g'
