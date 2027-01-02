# Release checklist

What was tested for a release, and what was not. Fill it in again for each version.

## 0.1.3

Released on 2027-01-02. The first release with a window with pages, and with `rym type`.

| | |
| --- | --- |
| Build | Commit `f620b94`, disk image SHA-256 `80afb60d2d4f21077181c8139f99588e870550d45e503c95fbe940e0ab2fcde1` |
| Signature | Developer ID, notarized |

The live parts ran in virtual machines with macOS 26.6, with the notarized app from this build and `base.en`.

| Check | Result |
| --- | --- |
| `scripts/release.sh build` in a fresh clone, with the checks of `scripts/package.sh` | Passed |
| The published files, downloaded again | Same SHA-256. `spctl --assess` accepts the disk image, marked as a download, and the app in it. |
| `https://rym.ox7.dev/latest.json` | Shows 0.1.3, and its update can be downloaded |
| Unit and integration tests, in a virtual machine | Passed |
| `textedit-app`, `textedit-cli`, `overlay`, `starting`, `preview`, `shortcuts`, `modes`, `formatting`, `apps`, `context`, `cloud`, `history`, `vocabulary`, `paths`, `models`, `meeting`, `saved-meetings`, `speakers`, `review`, `summary`, `sharing`, `together` | Passed. `meeting` skipped its check with 20 stalls of an app. |
| `quit` | Passed for the app. Not done for `rym run`, which has no microphone permission in that machine. |

