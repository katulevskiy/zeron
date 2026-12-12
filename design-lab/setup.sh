#!/usr/bin/env bash
# Build everything python3 design-lab/run.py needs into design-lab/build.
# Arguments go to build.py. Touches no Zeron profile and starts nothing.
set -euo pipefail
cd "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")/.."

for tool in node python3 cargo install git tar rustc; do
    command -v "$tool" >/dev/null || { echo "setup.sh: $tool not found on PATH" >&2; exit 1; }
done

# Never build against settings meant for another Zeron instance.
while IFS= read -r name; do unset "$name"; done < <(compgen -e | grep '^ZERON_' || true)
export ZERON_DISABLE_ERROR_REPORTING=1

bin=design-lab/build/bin
mkdir -p "$bin"
node design-lab/shaders/render.cjs --all --out design-lab/build/renders
python3 -B design-lab/build.py --fetch-vu "$@"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/design-lab/build/target}"
export LUAU_CXXFLAGS="${LUAU_CXXFLAGS:-} -DNDEBUG"
export CARGO_PROFILE_RELEASE_LTO="${CARGO_PROFILE_RELEASE_LTO:-off}"
export CARGO_PROFILE_RELEASE_CODEGEN_UNITS="${CARGO_PROFILE_RELEASE_CODEGEN_UNITS:-16}"
export CARGO_PROFILE_RELEASE_STRIP="${CARGO_PROFILE_RELEASE_STRIP:-debuginfo}"
if ! native=$(python3 -B design-lab/native.py 2>/dev/null); then
    cargo fetch --locked --manifest-path apps/zgx/Cargo.toml --target "$(rustc -vV | sed -n 's/^host: //p')"
    native=$(python3 -B design-lab/native.py)
fi
cargo build --release --locked -p zeron --bin zeron --bin zeron-engine
# No beta feature: a beta window talks to the production engine.
cargo build --release --locked --config "$native" --manifest-path apps/zgx/Cargo.toml

# Replace each binary by rename so a lab that is still open keeps its running copy.
for name in zeron zeron-engine zeron-zgx; do
    built="$CARGO_TARGET_DIR/release/$name"
    [[ -x "$built" ]] || { echo "setup.sh: $built was not built" >&2; exit 1; }
    install -m 755 "$built" "$bin/.$name.new"
    mv -f "$bin/.$name.new" "$bin/$name"
done
[[ -f design-lab/build/design-lab/zeron-plugin.json ]] || {
    echo "setup.sh: build.py did not produce design-lab/build/design-lab" >&2; exit 1; }

echo 'Start with python3 design-lab/run.py (add --refresh to load a rebuilt plugin into the profile)'
