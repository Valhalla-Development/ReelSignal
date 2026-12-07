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
if [[ "$mode" == publish || -n "${SPARKLE_APPCAST_URL:-}${SPARKLE_PUBLIC_KEY:-}${SPARKLE_PRIVATE_KEY:-}" ]]; then
    if [[ ! "${SPARKLE_APPCAST_URL:-}" =~ ^https://[A-Za-z0-9._/-]+$ ||
          ! "${SPARKLE_PUBLIC_KEY:-}" =~ ^[A-Za-z0-9+/]{43}=$ ||
          ! "${SPARKLE_PRIVATE_KEY:-}" =~ ^[A-Za-z0-9+/]{43}=$ ]]; then
        echo "::error::Configure the HTTPS appcast URL and both Sparkle signing keys." >&2
        exit 1
    fi
fi
if [[ -n "${TMDB_KEY:-}${SPARKLE_APPCAST_URL:-}" ]]; then
    appcast_url="${SPARKLE_APPCAST_URL:-}"
    (
        umask 077
        printf 'REELSIGNAL_TMDB_KEY = %s\n' "${TMDB_KEY:-}"
        # Build-setting expansion keeps the URL's double slash out of xcconfig comment syntax.
        if [[ -n "$appcast_url" ]]; then
            printf 'REELSIGNAL_APPCAST_URL = https:/$()/%s\n' "${appcast_url#https://}"
        fi
        printf 'REELSIGNAL_UPDATE_PUBLIC_KEY = %s\n' "${SPARKLE_PUBLIC_KEY:-}"
    ) > "$scratch/release.xcconfig"
    build_settings+=(-xcconfig "$scratch/release.xcconfig")
fi

if [[ -n "${SPARKLE_PRIVATE_KEY:-}" ]]; then
    (umask 077; printf '%s' "$SPARKLE_PRIVATE_KEY" > "$scratch/sparkle-key")
    unset SPARKLE_PRIVATE_KEY
    derived_public_key="$(swift scripts/macos/sparkle-public-key.swift "$scratch/sparkle-key")"
    if [[ "$derived_public_key" != "$SPARKLE_PUBLIC_KEY" ]]; then
        echo "::error::The Sparkle signing key does not match the public key embedded in the app." >&2
        exit 1
    fi
fi

xcodebuild -scheme ReelSignal -configuration Release \
    -destination 'generic/platform=macOS' -derivedDataPath "$scratch/DerivedData" \
    'ARCHS=arm64 x86_64' ONLY_ACTIVE_ARCH=NO "${build_settings[@]}" -clonedSourcePackagesDirPath "$scratch/SourcePackages" -quiet build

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

if [[ -f "$scratch/sparkle-key" ]]; then
    if [[ "$(/usr/libexec/PlistBuddy -c 'Print SUFeedURL' "$plist")" != "$SPARKLE_APPCAST_URL" ||
          "$(/usr/libexec/PlistBuddy -c 'Print SUPublicEDKey' "$plist")" != "$SPARKLE_PUBLIC_KEY" ]]; then
        echo "::error::The built app has incorrect Sparkle settings." >&2
        exit 1
    fi
    sign_update="$scratch/SourcePackages/artifacts/sparkle/Sparkle/bin/sign_update"
    signature="$("$sign_update" -p --ed-key-file "$scratch/sparkle-key" "$dmg")"
    release_tag="${RELEASE_TAG:-v$version}"
    repository="${GITHUB_REPOSITORY:-Valhalla-Development/ReelSignal}"
    bundle_id="$(/usr/libexec/PlistBuddy -c 'Print CFBundleIdentifier' "$plist")"
    minimum_system="$(/usr/libexec/PlistBuddy -c 'Print LSMinimumSystemVersion' "$plist")"
    cat > "$(dirname "$dmg")/appcast.xml" <<XML
<?xml version="1.0" encoding="utf-8"?>
<rss version="2.0" xmlns:sparkle="http://www.andymatuschak.org/xml-namespaces/sparkle">
  <channel>
    <title>ReelSignal Updates</title>
    <sparkle:bundleIdentifier>$bundle_id</sparkle:bundleIdentifier>
    <item>
      <title>ReelSignal $release_tag</title>
      <sparkle:version>$build</sparkle:version>
      <sparkle:shortVersionString>$version</sparkle:shortVersionString>
      <sparkle:minimumSystemVersion>$minimum_system</sparkle:minimumSystemVersion>
      <enclosure url="https://github.com/$repository/releases/download/$release_tag/$artifact.dmg"
                 length="$(stat -f %z "$dmg")" type="application/octet-stream" sparkle:edSignature="$signature"/>
    </item>
  </channel>
</rss>
XML
    "$sign_update" --ed-key-file "$scratch/sparkle-key" "$(dirname "$dmg")/appcast.xml"
fi

if [[ -n "${GITHUB_OUTPUT:-}" ]]; then
    printf 'artifact=%s\n' "$artifact" >> "$GITHUB_OUTPUT"
fi
