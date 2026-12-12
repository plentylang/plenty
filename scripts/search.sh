#!/usr/bin/env bash
# Compatibility for existing local commands and snapshot READMEs.
exec "$(dirname "$0")/../examples/search.plenty" "$@"
