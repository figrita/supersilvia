#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
#
# Cross-compile some of supersilvia's tests and examples for Windows, in the environment
# build.sh builds the app in, and put them in the folder it assembled, beside GStreamer's DLLs,
# with any library they import that the folder lacks:
# dist/windows/supersilvia/bin/<test>_test.exe and <example>.exe.
#
#   packaging/windows/build.sh
#   packaging/windows/build-tests.sh --test project --test autosave --example spout_peer
#
# A test that reads the repository's files finds them by CARGO_MANIFEST_DIR, which whoever runs
# it on another machine sets to a checkout there.
#
# SUPERSILVIA_PROFILE is the Cargo profile, as for build.sh; `dist` by default.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
cd "$root"

die() { echo "windows/build-tests: $*" >&2; exit 1; }
say() { echo "== $*"; }

profile=${SUPERSILVIA_PROFILE:-dist}
bin=$root/dist/windows/supersilvia/bin
[[ -f $bin/supersilvia.exe ]] || die "no $bin/supersilvia.exe; run packaging/windows/build.sh"
for tool in llvm-objdump python3; do
  command -v "$tool" >/dev/null || die "$tool not found"
done
targets=()
while (($#)); do
  [[ $# -ge 2 && ($1 == --test || $1 == --example) ]] || die "not --test NAME or --example NAME: $*"
  targets+=("${1#--} $2")
  shift 2
done
((${#targets[@]})) || die "name a --test or an --example"

# shellcheck source=packaging/windows/env.sh
source "$here/env.sh"

asked=()
for target in "${targets[@]}"; do asked+=("--${target% *}" "${target#* }"); done
say "cargo xwin build --profile $profile ${asked[*]}"
messages=$(mktemp)
trap 'rm -f "$messages"' EXIT
cargo xwin build --target "$TARGET" --profile "$profile" "${asked[@]}" \
  --message-format=json-render-diagnostics >"$messages"

# Each executable by the target that made it, from Cargo's own messages: a test's file name
# carries a hash.
executable() {
  python3 - "$messages" "$1" "$2" <<'EOF'
import json, sys
path, kind, name = sys.argv[1:]
for line in open(path, encoding="utf-8"):
    if not line.startswith("{"):
        continue
    message = json.loads(line)
    target = message.get("target") or {}
    if (message.get("reason") == "compiler-artifact" and target.get("name") == name
            and kind in target.get("kind", []) and message.get("executable")):
        print(message["executable"])
EOF
}
queue=()
for target in "${targets[@]}"; do
  kind=${target% *} name=${target#* }
  exe=$(executable "$kind" "$name" | tail -n 1)
  [[ -f $exe ]] || die "Cargo named no executable for the $kind $name"
  to=$bin/$name.exe
  [[ $kind == example ]] || to=$bin/${name}_test.exe
  cp "$exe" "$to"
  say "$to"
  queue+=("$to")
done

# Every DLL they import that the folder lacks and the release has, followed to the end, as
# build.sh follows the app's.
while ((${#queue[@]})); do
  file=${queue[0]}
  queue=("${queue[@]:1}")
  while read -r dll; do
    [[ -z $(find "$bin" -maxdepth 1 -iname "$dll" -print -quit) ]] || continue
    found=$(find "$gst/bin" -maxdepth 1 -iname "$dll" -print -quit)
    [[ -n $found ]] || continue
    say "carrying $(basename "$found"), which $(basename "$file") imports"
    cp "$found" "$bin/"
    queue+=("$bin/$(basename "$found")")
  done < <(llvm-objdump -p "$file" | sed -n 's/^ *DLL Name: //p')
done
