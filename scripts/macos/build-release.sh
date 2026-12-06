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
if [[ -n "${TMDB_KEY:-}" && ! "$TMDB_KEY" =~ ^[A-Za-z0-9._-]+$ ]]; then
    echo "::error::The TMDB credential has an unsupported format." >&2
    exit 1
fi
if [[ -n "${SPARKLE_APPCAST_URL:-}${SPARKLE_PUBLIC_KEY:-}" ]]; then
    if [[ ! "${SPARKLE_APPCAST_URL:-}" =~ ^https://[A-Za-z0-9._/-]+$ ||
          ! "${SPARKLE_PUBLIC_KEY:-}" =~ ^[A-Za-z0-9+/]{43}=$ ]]; then
        echo "::error::Configure both the HTTPS appcast URL and the EdDSA public key." >&2
        exit 1
    fi
fi
if [[ -n "${TMDB_KEY:-}${SPARKLE_APPCAST_URL:-}" ]]; then
    appcast_url="${SPARKLE_APPCAST_URL:-}"
    (
        umask 077
        printf 'REELSIGNAL_TMDB_KEY = %s\n' "${TMDB_KEY:-}"
        # Build-setting expansion keeps the URL's double slash out of xcconfig comment syntax.
        printf 'REELSIGNAL_APPCAST_URL = %s\n' "${appcast_url/https:\/\//https:\/\$()\/}"
        printf 'REELSIGNAL_UPDATE_PUBLIC_KEY = %s\n' "${SPARKLE_PUBLIC_KEY:-}"
    ) > "$scratch/release.xcconfig"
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