Not done with this disk image: `language-model`, `written-summary`, `journey`, `full-disk`, `first-launch` and `timings`, the [offline check](#offline), the steps on a [clean Mac](#clean-mac), and an update from 0.1.2. The virtual machine took no screenshots, so nobody has looked at the new window in this build, also not in dark mode. `rym type` was not tried in a remote desktop.

## 0.1.2

Released on 2027-01-01. The first release that comes as a disk image. The code of the app is the same as in 0.1.1, except for the version.

| | |
| --- | --- |
| Build | Commit `c6ad178`, disk image SHA-256 `8dcbeff98a1b138c095dd2b9ee4920a445ef3d7a577f5ff5d5f99a98b88c9f09` |
| Signature | Developer ID, notarized |

| Check | Result |
| --- | --- |
| `scripts/release.sh build` in a fresh clone, with the checks of `scripts/package.sh` | Passed |
| The published files, downloaded again | Same SHA-256. `spctl --assess` accepts the disk image, marked as a download, and the app in it. |
| `https://rym.ox7.dev/latest.json` | Shows 0.1.2, and its update can be downloaded |

Not done with this disk image, by decision of the maintainer: `scripts/test.sh`, every live part of `scripts/desktop-test.sh`, the [offline check](#offline), the steps on a [clean Mac](#clean-mac), and an update from 0.1.1. Nobody had opened the app from it when it was published.

## 0.1.1

Released on 2027-01-01. The first release that can [update itself](updates.md).

| | |
| --- | --- |
| Build | Commit `cef32d9`, zip SHA-256 `7f90bd38d4f26d4691692a649c47d2793914e1eb226d9bf2a205c318834fd739` |
| Signature | Developer ID, notarized |

The tests ran in virtual machines with macOS 26.6, the live parts with the app from this zip and `base.en`.

| Check | Result |
| --- | --- |
| `scripts/release.sh build` in a fresh clone, with the checks of `scripts/package.sh` | Passed |
| The published files, downloaded again | Same SHA-256 |
| Unit and integration tests | Passed |
| `textedit-app`, `textedit-cli`, `overlay`, `starting`, `shortcuts`, `together`, `modes`, `meeting`, `history`, `vocabulary`, `cloud`, `models`, `paths`, `preview` | Passed |
| `quit` | Passed for the app. Not done for `rym run`, which has no microphone permission in that machine. |
| Update through `rym.ox7.dev` and GitHub, from a build of the same commit with the version 0.1.0 | Passed. RYM opened again as 0.1.1, notarized, with its permissions. |
| An update with a changed file, and an old one under a new version, with a test build | Both refused |

Not done with this zip: the other live parts, the [offline check](#offline), the steps on a [clean Mac](#clean-mac), a dictation after the update, and an update that needs the password of an administrator.

## 0.1.0

Released on 2027-01-01.

| | |
| --- | --- |
| Build | Commit `794211d`, zip SHA-256 `ac4e55fcf3df5c3d0222127558795910f881442fc3042e24282a8c57fbe72f3a` |
| Signature | Developer ID, notarized |

| Check | Result |
| --- | --- |
| `scripts/release.sh build` in a fresh clone, with the checks of `scripts/package.sh` | Passed |
| The published zip, downloaded again | Same SHA-256. `spctl --assess` accepts an app from this zip that is marked as a download. |
| Unit and integration tests, in a virtual machine with macOS 26.6 | Passed on the same code |
| `textedit-app`, `textedit-cli`, `overlay`, `shortcuts`, `together`, `starting`, in a virtual machine with macOS 26.6 and `base.en` | Passed on a build of `447fc4d`, which has the same code |

Not done with this zip, by decision of the maintainer: every live part of `scripts/desktop-test.sh`, the [offline check](#offline) and the steps on a [clean Mac](#clean-mac). Nobody had dictated with it when it was published. The section below has the last results of these checks.

### Before the release

An earlier build, of 0.1.0 as well:

| | |
| --- | --- |
| Tested build | Commit `90ae7dc`, zip SHA-256 `7234c121e2fa604434e36d516f1b251b6d42bb3a00478054367b061484510767`. It has no modes, vocabulary or language model: [these came later](#since-that-build). |
| Mac | MacBook Pro, M3 Pro |
| macOS | 26.6.2 |
| Model | `ggml-large-v3-turbo-q5_0.bin` (574 MB) |
| Signature | Developer ID, not notarized |

#### Automatic checks

| Check | Result |
| --- | --- |
| `scripts/package.sh` in a fresh clone: arm64 only, for macOS 14.2, only libraries of macOS, no instruction that an M1 lacks, no path of the build Mac, valid signature, no entitlement but the microphone | Passed |
| `scripts/test.sh` | Passed |
| Offline: `scripts/desktop-test.sh` with the packaged app and [no network](#offline) | Passed, every part |

#### On a clean Mac, and by hand

| Check | Result |
| --- | --- |
| [Clean Mac](#clean-mac), offline, installed and opened in Finder | All 12 steps passed in a new virtual machine with macOS 26.6.2, with key and mouse events, and speech played into a virtual microphone |
| [Microphone and headsets](microphone.md#test-by-hand) | Not done |

### Not tested

- Any Mac but this one: no M1, M2 or M4, and no macOS older than 26. Its CPU instructions were compared with what an M1 has, and the functions it imports with the versions in Apple's headers. Nobody has run it there.
- A headset, wired, USB or Bluetooth, and a microphone that is unplugged during a take. Input changes were tested with Core Audio devices made in software.
- A person at a physical keyboard and microphone. The automatic checks and the virtual machine use key events and recorded speech. F14 and F15 were left out, because macOS may change the screen brightness.
- Someone listening with VoiceOver, and Reduce Motion in System Settings. The first was checked through the accessibility tree, the second in a browser that emulates it.
- Dictation into Electron apps and into web pages other than one text box in Chrome.
- Locking the screen during a hold.
- The first launch after a restart of the Mac, which also has to read the model from the disk.

The [known limits](../README.md#known-limits) are in the README.

#### Since that build

Modes, the vocabulary and the language models were tested on 2026-12-31, on the same Mac with the default model and Gemma 4 E2B, and in a virtual machine with macOS 26.6 and `base.en`. The app was built with `npm run tauri -- build`, not with `scripts/package.sh`, so repeat the tables above for the next zip.

| Check | Where | Result |
| --- | --- | --- |
| `textedit-cli`, `textedit-app`, `modes`, `formatting`, `apps`, `context`, `cloud`, `history`, `vocabulary` | Virtual machine | Passed |
| `overlay`, `shortcuts`, `paths` | Both | Passed |
| `language-model`, `quit`, `first-launch`, `timings` | Mac | Passed |
| `paths`, `language-model` and `timings` with [no network](#offline) | Mac | Passed |
| Formatted text into a text field, a text area and an editable page in Safari, also in place of selected text | Virtual machine, by script | Arrived. RYM cannot confirm a text with line breaks in a field of one line, which removes them. |

Not tested:

- Anthropic itself. Nobody had an API key, so a server on the same Mac stood in for it.
- A message in Mail. The virtual machine has no mail account, and Mail opens no message without one. RYM did take the mode for Mail there.
- A real voice. All speech was recorded or made by `say`.

## Make a release

1. Set `version` under `[workspace.package]` in `Cargo.toml`. The app, the tool and the disk image take it from there. Run `cargo check --workspace` to update `Cargo.lock`, and commit both.
2. If a dependency changed since the last release, run `scripts/notices.sh` and commit `assets/third-party.txt`.
3. In a fresh clone of `main`, run `scripts/release.sh build`. It runs `scripts/package.sh`, has Apple notarize the app and then the disk image, and puts the tickets in both. It needs a Developer ID Application identity in your keychain, and an Apple Developer account, whose login `xcrun notarytool store-credentials rym` saves in your keychain once. It also makes the [signed update](updates.md#how-a-release-becomes-an-update), which needs the private key for updates.
4. Run `scripts/test.sh`, the [offline check](#offline), the same command without `RYM_OFFLINE=1` for `cloud`, `paths` and `models`, which send only to a server on this Mac, and the steps on a [clean Mac](#clean-mac).
5. Run `scripts/release.sh publish` in the same clone. It tags the commit that the disk image was built from, and uploads that disk image to a GitHub release with its SHA-256, the signed update and `latest.json`. From then on every RYM that looks for an update finds it.
6. Open <https://rym.ox7.dev/latest.json>, which must show the new version. Update the previous release with Check for Updates, and dictate with it.
7. Fill in the tables above.

### What macOS does without notarization

Tested on macOS 26.6.2 with a Developer ID build under another bundle ID, once marked as a download from Safari and once not:

- Marked as a download, macOS does not run it. It says "Apple could not verify “RYM” is free of malware that may harm your Mac or compromise your privacy", with only Done and Move to Bin. A signature alone does not change this: `spctl --assess` rejects the app as `Unnotarized Developer ID`.
- Copied without that mark, for example with `cp` or from `/Users/Shared`, it opens without a warning.

According to [Apple](https://support.apple.com/en-us/102445), a person who trusts the app can still open it with Open Anyway in System Settings > Privacy & Security, after trying to open it once. That was not tested here. Do not ask people to turn off Gatekeeper. Notarize the app before you offer it as a download.

## Offline

`RYM_OFFLINE=1` starts RYM through `sandbox-exec`, which denies the network to RYM and to all it starts. The rest of the Mac stays online. `cloud` and parts of `paths` and `models` need a server on this Mac, and `meeting`, `saved-meetings` and `full-disk` need permissions that RYM does not have in there, so they are skipped:

```sh
RYM_OFFLINE=1 RYM_APP=target/package/release/bundle/macos/RYM.app scripts/desktop-test.sh
```

## Clean Mac

About 10 minutes. The best place is a new virtual machine with macOS, for example with [Tart](https://tart.run). It has no earlier permissions, and going offline there does not affect your Mac. It needs a microphone, which can be a virtual one that plays recorded speech. Its GPU is slow, so its times mean nothing.

Put `target/package/RYM-<version>-arm64.dmg` and the model in one folder there, `/Users/Shared/RYM-test` in the steps below. Without a download, macOS does not warn about the app.

A new account on your own Mac works too, and has your real keyboard and microphone. But macOS keeps Accessibility and Input Monitoring for all accounts together, so these two can already be allowed. All accounts also share Applications, so move your own RYM away first and put it back afterwards.

| | Do | Expect |
| --- | --- | --- |
| 1 | Turn the network off. | |
| 2 | In Finder, press Shift-Command-G and go to `/Users/Shared/RYM-test`. Drag the disk image to Downloads and open it there. Drag RYM to Applications in its window, eject the disk image, and open RYM from Applications. | The window shows RYM beside Applications. No warning. RYM opens at Home. It says that you need to choose or download a speech model, and lists the permissions. macOS asks nothing yet. |
| 3 | Settings, Models, Model library: Add File…, Speech, press Shift-Command-G, and pick the model in `/Users/Shared/RYM-test`. | "Loading", then the name of the model. The first time can take 20 s. |
| 4 | Home, Permissions: choose Allow… next to each one that is not allowed, and do what macOS asks. Note which were already allowed. | After the microphone prompt, RYM is in front again. In the end all say "Allowed", and RYM is ready without a relaunch. It can say "Starting…" for about 10 s first. |
| 5 | Open a new TextEdit document. Hold Right Option, say a sentence, release. | An overlay while you speak, then your sentence in the document. The orange dot in the menu bar goes away. |
| 6 | Hold Right Option, speak, press Escape, release. | No text. |
| 7 | RYM Settings: turn on Save dictations under Dictation. Shortcuts, Hands-free: choose Change and press Right Command. In TextEdit, press Right Command, say a sentence, press it again. | Your sentence in the document. |
| 8 | Select a word in TextEdit and copy it. Press Right Command, speak, click on the desktop, press Right Command. | The overlay says "Not pasted". The document stays the same. |
| 9 | In TextEdit, press Command-V. Then choose Copy in the overlay and press Command-V again. | First the word you copied, then the sentence. |
| 10 | Quit RYM from its menu and open it from Applications. Open it once more to see Home. | Ready, with the same model. Home lists the sentences of steps 7 and 8. |
| 11 | Delete one sentence, then choose Clear History…. Quit and open RYM as before. | Home lists no dictation. |
| 12 | In TextEdit, press Right Command, speak, and quit RYM from its menu. | The orange dot goes away. No text. |
