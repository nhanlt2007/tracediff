#!/bin/bash
# Run on a trusted Mac with a Developer ID Application identity in the keychain.
set -euo pipefail
: "${DEVELOPER_ID_APPLICATION:?Set DEVELOPER_ID_APPLICATION to the certificate name or SHA-1 fingerprint}"
profile=${NOTARY_PROFILE:-tracediff}
if [[ $# != 2 || ! -f $1 || -e $2 ]]; then
  echo 'Usage: notarize-macos.sh <input.tar.gz> <new-output.tar.gz>' >&2
  exit 2
fi
case "$1" in
  *-apple-darwin.tar.gz) ;;
  *) echo 'Expected a macOS release archive' >&2; exit 2 ;;
esac
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
tar -xzf "$1" -C "$tmp" tracediff README.md LICENSE
test -f "$tmp/tracediff" && ! test -L "$tmp/tracediff" || exit 2
codesign --force --timestamp --options runtime --identifier com.nhanlt2007.tracediff \
  --sign "$DEVELOPER_ID_APPLICATION" "$tmp/tracediff"
codesign --verify --strict --verbose=2 "$tmp/tracediff"
codesign -dv --verbose=4 "$tmp/tracediff" 2>&1 | grep -q '^Authority=Developer ID Application:'
ditto -c -k --keepParent "$tmp/tracediff" "$tmp/submit.zip"
xcrun notarytool submit "$tmp/submit.zip" --keychain-profile "$profile" --wait \
  --output-format json > "$tmp/notary.json"
python3 - "$tmp/notary.json" <<'PY'
import json, sys
result = json.load(open(sys.argv[1]))
print("Apple submission", result.get("id"), result.get("status"))
if result.get("status") != "Accepted":
    raise SystemExit("Notarization failed. Check the submission log before publishing.")
PY
spctl --assess --type execute -vv "$tmp/tracediff"
tar -czf "$2" -C "$tmp" tracediff README.md LICENSE
shasum -a 256 "$2"
