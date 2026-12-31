#!/usr/bin/env bash
set -euo pipefail

root=$(git rev-parse --show-toplevel)
scratch=$(mktemp -d)
trap 'rm -rf -- "$scratch"' EXIT
export RUSTUP_TOOLCHAIN
RUSTUP_TOOLCHAIN=$(rustup show active-toolchain | cut -d ' ' -f 1)
cd "$scratch"
git init -q
git config core.hooksPath "$root/.githooks"

printf 'fn example() {}\n' > example.rs
git add example.rs
git hook run pre-commit

printf 'fn example(){}\n' > example.rs
git add example.rs
# Formatting the worktree must not hide a bad staged copy.
printf 'fn example() {}\n' > example.rs
if git hook run pre-commit; then
    printf 'The hook accepted unformatted staged Rust.\n' >&2
    exit 1
fi

printf 'trailing spaces  \n' > example.txt
git add example.rs example.txt
if git hook run pre-commit; then
    printf 'The hook accepted staged whitespace errors.\n' >&2
    exit 1
fi
