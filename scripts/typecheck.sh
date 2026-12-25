#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
pin="$(sed -n 's/^nsh-core = { version = "=\([^"]*\)".*/\1/p' "$root/Cargo.toml")"
found="$(nsh --version 2>/dev/null | awk '{ print $2 }' || true)"
if [ -z "$pin" ] || [ "$found" != "$pin" ]; then
  echo "the type check needs nsh ${pin:-pinned in Cargo.toml}, found ${found:-none}" >&2
  exit 1
fi
webgpu="$(cargo metadata --locked --format-version 1 --manifest-path "$root/Cargo.toml" |
  jq -er '.packages[] | select(.name == "nsh-webgpu") | .manifest_path | rtrimstr("/Cargo.toml")')"

app="$root/target/typecheck"
mkdir -p "$app"
ln -sfn "$webgpu" "$app/nsh-webgpu"
echo '{ "entry": "App.tsx" }' > "$app/nsh.json"
echo 'export {};' > "$app/App.tsx"
# why: rootDirs puts nsh-webgpu beside tsx/, where the bundle lays it out and tsx/webgpu.tsx imports it.
# why: "paths" replaces the extended file's, so nsh's own entries are repeated.
cat > "$app/tsconfig.json" <<'JSON'
{
  "extends": "./.nsh/tsconfig.json",
  "compilerOptions": {
    "rootDirs": ["../..", "."],
    "paths": {
      "nsh": ["./.nsh/types/nsh/index.d.ts"],
      "nsh/*": ["./.nsh/types/nsh/*.d.ts"],
      "supermotion": ["../../tsx/index.tsx"],
      "supermotion/player": ["../../tsx/player.tsx"],
      "nsh-webgpu": ["./nsh-webgpu/tsx/index.tsx"],
      "*": ["./.nsh/types/*.d.ts"]
    }
  },
  "files": [
    "./.nsh/types/nsh/globals.d.ts",
    "./.nsh/types/nsh/assets.d.ts",
    "./.nsh/types/nsh/tokens.d.ts",
    "./.nsh/types/nsh/translations.d.ts"
  ],
  "include": ["../../tsx", "../../crates/supermotion/templates", "../../examples", "../../registry"]
}
JSON

report="$(nsh check "$app" --format json || true)"
if ! jq -e '.diagnostics | type == "array"' <<< "$report" >/dev/null 2>&1; then
  echo "nsh check gave no report: $report" >&2
  exit 1
fi
# why: nsh-webgpu's native module has no declarations here, so errors inside that crate are not this repository's.
errors="$(jq -r '.diagnostics[] | select(.severity == "error") | select((.file // "") | startswith("nsh-webgpu/") | not)
  | "\((.file // "nsh check") | ltrimstr("../../")):\(.line // 0):\(.column // 0): \(.code) \(.message)"' <<< "$report")"
if [ -n "$errors" ]; then
  printf '%s\n' "$errors" >&2
  echo "$(grep -cE '^[^ ].*:[0-9]+:[0-9]+: ' <<< "$errors") type errors" >&2
  exit 1
fi
echo "no type errors in tsx/, the templates, the examples and the registry"

project="$app/init"
cargo run --quiet --locked --manifest-path "$root/Cargo.toml" -p supermotion -- init "$project" --force >/dev/null
report="$(nsh check "$project/video.tsx" --format json || true)"
if ! jq -e '[.diagnostics[] | select(.severity == "error")] | length == 0' <<< "$report" >/dev/null 2>&1; then
  echo "a project from supermotion init has type errors: $report" >&2
  exit 1
fi
cat >> "$project/video.tsx" <<'TSX'

import { LowerThird as Misspelled } from "supermotion";
export const Typo = () => <Misspelled name="a" titel="b" />;
TSX
report="$(nsh check "$project/video.tsx" --format json || true)"
if ! jq -e 'any(.diagnostics[]; .severity == "error" and (.message | contains("titel")))' <<< "$report" >/dev/null 2>&1; then
  echo "the types that supermotion init writes let a misspelled prop through: $report" >&2
  exit 1
fi
echo "a project from supermotion init type checks, and a misspelled prop does not"
