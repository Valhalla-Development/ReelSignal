#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/../.."

mode="${MODE:-test}"
case "$mode" in
    test|publish) ;;
    *) echo "Unknown release mode." >&2; exit 1 ;;
esac

scratch="$(mktemp -d "${RUNNER_TEMP:-${TMPDIR:-/tmp}}/reelsignal-release.XXXXXX")"
cleanup() {
    python3 - "$scratch" <<'PY'
import shutil, sys
shutil.rmtree(sys.argv[1])
PY
}
trap cleanup EXIT

label="Apple Silicon and Intel"
build_settings=(CODE_SIGN_IDENTITY=-)
if [[ "$mode" == publish && -z "${TMDB_KEY:-}" ]]; then
    echo "::error::Configure the bundled TMDB credential before publishing." >&2
    exit 1
fi
if [[ -n "${TMDB_KEY:-}" ]]; then
    if [[ ! "$TMDB_KEY" =~ ^[A-Za-z0-9._-]+$ ]]; then
        echo "::error::The TMDB credential has an unsupported format."
        exit 1
    fi
    printf 'REELSIGNAL_TMDB_KEY = %s\n' "$TMDB_KEY" > "$scratch/release.xcconfig"
    chmod 600 "$scratch/release.xcconfig"
    build_settings+=(-xcconfig "$scratch/release.xcconfig")
fi

xcodebuild -scheme ReelSignal -configuration Release \
    -destination 'generic/platform=macOS' -derivedDataPath "$scratch/DerivedData" \
    'ARCHS=arm64 x86_64' ONLY_ACTIVE_ARCH=NO "${build_settings[@]}" -quiet build

app="$scratch/DerivedData/Build/Products/Release/ReelSignal.app"
architectures=" $(lipo -archs "$app/Contents/MacOS/ReelSignal") "
if [[ "$architectures" != *" arm64 "* || "$architectures" != *" x86_64 "* ]]; then
    echo "::error::Expected a universal app with both arm64 and x86_64."
    exit 1
fi
plist="$app/Contents/Info.plist"
version="$(/usr/libexec/PlistBuddy -c 'Print CFBundleShortVersionString' "$plist")"
build="$(/usr/libexec/PlistBuddy -c 'Print CFBundleVersion' "$plist")"
if [[ "$mode" == publish && "v$version" != "${RELEASE_TAG:-}" ]]; then
    echo "::error::The version tag must match the app's marketing version."
    exit 1
fi

artifact="ReelSignal-$version-$build-universal"
dmg="${DIST_DIR:-dist}/$artifact.dmg"
scripts/macos/package.sh "$app" "$dmg" "$label"

if [[ -n "${GITHUB_OUTPUT:-}" ]]; then
    printf 'artifact=%s\n' "$artifact" >> "$GITHUB_OUTPUT"
fi
