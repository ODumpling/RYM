# Updates

RYM can replace itself with a newer release. It uses the [updater of Tauri](https://v2.tauri.app/plugin/updater/).

## When RYM asks, and what it sends

RYM looks for an update when you choose Check for Updates, in Settings or in its menu. If you turn on "Check automatically" in Settings, which is off at first, it also looks when it starts and once a day. It installs an update only when you choose Install and Relaunch.

- The check gets `https://rym.ox7.dev/latest.json`, which leads to a file of the latest [release](https://github.com/ODumpling/RYM/releases) on GitHub. The update itself also comes from GitHub.
- The requests name only the updater. They have no ID and nothing about you, your settings or your dictations. Like every server, those of rym.ox7.dev (Cloudflare) and GitHub see your IP address.

RYM does not install an update during a dictation, during a meeting, or while it works on a saved meeting. It says so, and you can choose it again later.

If RYM is in a folder that only an administrator can change, macOS asks for a password. If RYM runs from a place that cannot change, such as the disk image, or Downloads, where macOS may run a copy of it, the update fails and the old version stays. Move RYM to Applications first.

## How RYM checks an update

The update is signed with a private key that is not in the repository. Its public key is in `desktop/src-tauri/tauri.conf.json`. The signature also covers the version, so whoever controls the address can neither make RYM install something else nor pass off an old release as a new one. The app in it is signed and notarized like the one in the disk image.

## How a release becomes an update

`scripts/release.sh build` packs the notarized app again as `RYM-<version>-arm64.app.tar.gz`, signs that, and writes `latest.json` with the version, the address and the signature. `scripts/release.sh publish` uploads both with the disk image.

The private key is `~/.tauri/rym_updater.key`, or the file in `RYM_UPDATER_KEY`. Next to it are `rym_updater.key.pub` and `rym_updater.password.txt`. Keep a copy of all three in a safe place. Without them no installed RYM can be updated again, and everybody has to download the next release by hand.

## The address

`rym.ox7.dev` needs no server. In Cloudflare, the zone `ox7.dev` has:

1. A DNS record for `rym`, of type AAAA with the address `100::`, proxied. It leads nowhere, because the rule below answers first.
2. A redirect rule. If the hostname is `rym.ox7.dev` and the path is `/latest.json`, a static redirect with status 302 to `https://github.com/ODumpling/RYM/releases/latest/download/latest.json`.

The address is in every installed RYM, so it has to stay. Where it leads can change at any time.
