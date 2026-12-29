# Distribution checks

Run the **Native installation** workflow in `build` mode on the intended commit.
Each native runner compiles a locked release, creates one archive, extracts the
CLI into a new prefix and tests version, three exit codes, history and MCP.
Use the same archives for release. The action never publishes by itself.

## Apple signing

On a trusted Mac, use a Developer ID Application certificate with its private
key and a Keychain notary profile. Create the profile interactively with
`xcrun notarytool store-credentials tracediff`. Set `DEVELOPER_ID_APPLICATION`
to the identity from `security find-identity -p codesigning -v`. Do not commit
credentials. Before publishing, run the following for each Apple archive.

```sh
mkdir -p signed
for archive in tracediff-v*-apple-darwin.tar.gz; do
  scripts/notarize-macos.sh "$archive" "signed/$archive"
done
```

The script signs a fresh copy, requests a secure timestamp and hardened runtime,
requires Apple's Accepted response, and checks Gatekeeper before repackaging.
Apple tracks tickets online for standalone executables. A standalone CLI cannot
carry a stapled ticket. If credentials are unavailable, label the binaries as
unnotarized and provide source installation. Never relabel an existing release
as signed. Distribute signed builds with a new tag and new checksums.

## Publishing

1. Check the tag, package list, and `cargo publish --locked --dry-run`. Test
   installation from the unpacked crate before publishing.
2. Generate SHA256SUMS **after** all signing and packaging. Publish the tested
   archives and checksum manifest on GitHub. Verify public downloads byte for byte.
3. Update the URLs and SHA-256 values in the
   [Homebrew tap](https://github.com/nhanlt2007/homebrew-tap).
   Run **Native installation** in `download` mode on the tagged commit to
   exercise the public archives and install via Homebrew on both Mac architectures.
4. For the first crates.io release, configure a short-lived, narrowly scoped
   publication token as the repository Actions secret `CARGO_REGISTRY_TOKEN`.
   Run **Publish crate** manually on main with its exact published tag.
   The workflow verifies that the tag points to that commit. Revoke the token
   after use. Prefer [trusted publishing](https://crates.io/docs/trusted-publishing)
   for subsequent releases once the owner has configured it on crates.io.
