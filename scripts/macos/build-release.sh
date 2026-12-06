#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/../.."

mode="${MODE:-test}"
case "$mode" in
    test|signed|publish) ;;
    *) echo "Unknown release mode." >&2; exit 1 ;;
esac

scratch="$(mktemp -d "${RUNNER_TEMP:-${TMPDIR:-/tmp}}/reelsignal-release.XXXXXX")"
keychain=""
cleanup() {
    if [[ -n "$keychain" ]]; then
        security delete-keychain "$keychain" >/dev/null 2>&1 || true
    fi
    python3 - "$scratch" <<'PY'
import shutil, sys
shutil.rmtree(sys.argv[1])
PY
}
trap cleanup EXIT

identity="-"
label="Test build · Apple Silicon and Intel"
build_settings=(CODE_SIGN_IDENTITY=-)
if [[ "$mode" != test ]]; then
    for name in TMDB_KEY CERTIFICATE CERTIFICATE_PASSWORD NOTARY_APPLE_ID NOTARY_PASSWORD NOTARY_TEAM; do
        if [[ -z "${!name:-}" ]]; then
            echo "::error::Missing release configuration for $name."
            exit 1
        fi
    done
    if [[ ! "$TMDB_KEY" =~ ^[A-Za-z0-9._-]+$ ]]; then
        echo "::error::The TMDB credential has an unsupported format."
        exit 1
    fi
    printf 'REELSIGNAL_TMDB_KEY = %s\n' "$TMDB_KEY" > "$scratch/release.xcconfig"
    chmod 600 "$scratch/release.xcconfig"
    build_settings+=(-xcconfig "$scratch/release.xcconfig")
    label="Apple Silicon and Intel"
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

if [[ "$mode" != test ]]; then
    keychain="$scratch/release.keychain-db"
    keychain_password="$(openssl rand -hex 24)"
    security create-keychain -p "$keychain_password" "$keychain"
    security set-keychain-settings -lut 3600 "$keychain"
    security unlock-keychain -p "$keychain_password" "$keychain"
    printf '%s' "$CERTIFICATE" | base64 -D > "$scratch/certificate.p12"
    chmod 600 "$scratch/certificate.p12"
    security import "$scratch/certificate.p12" -k "$keychain" -P "$CERTIFICATE_PASSWORD" -T /usr/bin/codesign >/dev/null
    security set-key-partition-list -S apple-tool:,apple: -k "$keychain_password" "$keychain" >/dev/null
    identity="$(security find-identity -v -p codesigning "$keychain" |
        awk '/Developer ID Application:/ && !found {print $2; found=1}')"
    if [[ -z "$identity" ]]; then
        echo "::error::The certificate does not contain a Developer ID Application identity."
        exit 1
    fi
    codesign --force --options runtime --timestamp --keychain "$keychain" --sign "$identity" "$app"
fi

artifact="ReelSignal-$version-$build-universal"
if [[ "$mode" == test ]]; then
    artifact="$artifact-test"
fi
dmg="${DIST_DIR:-dist}/$artifact.dmg"
scripts/macos/package.sh "$app" "$dmg" "$label"

if [[ "$mode" != test ]]; then
    codesign --timestamp --keychain "$keychain" --sign "$identity" "$dmg"
    xcrun notarytool submit "$dmg" --apple-id "$NOTARY_APPLE_ID" \
        --password "$NOTARY_PASSWORD" --team-id "$NOTARY_TEAM" --wait --timeout 15m
    xcrun stapler staple "$dmg"
    xcrun stapler validate "$dmg"
    codesign --verify --strict "$dmg"
fi

if [[ -n "${GITHUB_OUTPUT:-}" ]]; then
    printf 'artifact=%s\n' "$artifact" >> "$GITHUB_OUTPUT"
fi
