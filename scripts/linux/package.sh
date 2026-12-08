#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../.."
version="${1#v}"
engine="$2"
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]
case "$(uname -m)" in
    aarch64) arch=arm64; machine=AArch64 ;;
    x86_64) arch=x64; machine=X86-64 ;;
    *) exit 1 ;;
esac
readelf -h "$engine" | grep -qi "Machine:.*$machine"
staging="$(mktemp -d)"
trap 'rm -rf -- "$staging"' EXIT
name="ReelSignal-linux-$arch"
app="$staging/$name"
mkdir -p "$app" dist
install -m 755 "$engine" "$app/reelsignal-engine"
install -m 755 Linux/{install.sh,reelsignal.py} "$app/"
python3 scripts/linux/bundle-layer-shell.py "$app/reelsignal.py"
install -m 644 LICENSE Linux/{README.md,reelsignal.svg} ReelSignal/Assets.xcassets/*Mark.imageset/*.svg "$app/"
printf '\n\nThird-party license notices: gtk-layer-shell\n\n' >> "$app/LICENSE"
cat /usr/share/doc/libgtk-layer-shell0/copyright /usr/share/common-licenses/LGPL-3 >> "$app/LICENSE"
printf '%s\n' "$version" > "$app/version"
if [[ "${MODE:-test}" == publish && -z "${TMDB_KEY:-}" ]]; then
    echo "Configure the bundled TMDB credential before publishing." >&2
    exit 1
fi
if [[ -n "${TMDB_KEY:-}" ]]; then
    if [[ ! "$TMDB_KEY" =~ ^[A-Za-z0-9._-]+$ ]]; then
        echo "The TMDB credential has an unsupported format." >&2
        exit 1
    fi
    (umask 077; printf '%s\n' "$TMDB_KEY" > "$app/tmdb-read-token")
fi
mkdir "$staging/config"
result="$(printf '%s\n' '{"action":"source","values":{}}' '{"action":"quit","values":{}}' | XDG_CONFIG_HOME="$staging/config" "$app/reelsignal-engine")"
grep -q '"state":' <<< "$result"
if grep -q '"error":' <<< "$result"; then
    printf '%s\n' "$result" >&2
    exit 1
fi
tar -czf "dist/ReelSignal-$version-linux-$arch.tar.gz" -C "$staging" "$name"
