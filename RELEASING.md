# Releasing

## Publish a version

1. Raise `version` in `Cargo.toml` (`[workspace.package]`) and run `cargo check`, which updates `Cargo.lock`.
2. Commit, tag and push:

   ```bash
   git commit -am "Yardmaster 0.2.0"
   git tag v0.2.0
   git push origin master v0.2.0
   ```

The [Release workflow](.github/workflows/release.yml) then builds and starts the app on macOS and Windows, packages it for macOS, Windows and Linux (x86_64 and arm64), publishes a GitHub release with generated notes, updates the Homebrew formula in `Formula/`, and publishes the website.

No Apple account is needed for this. macOS users install through Homebrew and update with `brew upgrade yardmaster`; everyone else sees a notification in the app that links to the new release.

To try the pipeline without publishing, open Actions → Release → **Run workflow**. The files and screenshots are attached to the run.

## Optional: a signed macOS download

With an Apple certificate, each release also contains a notarized DMG that opens without a warning and updates itself with Sparkle. The workflow does this as soon as the secrets below exist.

### One-time setup

You need a Mac and a paid [Apple Developer Program](https://developer.apple.com/programs/enroll/) membership.

#### 1. Developer ID certificate

You must be the Account Holder of the Apple developer account.

1. In **Keychain Access**, choose Keychain Access → Certificate Assistant → **Request a Certificate From a Certificate Authority…** Enter your email, leave the CA email empty, choose **Saved to disk**.
2. Go to [Certificates → +](https://developer.apple.com/account/resources/certificates/add), choose **Developer ID Application**, then the **G2 Sub-CA** if asked, and upload the request file.
3. Download the certificate and double-click it to add it to your login keychain.
4. In Keychain Access → login → **My Certificates**, right-click **Developer ID Application: …** → **Export…**, format **.p12**, and set a password.

#### 2. Notarization key

1. Go to [App Store Connect → Users and Access → Integrations → App Store Connect API](https://appstoreconnect.apple.com/access/integrations/api), tab **Team Keys**. The first time, click **Request Access**.
2. Click **+**, name it "Yardmaster notarization", access **Developer**, and generate it.
3. Download the `AuthKey_….p8` file. Apple lets you download it only once. Note the **Issuer ID** above the list.

#### 3. Run the setup script

```bash
scripts/macos/setup-release.sh
```

It asks for the two files, checks them with Apple, creates the key that signs updates, and stores everything as secrets of a `release` environment on GitHub that only `v*` tags can use. Then commit the public key as it tells you.

Keep safe: the `.p12` with its password, the `.p8`, and the login keychain entry for Sparkle ("Private key for signing Sparkle updates"). **If the update key is lost, installed copies can no longer update themselves.** Back it up with:

```bash
"$(scripts/macos/fetch-sparkle.sh)/bin/generate_keys" --account yardmaster -x yardmaster-sparkle.key
```

## If a release goes wrong

- **The macOS job is cancelled without starting:** GitHub had no free Mac. Open the run and choose **Re-run failed jobs**; publishing waits for it.
- **The macOS job fails at notarization:** `xcrun notarytool log <submission id>` with the same key shows Apple's reason. Delete the tag, fix, and tag again; nothing has been published yet.
- **A published release is broken:** publish a higher version. Don't replace files of an existing release: their signatures and the Homebrew formula's checksum would no longer match.
