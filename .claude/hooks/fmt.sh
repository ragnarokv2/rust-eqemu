#!/usr/bin/env bash
# PostToolUse on Edit|Write: format the Rust file just written (the crates are edition 2024).
f=$(jq -r '.tool_input.file_path // empty')
case "$f" in
  *.rs) rustfmt --edition 2024 "$f" 2>/dev/null || true ;;
esac
exit 0
