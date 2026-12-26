#!/usr/bin/env bash
# Regenerate stock-config.sha256: the checksums of every version of the default configuration files
# in the git history plus the working tree. The container uses it to recognize unmodified files in
# /config, which are safe to update.
#
# Run this script after changing a file in aoostar-rs/cfg. Requires the full git history.
set -euo pipefail
cd "$(dirname "$0")/.."

CFG_DIR=aoostar-rs/cfg

{
    git log --format=%H -- "$CFG_DIR" | while read -r commit; do
        git ls-tree -r "$commit" -- "$CFG_DIR"
    done | sort -u | while read -r _ _ blob path; do
        printf '%s  %s\n' "$(git cat-file blob "$blob" | sha256sum | cut -d' ' -f1)" "${path#"$CFG_DIR"/}"
    done
    (cd "$CFG_DIR" && find . -type f -printf '%P\n' | while read -r file; do sha256sum "$file"; done)
} | LC_ALL=C sort -u -k2 -k1 > stock-config.sha256

echo "stock-config.sha256: $(wc -l < stock-config.sha256) entries"
