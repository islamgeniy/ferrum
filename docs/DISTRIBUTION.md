# Ferrum for macOS

**Distribution status** — Ferrum is a development build. A Developer ID signed, notarized download and a successful first launch on a clean Mac are still pending. For now, [build from source](../README.md#graphical-browser-on-macos).

## Compatibility

Local checks cover native Apple silicon on macOS 27.2.1 (26B131). Other macOS versions and Intel installations are unverified. See the [100,000-entry benchmark](../BENCHMARK.md) for measured performance on one Mac.

The graphical browser can change files. Try it first in a disposable folder. Git status uses the system Git installation. The terminal browser is read-only.

## Recovery

| Symptom | What to do |
| --- | --- |
| macOS blocks the download or the checksum differs | Stop. Check the release source and download again. Leave Gatekeeper and quarantine protections enabled. |
| A folder won't open | Check its permissions and the app's access in System Settings → Privacy & Security. Retry opening the folder. Press ⌘R to reload the current listing. |
| A volume disappeared | Reconnect it at its original path and press ⌘R. To leave the stale listing, choose **Find parent** (⇧⌘↑). Confirm the folder and selection before editing. |
| A copy or move failed | Inspect the source and destination in Finder. Check available space and write access. Keep the original until you verify the destination. Resolve name conflicts before retrying. |
| Pinned folders or tabs are gone, or Ferrum starts with an odd window | Quit Ferrum. Look in `~/Library/Application Support/Ferrum/` for `state.json.unreadable`, which is a file that Ferrum set aside. Delete `state.json` to start over. Your own files are not affected. |
| You sent the wrong item to Trash | Open Trash in Finder and choose **Put Back** if available. Otherwise drag the item to a safe folder. If Trash was emptied, check your backups. |

For persistent problems, [open an issue](https://github.com/islamgeniy/ferrum/issues/new) with the build version, chip, macOS version, redacted error and reproduction steps. Omit private paths and credentials.

## Package a local build

Use an Apple silicon Mac with stable Rust, Cargo, Python 3 and Apple's Command Line Tools. Full Xcode is unnecessary for local packaging. From the repository root run

```sh
python3 scripts/package.py --local
```

The ZIP and its SHA-256 checksum are under `target/dist/Ferrum-<version>-<arch>-local/`. Run `shasum -a 256 -c *.sha256` from that directory. The packager refuses to overwrite an existing output folder. Move the earlier build aside before repeating the command.

Keep the ad hoc signed build on the development Mac. Check the logic for missing credentials, rejected submissions and Gatekeeper failures with `python3 -B scripts/test_package.py`. These offline tests use simulated Apple responses. Only distribute a release candidate after the checks below.

## Prepare a release candidate

1. Record the exact commit and version. Run formatting, Clippy and tests with the same flags as [macOS CI](../.github/workflows/ci.yml). Record skipped tests separately.
2. Verify that `xcrun --find notarytool` and `xcrun --find stapler` both succeed. Follow [Apple's notarization guide](https://developer.apple.com/documentation/security/notarizing-macos-software-before-distribution) to prepare signing and a Keychain profile.
3. Export `DEVELOPER_ID_APPLICATION` with the full Developer ID Application identity name, `NOTARY_PROFILE` with the Keychain profile name and `FERRUM_BUNDLE_ID` with the stable bundle identifier. Keep private keys and credentials out of the repository.
4. Run `python3 scripts/package.py --release` when ready to submit the signed build to Apple. Require notarization acceptance, successful ticket stapling and successful verification. Use the final ZIP and checksum in `target/dist/Ferrum-<version>-<arch>-notarized/`. If a submission times out, check its status with `xcrun notarytool history --keychain-profile "$NOTARY_PROFILE"` before resubmitting. Rebuilding or repacking invalidates the acceptance record.

## Clean Mac acceptance checklist

Use a fresh Apple silicon Mac or clean macOS VM snapshot with no prior Ferrum installation. Follow [Apple's Gatekeeper testing procedure](https://developer.apple.com/forums/thread/130560). Use a standard account and leave system protections enabled.

- [ ] Record the Mac model, architecture, macOS build, commit, app version and final ZIP SHA-256.
- [ ] Download the candidate with a browser that preserves quarantine. Keep the ZIP intact. Compare `shasum -a 256` on the downloaded ZIP with the expected checksum.
- [ ] Expand the ZIP in Finder, move Ferrum.app to Applications and disconnect from the network before first launch. Double-click the app. Confirm the expected developer and normal launch without a security override or developer tools.
- [ ] Open Desktop, Documents and Downloads. If macOS asks for access, confirm that the prompt names Ferrum and says why. Deny one, check the error, then allow it in Privacy & Security and retry.
- [ ] In a disposable folder, test navigation, split panes, preview, a canceled copy, a copy conflict and recovery from Trash. Quit and reopen. Record each result and any unexpected prompts.
- [ ] Repeat the first launch online from a fresh snapshot. Record both outcomes. Publish the tested ZIP, checksum, compatibility notes and [performance results](../BENCHMARK.md) only after the checks pass.
