#!/usr/bin/env bash
# Local acceptance only. The default mode does not mount or inject failures.
set -euo pipefail
usage() {
    printf '%s\n' 'bash run.sh [--snapshots|--faults] [--fetch] <repo> <commit> <scratch-directory>'
}
mode=snapshots; fetch=false; mode_set=false
while [[ $# -gt 0 ]]; do
    case "$1" in
        --snapshots|--faults)
            $mode_set && { usage >&2; exit 64; }
            mode="${1#--}"; mode_set=true; shift ;;
        --fetch) fetch=true; shift ;;
        -h|--help) usage; exit 0 ;;
        -*) usage >&2; exit 64 ;;
        *) break ;;
    esac
done
[[ $# == 3 && $(uname -sm) == 'Linux x86_64' && $(id -u) != 0 ]] || { usage >&2; exit 64; }
repo="$(realpath -- "$1")"
commit="$(git -C "$repo" rev-parse --verify --end-of-options "$2^{commit}")"
scratch="$(realpath -- "$3")"
[[ -d $scratch && -w $scratch && $scratch != / ]] || exit 73
script="$(cd -- "$(dirname -- "$0")" && pwd -P)"
command -v cargo >/dev/null; command -v rustc >/dev/null
[[ $(rustc --version) == 'rustc 1.99.1 '* ]] || { echo 'Use the reference Rust 1.99.1 toolchain.' >&2; exit 65; }
umask 077
base="$(mktemp -d "$scratch/dtnext-recovery-qa.XXXXXX")"
mkdir -- "$base/src" "$base/tmp" "$base/cargo"
printf '%s\n' 'DTNext Linux synthetic recovery QA' > "$base/.dtnext-recovery-qa"
echo "Synthetic fixture root: $base"
echo "Source commit: $commit"
export CARGO_HOME="${DTNEXT_QA_CARGO_HOME:-$base/cargo}"
export CARGO_TARGET_DIR="$base/target" TMPDIR="$base/tmp" TMP="$base/tmp" TEMP="$base/tmp"
export CARGO_BUILD_JOBS=3 CARGO_NET_RETRY=2
paths=(Cargo.toml Cargo.lock crates/dtnext-bin/src/desktop_recovery.rs)
for crate in data json state store; do
    paths+=("crates/dtnext-$crate/Cargo.toml" "crates/dtnext-$crate/src")
done
git -C "$repo" archive --format=tar "$commit" -- "${paths[@]}" | \
    tar --extract --no-same-owner --no-same-permissions --directory "$base/src"
if [[ -n $(find "$base/src" -type l -print -quit) ]]; then
    echo 'The source fixture must not include symbolic links.' >&2
    exit 65
fi
git -C "$repo" ls-tree -r "$commit" -- "${paths[@]}" > "$base/source-blobs.txt"
cd -- "$base/src"
python3 -I - <<'PY'
import pathlib,re,tomllib
p=pathlib.Path('.')
source=(p/'Cargo.toml').read_text()
lock=(p/'Cargo.lock').read_text()
assert all(x.get('source','registry+https://github.com/rust-lang/crates.io-index') ==
    'registry+https://github.com/rust-lang/crates.io-index' for x in tomllib.loads(lock)['package']), 'Unexpected registry/source'
(p/'Cargo.lock.upstream').write_text(lock)
members=['crates/dtnext-data','crates/dtnext-json','crates/dtnext-state','crates/dtnext-store','qa-harness']
manifest,n=re.subn(r'(?ms)^members = \[.*?^\]', 'members = [\n'+''.join(f'    "{x}",\n' for x in members)+']',source,count=1)
assert n==1
(p/'Cargo.toml').write_text(manifest)
PY
mkdir -p qa-harness/src
install -m 600 -- "$script/harness.rs" qa-harness/src/main.rs
install -m 600 -- "$script/fault.rs" qa-harness/src/fault.rs
install -m 600 -- "$script/check_recovery.py" "$script/check_faults.py" qa-harness/
cat > qa-harness/Cargo.toml <<'TOML'
[package]
name = "dtnext-recovery-qa"
version = "0.1.0"
edition.workspace = true
publish = false

[dependencies]
dtnext-store = { path = "../crates/dtnext-store" }
dtnext-state = { path = "../crates/dtnext-state" }
dtnext-data = { path = "../crates/dtnext-data" }
dtnext-json.workspace = true
anyhow.workspace = true
serde.workspace = true
serde_json.workspace = true
TOML
# Restrict the lockfile to the minimum workspace without updating any crate.
if $fetch; then
    cargo fetch --target x86_64-unknown-linux-gnu
else
    cargo fetch --offline --target x86_64-unknown-linux-gnu
fi
python3 -I - <<'PY'
import pathlib,tomllib
def registry_pins(path):
    return {(x['name'],x['version'],x['source'],x['checksum'])
            for x in tomllib.loads(pathlib.Path(path).read_text())['package'] if 'source' in x}
kept=registry_pins('Cargo.lock')
assert kept<=registry_pins('Cargo.lock.upstream'), 'A dependency diverged from the original lockfile'
print(f'Verified {len(kept)} locked registry entries.')
PY
cargo build --locked --offline -p dtnext-recovery-qa
if [[ $mode == faults ]]; then
    bash "$script/private-faults.sh" --private-faults "$base"
else
    python3 -I -B qa-harness/check_recovery.py "$base" | tee "$base/recovery-evidence.jsonl"
    sha256sum "$base/recovery-evidence.jsonl"
fi
