"""Validate release version and Horizon pin alignment, and print CI outputs."""

import os
import re
import tomllib
from pathlib import Path


def read_manifest(path):
    return tomllib.loads(Path(path).read_text(encoding="utf-8"))


workspace = read_manifest("Cargo.toml")
mod = read_manifest("mod/Cargo.toml")
horizon = read_manifest("mod/horizon-mod.toml")
bot = read_manifest("crates/bot/Cargo.toml")

version = workspace["workspace"]["package"]["version"]
if not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+", version):
    raise SystemExit(f"Expected a three-part release version, got {version!r}")
if version != mod["package"]["version"] or version != horizon["version"]:
    raise SystemExit("Desktop and Horizon mod versions must match")
tag = os.environ.get("TAG")
if tag and tag != f"v{version}":
    raise SystemExit(f"Tag {tag!r} does not match version {version}")

revision = horizon["native"]["horizon"]
if not re.fullmatch(r"[0-9a-f]{40}", revision):
    raise SystemExit("The Horizon SDK revision must be a full commit hash")
for dependency in ("horizon-protocol", "horizon-world"):
    if bot["dependencies"][dependency]["rev"] != revision:
        raise SystemExit(f"{dependency} must use the mod's Horizon revision")

print(f"version={version}")
print(f"horizon={revision}")
