#!/usr/bin/env bash
set -euo pipefail
[[ $# == 2 && $1 == --private-faults ]] || { echo 'Explicit --private-faults is required.' >&2; exit 64; }
base="$(realpath -- "$2")"
[[ $(uname -s) == Linux && $(id -u) != 0 && -f "$base/.dtnext-recovery-qa" ]] || exit 77
for tool in unshare mount umount mountpoint findmnt setpriv; do
    command -v "$tool" >/dev/null || { echo "SKIP: $tool is unavailable." >&2; exit 77; }
done
[[ -x "$base/target/debug/dtnext-recovery-qa" ]] || exit 66
work="$(mktemp -d "$base/tmp/PrivateFaultMount.XXXXXX")"
evidence="$base/fault-evidence.jsonl"
[[ ! -e $evidence ]] || { echo 'Existing fault evidence; use a fresh fixture.' >&2; exit 73; }
outer_mount="$(readlink /proc/self/ns/mnt)"
outer_user="$(readlink /proc/self/ns/user)"
outer_uid="$(id -u)"
if ! unshare --user --map-current-user --keep-caps --mount --propagation private bash -c '
    set -euo pipefail
    work="$1"; base="$2"; evidence="$3"
    [[ $(readlink /proc/self/ns/mnt) != "$4" ]] || exit 77
    [[ $(readlink /proc/self/ns/user) != "$5" && $(id -u) == "$6" && $(id -u) != 0 ]] || exit 77
    [[ $(findmnt -n -o PROPAGATION -T "$work") == private ]] || exit 77
    mount -t tmpfs -o size=24m,mode=0700,nodev,nosuid,noexec tmpfs "$work" || exit 77
    trap '\''umount -- "$work"'\'' EXIT
    [[ $(findmnt -n -o FSTYPE -T "$work") == tmpfs ]] || exit 77
    [[ $(findmnt -n -o PROPAGATION -T "$work") == private ]] || exit 77
    printf "%s\n" "private mount ready"
    findmnt -rn -o FSTYPE,OPTIONS -T "$work"
    setpriv --no-new-privs --bounding-set=-all --inh-caps=-all --ambient-caps=-all \
        bash -c '\''
            set -euo pipefail
            grep -qE "^NoNewPrivs:[[:space:]]+1$" /proc/self/status || exit 77
            grep -qE "^CapEff:[[:space:]]+0+$" /proc/self/status || exit 77
            grep -qE "^CapBnd:[[:space:]]+0+$" /proc/self/status || exit 77
            touch -- "$1/.private-faults-started"
            exec python3 -I -B "$1/src/qa-harness/check_faults.py" "$1/target/debug/dtnext-recovery-qa" "$2" "$3"
        '\'' -- "$base" "$work" "$evidence"
' -- "$work" "$base" "$evidence" "$outer_mount" "$outer_user" "$outer_uid"; then
    if mountpoint -q -- "$work"; then
        echo 'Unexpected propagated mount; stop immediately.' >&2
        exit 2
    fi
    rmdir -- "$work"
    if [[ ! -f $base/.private-faults-started ]]; then
        echo 'SKIP: no verified private, capability-dropped fault run; no result claimed.' >&2
        exit 77
    fi
    echo "Fault exercise did not complete. Partial evidence: $evidence" >&2
    exit 1
fi
if mountpoint -q -- "$work"; then
    echo 'Unexpected propagated mount; stop immediately.' >&2
    exit 2
fi
rmdir -- "$work"
sha256sum "$evidence"
