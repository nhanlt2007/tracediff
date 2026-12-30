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

## First registry release and migration

Before tagging, run **Publish crate** on main with the tag field empty.
This checks availability in the Actions runner without checking out code,
exposing the credential to a shell or publishing a package. Only a nonempty
tag can start the upload job. Presence alone cannot verify registry permissions.

The source package and Cargo install path do not require an Apple Developer
membership. Keep the existing archive links and their signing disclosures
until replacement archives have been tested. If the repository secret is
absent, stop before creating a tag or release. Leave the package staged for a
future release and use the dry run to check the exact source on main.

For the first upload, only the publish step receives the registry credential.
The workflow compares the dry-run archive, the uploaded package and the
registry index SHA-256. It tests the documented install in a new Cargo home.
A verification failure after upload may leave a published version. Check the
index and workflow log before retrying. A published version is immutable.

After the first verified upload, revoke the bootstrap token and delete its
repository secret. In the crate settings, add a GitHub trusted publisher for
owner `nhanlt2007`, repository `tracediff`, workflow filename `crates.yml`.
Grant the publish job `id-token: write` alongside `contents: read`. Exchange the
job identity with the official `rust-lang/crates-io-auth-action` pinned to a
reviewed commit and pass the short-lived output to the publish step. Match
any protected environment name on both sides. Retain the tag and checksum checks.
See the [crates.io setup guide](https://crates.io/docs/trusted-publishing/).
