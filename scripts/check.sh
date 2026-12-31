#!/usr/bin/env bash
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"

case "${1:-all}" in
    fmt)
        cargo fmt --all --check
        cargo fmt --manifest-path crates/bot/Cargo.toml --all --check
        cargo fmt --manifest-path mod/Cargo.toml --all --check
        ;;
    desktop)
        cargo clippy --workspace --all-targets --locked -- -D clippy::correctness
        cargo test --workspace --all-targets --locked
        cargo test --workspace --doc --locked
        ;;
    bot)
        cargo clippy --manifest-path crates/bot/Cargo.toml --all-targets --locked -- -D clippy::correctness
        cargo test --manifest-path crates/bot/Cargo.toml --all-targets --locked
        ;;
    all)
        git diff --check
        git diff --cached --check
        bash scripts/check.sh fmt
        bash scripts/check.sh desktop
        bash scripts/check.sh bot
        ;;
    *)
        printf 'Usage: %s [fmt|desktop|bot|all]\n' "$0" >&2
        exit 2
        ;;
esac
