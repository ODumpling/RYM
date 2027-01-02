# <img src="assets/logo.png" width="360" alt="RYM: Run Your Mouth">

Offline dictation for macOS and [Linux](#linux). Hold Right Option, or a key you choose, speak, release. The text is pasted into the focused app. Speech recognition is always on your computer, and audio never leaves it. Text leaves it only if you add a key for [Anthropic, OpenAI or Google](#cloud-models) and choose that service for a mode, or if you [share](#share-with-an-agent) a part of a meeting with an agent.

Created in [T3 Code](https://t3.codes).

RYM comes as a menu bar app and as a command-line tool. Both use the same engine.

## Install the app

RYM needs a Mac with Apple silicon and macOS 14.2 or later. It was tested only on macOS 26 and an M3 Pro.

1. Download `RYM-<version>-arm64.dmg` from the [latest release](https://github.com/ODumpling/RYM/releases/latest) and open it. Drag RYM to Applications, and open it there. Up to 0.1.1, the download is a zip with `RYM.app` in it.
2. At Home, [get a speech model](#get-a-model) and allow the [permissions](#permissions).
3. Click into a text field in any app, hold Right Option, speak, and release.

The app is signed and notarized. A disk image that you [build yourself](#package-the-app) is not notarized, and macOS refuses to open it on another Mac that downloaded it or got it by AirDrop.

To update it, choose Check for Updates in Settings or in the menu of RYM, then Install and Relaunch. Your settings, models and permissions stay. RYM looks for updates by itself only if you turn on "Check automatically". The check goes to `rym.ox7.dev` and GitHub, which see your IP address, but it has no ID and nothing about you. RYM installs only an update that is signed with its key. RYM 0.1.0 cannot update itself, so replace it by hand once.

To remove RYM, quit it, [remove its data](#remove-your-data) and move it to the Trash.

## Build

Both need Rust, `cmake` and the Xcode Command Line Tools. The app also needs Node 22.12 or later.

The command-line tool:

```sh
cargo build --release  # target/release/rym
```

The app:

```sh
cd desktop
npm ci
npm run tauri -- build  # target/release/bundle/macos/RYM.app, at the root of the repository
```

The app is signed ad hoc, so macOS asks for the permissions again after each build. To keep them, set `APPLE_SIGNING_IDENTITY` to a code signing identity in your keychain before you build.

This app is for your own Mac. whisper.cpp is built for its chip, and may crash on an older one.

### Package the app

```sh
scripts/package.sh  # target/package/RYM-<version>-arm64.dmg
```

This builds an app for every Mac with Apple silicon, checks it, and packs it. It uses `APPLE_SIGNING_IDENTITY` too, and uploads nothing. `scripts/release.sh` also notarizes it and publishes a release.

### Make a release

1. Set `version` under `[workspace.package]` in `Cargo.toml`, run `cargo check --workspace` to update `Cargo.lock`, and commit both.
2. If a dependency changed since the last release, run `scripts/notices.sh` and commit `assets/third-party.txt`.
3. In a fresh clone of `main`, run `scripts/release.sh build`. It needs a Developer ID Application identity in your keychain, a login that `xcrun notarytool store-credentials rym` saved there once, and the [key for updates](#the-key-for-updates).
4. Test the disk image: run `scripts/test.sh`, then `scripts/desktop-test.sh` with `RYM_APP=target/package/release/bundle/macos/RYM.app`, once with `RYM_OFFLINE=1` and once without. Install it on a clean Mac, such as a new virtual machine, and dictate with it.
5. Run `scripts/release.sh publish` in the same clone. From then on, every RYM that looks for an update finds it.
6. Open <https://rym.ox7.dev/latest.json>, which must show the new version. Update the previous release with Check for Updates, and dictate with it.

#### The key for updates

The private key is `~/.tauri/rym_updater.key`, or the file in `RYM_UPDATER_KEY`. Next to it are `rym_updater.key.pub` and `rym_updater.password.txt`. Keep a copy of all three in a safe place. Without them no installed RYM can be updated again. The public key is in `desktop/src-tauri/tauri.conf.json`.

`rym.ox7.dev/latest.json` is a redirect rule in Cloudflare to `https://github.com/ODumpling/RYM/releases/latest/download/latest.json`. The address is in every installed RYM, so it has to stay.

## Get a model

In the app, open Settings, then Models, then Model library. It lists the models that we picked, with the size, and how fast and accurate each one is:

- The download button gets a model from [Hugging Face](https://huggingface.co/ggerganov/whisper.cpp). Start with Whisper large-v3-turbo (`ggml-large-v3-turbo-q5_0.bin`, 574 MB), the default.
- Add File… uses a model that you already have, from where it is: one for whisper.cpp, or Parakeet TDT or Cohere Transcribe as a GGUF file. This works offline.

Parakeet and Cohere Transcribe are not Whisper models:

| Model | Size | License |
| --- | --- | --- |
| [Parakeet TDT 0.6B v3](https://huggingface.co/handy-computer/parakeet-tdt-0.6b-v3-gguf) | 740 MB | [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) |
| [Cohere Transcribe 2.0](https://huggingface.co/handy-computer/cohere-transcribe-2.0-gguf) | 1.40 GB | Apache 2.0 |
| [Cohere Transcribe (03-2026)](https://huggingface.co/handy-computer/cohere-transcribe-03-2026-gguf) | 1.56 GB | Apache 2.0 |

- [Parakeet TDT 0.6B v3](https://huggingface.co/nvidia/parakeet-tdt-0.6b-v3) is by NVIDIA, and Cohere Transcribe is by Cohere. The downloads are their models, converted to GGUF and made smaller by the authors of [transcribe.cpp](https://github.com/handy-computer/transcribe.cpp).
- Cohere Transcribe (03-2026) does not say when each word was said. In a [meeting](#meetings), a stretch of speech is then one line, with the time of its start.
- They run in a process of their own, `rym-speech-model`, which macOS denies the network, the microphone and changes to your files. If it ends in the middle of a dictation, RYM starts it again and transcribes once more.

RYM loads and tests a new model before it lets go of the old one. If the file is missing or does not load, dictation goes on with the old model. RYM remembers your choice. If your file is gone the next time RYM starts, it uses the default model, if installed.

### Manage your models

Models in Settings shows which models are in use and in memory. The library has all of them. Search it, or show only one type. Click a name to see where the model is, whether RYM downloaded it and whether it works. All of this works offline.

- **Download** shows the size and the source first. RYM installs a file only if its size and SHA-256 match the ones Hugging Face publishes. Until then, or if the download fails, a file that is already there stays. An interrupted download starts from the beginning. RYM needs enough free disk space before it starts.
- **The circle** in front of a model switches to it. A dictation that you already began still arrives. For the speech model, the menu of RYM does the same.
- **Unload** frees the memory, after the dictation that uses the model. RYM loads it again for the next one, which takes longer then.
- **Remove…** deletes a model that RYM downloaded, if its SHA-256 is still right. It only forgets a file of your own, wherever it is, and never deletes it. That includes a model that you put in the place of a download yourself, for example with `curl`. RYM names the modes that need the model. The speech model in use can only be removed once you use another one.

RYM uses the network only for these downloads, for [updates](#install-the-app) and for [cloud models](#cloud-models).

For the command-line tool, use the default model that the app downloaded, or get it yourself:

```sh
curl -L --fail --create-dirs \
  -o "$HOME/Library/Application Support/rym/models/ggml-large-v3-turbo-q5_0.bin" \
  https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3-turbo-q5_0.bin
```

`rym` takes any whisper.cpp model with `--model PATH`, but not Parakeet or Cohere Transcribe. It does not use the choice made in the app. On an M3 Pro, for a 4.8 s clip:

| Model | Median of 9 | Range | Fixture text exact |
| --- | --- | --- | --- |
| large-v3-turbo-q5_0 (default) | 668 ms | 665–670 ms | 9/9 |
| small.en | 190 ms | 188–191 ms | 0/9 |
| base.en | 68 ms | 68–69 ms | 0/9 |
| Parakeet TDT 0.6B v3, in the app | 73 ms | 72–76 ms | 9/9 |
| Cohere Transcribe 2.0, in the app | 165 ms | 162–169 ms | 9/9 |
| Cohere Transcribe (03-2026), in the app | 188 ms | 187–195 ms | 9/9 |

### Get a language model

A language model on your Mac can clean up or rewrite a dictation. RYM comes without one. The model library in Settings has two ways:

- Download one of the models that we picked. They are under the Apache 2.0 license, except DeepSeek R1, which is under the MIT license, and the Llama models, which are under [the license of Meta](https://www.llama.com/license/). GPT-OSS and DeepSeek R1 answer without their reasoning, so that none of it is in your text. Without it, they make more mistakes. Mistral 7B is old, and often adds remarks to a dictation or does what it says. Start with [Gemma 4 E2B](https://huggingface.co/google/gemma-4-E2B-it-qat-q4_0-gguf) by Google (3.35 GB), which RYM was tested with the most.
- Add File… uses another chat model in the GGUF format that you already have, from where it is.

The mode [Clean](#clean) has a model of its own, [S1-mini](https://huggingface.co/superwhisper/s1-mini-GGUF) by Superwhisper (484 MB). It follows no instructions, so your own modes and meeting summaries cannot use it, and Clean uses no other model. RYM checks that by the content of the file. S1-mini is under the Apache 2.0 license, with the added term that it keeps the name "S1-mini" by "Superwhisper".

What happens then:

- RYM loads the model when you choose it, choose Load, or dictate in a mode that uses it. The first dictation takes some seconds longer then. RYM says so if the file is damaged, is not a chat model, or needs more memory than this Mac has for models.
- The model stays in memory until you choose Unload or quit RYM. S1-mini and the other model can both be there. While they wait, they do not slow down speech recognition.
- Each model runs in a process of its own, `rym-language-model`, which macOS denies the network, the microphone and changes to your files.

## Run the app

RYM lives in the menu bar and has no Dock icon. The icon shows whether RYM is ready, recording, processing, paused, not set up yet, or has failed at a dictation. The menu opens the window, the [meetings](#meetings) and the [saved dictations](#history), starts a meeting, copies the last transcript, and pauses dictation. It also switches the microphone, the [speech model](#get-a-model) and the [mode](#modes).

RYM records from the input that macOS uses, unless you choose another microphone in the menu. While that one is not connected, RYM uses the input of macOS again.

While you dictate, RYM pauses what plays in an app that the media keys control, such as Spotify or a video in a browser, and lets it play on when the recording ends. It also mutes the output of the Mac meanwhile, for sound that cannot pause, such as a call. What you had paused or muted yourself stays so.

The window has four pages: Home with the status and the [saved dictations](#history), Dictate with the [modes](#modes), Meetings, and [Vocabulary](#vocabulary). Settings opens over the page, from the sidebar or with Command-Comma.

- The first time, the window opens at Home and shows the [permissions](#permissions) that RYM needs. macOS asks for one only when you choose Allow… next to it. Dictation starts when all are allowed. If Home lists another problem, solve it and choose Check Again.
- If you take a permission away while RYM runs, dictation stops until you allow it again and reopen RYM.
- While you dictate, an overlay at the bottom of the display in use shows the input level and the time, then that RYM transcribes and pastes. It never takes the keyboard, and clicks go through it unless it has a button. If the text was not pasted, it offers Copy and Dismiss. If RYM cannot confirm the paste, it offers them for 8 seconds, or until you dictate again if VoiceOver is on. Control-Shift-Command-C copies and Control-Shift-Command-D dismisses. Other apps do not get these keys while the overlay shows them on its buttons. If another app has reserved one for itself, the button does not show it and needs the mouse. With Reduce Motion on, nothing in it moves.
- Under Dictation in Settings, you choose one of four themes for the overlay. All of them say the same.
  - Horizon, the default, glows along the whole lower edge of the screen. It can have two colors of yours, one for the middle and one for the edges, and hide the ear in the middle. Without colors, it adapts to light and dark.
  - Chronograph is a small dial that keeps the last six seconds of your voice on its rim. It shows the mode only for a moment at the start.
  - Cove is a small control with a caption above it.
  - Dot display is a small screen of dots.
- "Show words while you speak", below the themes, adds what RYM hears so far to the overlay. It is off at first, because it uses more power and memory. Gray words can still change. RYM never pastes or saves them: the text you get comes from the complete recording, as without the preview. If your speech model takes more than half a second for the shortest sound, Settings says that it is too slow, and the overlay shows no words.
- Copy Last Transcript copies your last dictation as RYM heard it, before your [vocabulary](#vocabulary) or a mode changed it. RYM keeps it in memory until the next one, or until you quit.
- Settings has two shortcuts. Push to talk records while you hold the key, Right Option at first. Hands-free is off until you choose a key: press it to start, and again to finish. Escape cancels both.
- A shortcut is one modifier key, or one of F13 to F20. RYM only listens to the keyboard, so the app in front gets the key too. A modifier key does nothing there on its own. F13 to F20 can do something in some apps, and macOS may use F14 and F15 for the screen brightness and Fn for its own menu. Two quick presses of a Command key open Type to Siri, if it is on.
- A hands-free modifier key counts when you press and release it alone. Command-C or an Option-click does not start a recording.
- Changing a shortcut discards a recording in progress.
- Closing the window does not stop dictation. Open the app again, or choose Open RYM in the menu, to bring it back.
- Pause Dictation discards a dictation in progress. RYM does not dictate until you choose Resume Dictation, even if you quit and reopen it. It does not pause a [meeting](#meetings).
- Opening a second copy does nothing while RYM runs.
- Only one of the app and [`rym run`](#run-in-a-terminal) dictates at a time. If `rym run` was first, Home says so, and everything else in the app works. Quit `rym run`, then choose Check Again.

### Modes

A mode is a writing style, such as notes or a polite email. Two are built in and cannot be deleted: Plain pastes your words without a language model, and [Clean](#clean) tidies them. Under Dictate you can create modes of your own, with a name, instructions and examples, and edit, duplicate or delete them.

Each mode says which language model rewrites your words. With "On this Mac", it is the [one that you chose](#get-a-language-model), and your text stays on this Mac. With "Anthropic", "OpenAI" or "Google", RYM [sends it over the internet](#cloud-models). With "None", the mode pastes the plain transcript, and the overlay says so. If the model fails or you press Escape, RYM pastes nothing and offers the transcript. It never uses another model instead.

- RYM uses the default mode unless you [say otherwise](#modes-for-apps). Choose it in the menu or under Dictate. RYM remembers it.
- A mode can have extra text to work with: the selected text, the clipboard, or both. Both are off until you turn them on in the mode. RYM does not read them for a mode without a language model.
- A dictation keeps the mode it started with, even if you switch, edit or delete that mode before the text arrives. Only what may go to a [cloud model](#cloud-models) follows your last change.
- If you delete the default mode, RYM goes back to Plain.
- They are in `~/Library/Application Support/rym/settings/modes.json`, which RYM does not encrypt. If RYM cannot read that file, it starts with Plain and Clean only and keeps a copy as `modes.json.unreadable`.

#### Clean

Clean removes filler words and repetitions, and fixes punctuation and capitals. It always uses [S1-mini by Superwhisper](#get-a-language-model), on this Mac. Under Dictate, its row offers the download.

- It has three settings in place of instructions: the styling from casual to formal, the structure as prose or lists, and the context, which is general or email. They are in `modes.json` too.
- It gets your words, with your vocabulary, and nothing else. It never reads the selected text or the clipboard.
- If you say only filler words, such as "um", RYM pastes nothing. That is no failure, and the overlay says so. Copy Last Transcript still has what you said, but the [history](#history) does not.
- It is for English only. With a [speech model](#get-a-model) from the library for another language, RYM pastes nothing and offers the transcript.
- It tidies a long dictation in parts of about 3000 characters. In a very uniform list, S1-mini can add lines that nobody said.
- If you had a mode of your own that was named Clean, it is now Clean 2.

### Cloud models

These are optional, and off until you set one up. Anthropic, OpenAI or Google can then write the text of a mode, over the internet.

| Service | Model | Sent to | Make a key | What it keeps |
| --- | --- | --- | --- | --- |
| Anthropic | Claude Haiku 5.5 | `api.anthropic.com` | [Claude Console](https://platform.claude.com/keys/api-keys), for one workspace | [Depends on your account](https://platform.claude.com/docs/en/manage-claude/api-and-data-retention) |
| OpenAI | GPT-6 Luna | `api.openai.com` | [OpenAI Platform](https://platform.openai.com/settings/organization/api-keys) | [Logs for up to 30 days](https://developers.openai.com/api/docs/guides/your-data), to look for abuse. It does not train on them by default |
| Google | Gemini 3.5 Flash-Lite | `generativelanguage.googleapis.com` | [Google AI Studio](https://aistudio.google.com/apikey), in a project with billing | [Depends on billing](https://aistudio.google.com/docs/terms), see below |

1. Create an API key. The service bills your account for each dictation.
2. In Settings, choose Add Key… for the service under Cloud Models. RYM keeps it in the keychain of your Mac. There you can also test, replace and remove it.
3. Edit a mode and choose the service as its language model. RYM lists what it will send, and where. The selected text and the clipboard each need a permission of their own. It counts only for that service, so if you choose another one, RYM asks again.

**Use Google only with a key from a project with billing.** Without billing, Google uses your text to improve its products, and people may read it. In the UK, the EEA and Switzerland, Google allows only keys with billing for this. With billing too, Google [keeps your text for 55 days](https://aistudio.google.com/docs/usage-policies) to look for abuse, and its staff may read what it flags. Your project can also have [logs of its own](https://aistudio.google.com/docs/logs-policy). You can turn off only those, on the Logs page in AI Studio.

The test of a key only looks up the model. It does not tell whether the key has billing, or whether it may write. A restricted key of OpenAI needs permission to write responses, and to read models for the test.

All other modes stay offline. One dictation in such a mode is one request to the service that you chose for it:

| Sent | Not sent |
| --- | --- |
| What you said, as text | Your voice |
| The instructions and examples of the mode | The name of the mode, and your other modes |
| The selected text and the clipboard, each only if you allow it in the mode | Your history and earlier dictations |
| Your API key for this service, and that the request is from RYM | Your other API keys, the app you dictate into, your name, or anything that identifies this Mac |

The service also sees your IP address. If a request fails, RYM pastes nothing, offers the transcript, and does not try again by itself or with another service.

### Modes for apps

RYM can use another mode in some apps, such as one for email in Mail and Plain in a code editor. Under Dictate, choose Add App…, pick the app and choose its mode. The switch turns that off for a while.

- For each dictation, RYM takes the mode that you chose for it alone, or else the one for the app, or else the default.
- To choose a mode for one dictation, use Next Dictation in the menu. Automatic takes that back. A recording that you cancel, or that fails, does not use it up. One without speech does. RYM forgets it when it quits.
- If you use Clean or have modes of your own, the menu bar shows the one for the app in front, before you speak. While you record, the overlay shows the one that this dictation has.
- What counts is the app that has the keyboard when the recording starts. For a panel over another app, such as Spotlight, that is the app of the panel, and only the overlay shows its mode.
- RYM knows an app by its bundle identifier, and does not look into its windows for this. An app without one gets the default mode.
- If you delete the mode of an app, that app gets the default mode until you choose another.
- The list is in `~/Library/Application Support/rym/settings/apps.json`.

### Vocabulary

RYM can write names, terms and abbreviations your way, without a language model. Add them under Vocabulary, where you can also edit, disable and delete them, and try a sentence.

- With only "Write", RYM corrects the capitals and hyphens of that word: "GitHub" for every "github". A term "IT" also changes every "it", and RYM says so while you type.
- With "When RYM hears" too, RYM replaces that phrase with exactly your text. Use it for an abbreviation, or for a name that RYM hears as another word, such as "superbase" for "Supabase".
- Only complete words count, in any case. A space and a hyphen are the same, but a phrase does not go on after a comma or a period.
- If several entries match, the one that starts first wins, then the longest. RYM does not look at the replaced text again.
- It works in every mode. A mode gets the corrected text.
- Copy Last Transcript in the menu has what RYM heard, also with the history off.
- It is in `~/Library/Application Support/rym/settings/vocabulary.json`, which RYM does not encrypt. If RYM cannot read that file, it starts with an empty vocabulary and keeps a copy as `vocabulary.json.unreadable`.

The vocabulary does not help RYM to hear a name. The command-line tool does not use it.

### Meetings

RYM can record a meeting: your microphone, and what you hear on this Mac, as two separate tracks. It saves both and transcribes them on this Mac, and you can read, search, play and export the transcript.

Choose Start Meeting in the menu or under Meetings. RYM starts one by itself only if you let it [record your calls](#record-calls-automatically). Ask the others before you record them: RYM does not tell them.

- The first time, macOS asks for the microphone and for the system audio. If you do not allow the system audio, RYM records only your microphone and says so.
- A small window shows the meeting until you stop it, with the time and each source: its level, and whether it is recorded, silent, muted or lost. It never takes the keyboard. Drag it where you like. The menu bar icon and the microphone indicator of macOS show the recording too.
- Pause releases the microphone and the system audio until you choose Resume. Mute Me does that for the microphone alone. Nothing from that time is recorded.
- If you connect a headset, or choose another microphone in System Settings, the meeting goes on with that one. The system audio does not depend on the output that you use. If a source is lost, RYM says so, records the other one, and keeps trying.
- You can dictate during a meeting. Both hear your microphone, and the meeting has the dictation too. Pausing or muting one does not affect the other.
- A meeting never pastes anything. Stop or quitting RYM ends it.

RYM tells you this before the first meeting:

- An hour takes about 230 MB. The audio stays after RYM has transcribed it, so that you can check the text or find the speakers later, until you delete it. Turn off "Keep the audio after transcription" to have RYM delete it then.
- RYM transcribes during the meeting, and may need some time after it. A dictation comes first. If a part cannot be read, RYM says so and offers to try again.
- If RYM or your Mac stops during a meeting, what was recorded is kept. RYM then offers to finish the transcript or to discard the meeting.
- RYM warns you if the disk has room for less than 2 h more, and stops the meeting before the disk is full.
- Meetings are in `~/Library/Application Support/rym/meetings`, which RYM does not encrypt. Only your macOS account can read them. Deleting one removes its audio, its transcript and its summary. A backup, such as Time Machine, can still have a copy.

RYM can also find out who said what, on this Mac. That needs a speaker model of 107 MB, which you download or choose under Models in Settings. Without one, a meeting has no speakers:

- RYM finds the speakers once the meeting is over, and calls them Speaker 1, Speaker 2 and so on. It never knows a name.
- Open Speakers in the window with the meeting to give them names, to say that two of them are the same person, or to correct a single part. RYM keeps that when you choose Find Speakers Again.
- RYM says where it is not sure, and who else speaks at the same time. It can take two people for one if their voices are alike, or if more than eight speak.
- If it fails, the transcript is still complete. The audio then stays until you try again or delete it, even if RYM is not to keep it. You can also find the speakers of an old meeting, if it still has its audio.

Choose Meetings in the menu to read them. They are apart from the [history](#history) of your dictations, and its setting does not change them:

- The list has each meeting with its title, start, length and state. RYM names a meeting after its time, such as "Thursday evening meeting", and you can change that.
- The search looks through all meetings: what was said, their titles, and the names that you gave. It finds words by their beginning, without regard to case or accents. Return goes to the next match, and Shift-Return to the one before.
- Click a time to hear the meeting from there, if RYM still has its audio. Without audio, all else works the same. RYM plays nothing while it records a meeting.
- Click a time and then another one with Shift, or drag over the text, to select lines. Copy takes these or the whole transcript. You can also export it as plain text or as Markdown. Both can have the times and the speakers.
- The text never hides a gap. It says in its place where RYM recorded or transcribed nothing, which text is [unclear], and which speaker is a (guess).
- All of it works with the keyboard. Command-F goes to the search. In the transcript, the arrow keys, Home and End go through the lines, with Shift they select, Return plays, Command-A selects all, and Command-C copies.

#### Record calls automatically

Turn on "Record Teams and Slack calls automatically" under Meetings in Settings. It is off at first. RYM then records each meeting and call in Microsoft Teams, and each huddle in Slack, and stops when it ends.

- RYM asks macOS which apps use the microphone and play sound. If Teams or Slack does both for 3 s, that is a call. RYM does not hear anything before that, so the first seconds are missing. A voice message or a ringtone is no call.
- The meeting ends once the app has done neither for 10 s. So it goes on while you are muted, and through a short loss of the connection.
- If you stop the meeting yourself, RYM does not start another one in the same call. A meeting that you started yourself goes on after the call.
- RYM does not recognize calls in a web browser, because it cannot tell them from other pages with sound.

#### Summaries

Once the transcript is done, the [language model on this Mac](#get-a-language-model) can write a summary of a meeting. Choose Write Summary above the transcript. RYM never does that by itself, and never sends a meeting to a cloud model. An agent can, if you [share a summary](#share-with-an-agent) with it.

- The summary has an overview, the decisions and the tasks. Each has the times of the lines that it is from. Click one to read what was really said, and Back to Summary to go on.
- **The model makes mistakes, so check them.** RYM looks for the names, dates and numbers in those lines and warns you if they are not there. It only compares words, so something without a warning can still be wrong, such as the person who has to do a task.
- If nobody said who does a task or until when, RYM says "not specified". If the transcript has gaps, it says what is not in the summary.
- It takes some minutes. A dictation comes first. You can cancel, and go on later if RYM was not quit meanwhile.
- You can change, add and remove everything, and export it as Markdown. If you let RYM write a new summary, yours stays until you choose the new one. If the transcript or a name has changed since, RYM says so.
- Under Instructions, you can say what the overview is to be about. Narrow ones, such as "only the risks", can still bring other points.

### Share with an agent

An agent on your Mac, such as Claude Code, can read a summary, or lines of a transcript, that you pick. It gets nothing else, and sharing is off at first and after each start of RYM.

1. In Settings, under Agents, turn on "Let agents read what you share".
2. Connect Claude Code once: copy the first command under Connect Claude Code and run it in Terminal. The second command disconnects it.
3. In Meetings, choose Share Summary…, or select lines of a transcript and choose Share…. A preview shows all that an agent would get. Choose Share there.
4. Ask for it in Claude Code, such as "Read what I shared from RYM and list the open questions".

- While something is shared, the menu bar says "Sharing" next to the icon. Stop Sharing in the menu ends all shares, and Settings lists each one. Deleting the meeting, turning sharing off and quitting RYM end them too.
- **The agent may send the text to its own provider**, and may keep what it has read. Claude Code does both. Stop Sharing takes nothing back.
- Any program that runs as you can read what is shared, not only your agent.
- Somebody in a meeting can say something that an agent takes for an instruction. RYM marks the text as a quotation, but do not let the agent act on it without asking you.

### History

RYM saves no dictation unless you turn on "Save dictations", at Home or under Dictation in Settings. Then it saves the text and time of each finished dictation, even if the paste failed. If your vocabulary or a mode changed the text, it also saves what RYM heard. It does not save cancelled dictations, or those of only filler words in the mode Clean, and never the audio. At Home you can search, copy and delete them.

- They are in `~/Library/Application Support/rym/history.sqlite3`, which RYM does not encrypt. Only your macOS account can read it.
- If you turn it off, RYM saves nothing new. What it saved stays until you delete it.
- Deleting also overwrites the text in the file and in its search index. Clear History removes the file. A backup, such as Time Machine, can still have an older copy.
- If RYM cannot save a dictation, it still pastes the text, and Home shows the reason.

### Remove your data

Quit RYM first. Then delete these in `~/Library`. In Finder, Shift-Command-G opens a folder by its path.

- `Application Support/rym` has the settings, your modes, apps and vocabulary, the history, the meetings and the downloaded models. The command-line tool uses the speech model too. To keep the models, delete everything in it but `models`. A model that you chose with Choose File stays where it is.
- `Caches/io.github.odumpling.rym`, `WebKit/io.github.odumpling.rym` and `Preferences/io.github.odumpling.rym.plist` are what macOS keeps for the app. They hold no dictations.

If you connected Claude Code, run `claude mcp remove --scope user rym`. If you added API keys, choose Remove Key… for each in Settings before you quit RYM. Or delete `io.github.odumpling.rym.anthropic`, `io.github.odumpling.rym.openai` and `io.github.odumpling.rym.google` in Keychain Access.

macOS also remembers the permissions. To make it forget them, run this while `RYM.app` is still installed:

```sh
tccutil reset All io.github.odumpling.rym
```

## Run in a terminal

```sh
target/release/rym run                  # hold Right Option to dictate
target/release/rym transcribe clip.wav  # text on stdout, timing on stderr
target/release/rym paste "some text"
target/release/rym type "some text"    # key by key, into a remote desktop
```

Holds under 300 ms are ignored. Pressing any other key during a hold cancels it. Each transcript is also printed to stdout. Ctrl-C quits.

Only one RYM dictates at a time. While the app or another `rym run` does, `rym run` ends with an error that says to quit that one first. Pause Dictation in the app is not enough. `transcribe`, `paste` and `type` always work.

The text goes to the field that had focus when the hold began. If the focus has moved, or the field is a password field, nothing is pasted and `rym` says so. After a paste, `rym` checks that the field shows the text. If the field does not, `rym` reports the paste as unconfirmed and never repeats it. In every case your previous clipboard comes back, unless you copied something newer.

`type` waits 5 s, so that you can click into the field. `--layout` is the Windows keyboard layout of the remote computer, `gb` or `us`. Line breaks become spaces. A key, a click or another app in front stops it. RYM cannot see whether the text arrived, or whether the field is for a password.

## Linux

The app and the [command-line tool](#run-in-a-terminal) work on Linux with Wayland. The rest of this page is about a Mac. It holds on Linux too, unless it says otherwise here.

They need a desktop with the protocols of wlroots, such as Hyprland or Sway. They were tested on Sway, with GTK 3 and 4, Chromium, foot and an X11 app. On GNOME, KDE and X11, the app says that it cannot paste, `rym transcribe` works, and `rym run` says what is missing.

1. Install Rust, Node 22.12 or later, and the libraries. There is no download to install yet.

   ```sh
   # Arch
   sudo pacman -S --needed curl cmake clang pkgconf alsa-lib dbus webkit2gtk-4.1 gtk-layer-shell libayatana-appindicator
   # Ubuntu
   sudo apt install curl cmake clang pkg-config libasound2-dev libclang-dev libdbus-1-dev libwebkit2gtk-4.1-dev libgtk-layer-shell-dev libayatana-appindicator3-1
   ```

2. Run `scripts/install-linux.sh`. It builds the app and installs it in `~/.local`, for you alone. Run it again to update, or with `--remove` to remove the app.
3. Open RYM from your app launcher, and get a speech model. RYM does not use a GPU on Linux yet, so take a small one. On an Intel i5-6500T with 4 cores, a 4.8 s clip took about 50 s with `ggml-large-v3-turbo-q5_0.bin` and 2.4 s with `ggml-base.en.bin`.
4. Choose Allow at Keyboard, then restart the computer. This adds you to the group `input`, as `sudo usermod -aG input $USER` does. Wayland tells an app nothing about keys outside its windows, so RYM reads them from the kernel. Every program that you run can then do that too, and see what you type.
5. Hold Right Control to dictate.

For the command-line tool alone, `cargo build --release` needs neither Node nor WebKitGTK and gtk-layer-shell.

What is different from a Mac:

- RYM knows the window that has the focus, but not the field. It pastes nothing if the window changed, but it cannot tell a password field.
- A paste counts as confirmed once an app has taken the text from the clipboard.
- An X11 app that runs on Wayland gets the text beside the selected text, not in its place.
- The menu of RYM is in the tray of your bar. Without a tray, open RYM again to get its window.
- The app does not update itself.
- The buttons of the overlay have no keys.
- The window of a meeting moves once you let go of it.
- The API keys for [cloud models](#cloud-models) are in the keyring of your desktop, such as GNOME Keyring or KWallet. Without one, RYM cannot save a key.
- RYM can [record calls by itself](#record-calls-automatically) in Slack and in teams-for-linux, because Microsoft has no Teams for Linux.
- A mode can read what you copied last, but not what is selected.
- The data is in `~/.local/share/rym`.
- `rym type` is missing.

## Permissions

macOS grants these to `RYM.app`, or to the app that launches `rym`, such as your terminal.

- Microphone, to record
- Accessibility, to paste, and to check the focused field
- Input Monitoring, to see the hotkey. macOS usually allows this together with Accessibility.
- System Audio Recording Only, for the others in a [meeting](#meetings). Dictation does not need it, and `rym` never asks for it.

Settings in `RYM.app` shows each one and opens the right pane of System Settings. For `rym`, set them in System Settings > Privacy & Security, then restart the app that launches it.

If RYM still says "Not allowed" after you allowed it, macOS may remember an earlier build with another signature. Quit RYM, remove it from the list in System Settings with the minus button, open RYM and allow it again.

## Develop the app

```sh
cd desktop
cargo build -p rym-desktop --bin rym-language-model  # only for language models
cargo build -p rym-desktop --bin rym-speech-model    # only for Parakeet and Cohere Transcribe
cargo build -p rym-desktop --bin rym-mcp             # only for sharing with an agent
npm run tauri -- dev  # quit RYM first; permissions come from your terminal
npm run build         # checks the types and builds the frontend
```

`desktop/src-tauri` is the Rust side, with the programs for language models, for speech models other than Whisper and for agents in `src/bin`, and `desktop/src` is the main window with its pages and Settings, the window with the saved meetings, the overlay and the window of a meeting, in React. Cargo commands at the root leave the app out. Add `--workspace` to include it, after `npm run build`.

RYM keeps its data in `~/Library/Application Support/rym`. Set `RYM_DATA_DIR` to use another folder. Set `RYM_AUDIO_FILE` to a WAV file to have the app hear that instead of the microphone. Set `RYM_FORMAT_FILE` to have the content of that file as the answer of the language model on this Mac, also in the mode Clean, where `{context}` stands for the extra text that the mode read. Set `RYM_DOWNLOAD_URL` to a server on your Mac in place of `https://huggingface.co`, whose files must pass the same checks. Set `RYM_MEETING_DIR` to have a meeting write its events and samples to that folder. Set `RYM_CLOUD_URL` to a server on your Mac as a stand-in for Anthropic, OpenAI and Google. It gets only keys that start with `test-`, which RYM keeps apart from yours.

## Tests

```sh
scripts/test.sh
```

This checks everything that can run unattended. It needs the default model and Node, but no permission and no keyboard or window. It dictates the fixture through the real engine and model into a private clipboard. `cargo test --release` alone tests the engine and the command-line tool, and skips the app.

The tests of real rewriting are apart, because they need the [language model](https://huggingface.co/google/gemma-4-E2B-it-qat-q4_0-gguf/blob/main/gemma-4-E2B_q4_0-it.gguf), in `~/.cache/rym-test-models` or at the path in `RYM_LANGUAGE_MODEL`:

```sh
cargo test --release -p rym-desktop --test language_model -- --ignored --test-threads=1
cargo test --release -p rym-desktop --test summary -- --ignored --test-threads=1 --nocapture
```

The test of the mode Clean in the first one, and one in the app itself, need S1-mini instead, as `s1-mini-q4_k_m.gguf` in the same folder or at the path in `RYM_CLEANUP_MODEL`:

```sh
cargo test --release -p rym-desktop --bin rym-desktop -- --ignored s1_mini
```

The one of `summary` writes summaries of two invented meetings and says what it found and what is wrong.

Those of Parakeet and Cohere Transcribe need the three files of the library, under their own names in `~/.cache/rym-test-models` or in the folder in `RYM_SPEECH_MODELS`:

```sh
cargo test --release -p rym-desktop --test speech_model -- --ignored --test-threads=1
```

The same goes for the test of who speaks when, `cargo test --release --test speakers -- --ignored`. It needs the speaker model in the same folder or at the path in `RYM_SPEAKER_MODEL`.

```sh
scripts/desktop-test.sh            # everything, about 15 min
scripts/desktop-test.sh overlay    # one part
```

This one is opt-in, because it takes the keyboard, the clipboard and the focus. It builds RYM, then presses real keys and checks what arrives. Keep your hands off until it ends. It needs:

- the default model
- an unlocked desktop
- Accessibility and Input Monitoring for your terminal. It starts RYM from there, so `RYM.app` needs no permission of its own. `quit` uses the microphone, for a second, and needs that permission too.
- for `meeting`, `saved-meetings`, `speakers`, `review`, `journey` and `full-disk`, a virtual microphone called [BlackHole 2ch](https://github.com/ExistentialAudio/BlackHole), and all permissions for `RYM.app` itself. Without that microphone they are skipped.
- no running RYM and no running TextEdit

| Part | Checks |
| --- | --- |
| `textedit-cli`, `textedit-app` | Takes into a disposable TextEdit document: back to back, cancelled, too short, silent, after a change of focus, into a password field, after a failed paste, and with something copied meanwhile |
| `overlay` | The overlay of the app never takes the keyboard |
| `starting` | Push-to-talk pressed while the app starts: a notice says that it was not ready, leaves the keyboard alone and goes by itself. Nothing is recorded, and the next dictation works |
| `preview` | Words in the overlay while you speak: only if switched on, with the focus and the cursor untouched, gone after Escape, and in no file or log. The text is the same as without them. With a model that is too slow, Settings says so |
| `shortcuts` | Every shortcut key, picked in Settings |
| `menu` | The items of the menu, and the microphone and the speech model switched in it, also with a microphone that is not connected and after a restart |
| `modes` | Modes created, renamed and deleted in Settings and switched in the menu bar, also after a restart |
| `formatting` | A stand-in for a language model that answers late, badly or never, with Escape, a change of focus or another take meanwhile |
| `apps` | An app picked in Settings gets its mode and the formatted text, and one dictation there Plain. An unknown app and a rule without its mode get the default |
| `context` | What each mode reads of the selected text and the clipboard, counted, also with nothing selected, a password, a file or a long text |
| `cloud` | A key for each service added, tested and removed in Settings, and every request that a server in place of the services gets: what is in it, and none for the other modes, without a key, or a second time after a failure. A permission for one service does not count for the next |
| `history` | Dictations saved, deleted and cleared in Settings stay that way after a restart, also in the files |
| `vocabulary` | Words added, edited, disabled and deleted in Settings stay that way after a restart, and change what is pasted. What RYM heard can still be copied |
| `language-model` | Loading and unloading the language model in Settings, a selected paragraph that it makes shorter, and a dictation while the model is missing, killed or cancelled. A dictation arrives while Settings switches or unloads the model. Its process ends with RYM. Skipped without the model as above |
| `models` | Models switched, unloaded and removed in Settings, also during a dictation, with a look at the files after that. Downloads that are refused, wrong, cancelled or interrupted, from a server on this Mac. Works on copies of the default model |
| `paths` | One dictation through Plain, the vocabulary, the language model on this Mac and a server in place of Anthropic: the mode, the text, a failure and the clipboard. Then a change of the mode or the app during a take, a late answer, and no trace of the texts in a file, a log or a request that may not have them. Without the language model, a file stands in for it |
| `meeting` | A meeting with test tones: the two tracks stay apart and on one clock, a pause and a mute leave no sound, another input or output is followed, a dictation meanwhile gets its text, and nothing else is pasted. Stop, Quit and `kill -9` release both sources |
| `saved-meetings` | What RYM says before the first meeting. `kill -9` during a meeting and during its transcription, then finishing or discarding it in the window with the meetings: no text or audio is lost or there twice. No audio is left if it is not to be kept, and nothing at all of a deleted meeting |
| `speakers` | A meeting of two voices, first without a speaker model. The model is downloaded from a server on this Mac, and the speakers are found, named, merged and corrected. That stays after a new analysis and a restart. A broken model, a dictation meanwhile, `kill -9`, and the audio after each of them. Skipped without the speaker model |
| `review` | A meeting with 1800 lines and an hour of audio beside a day of others: search, names, keyboard, copy, both exports, and playback, which a second RYM records. A meeting that records, failed, was interrupted, cannot be read, has no audio, or is deleted while it is open. The history of the dictations stays as it was |
| `summary` | A summary with every warning, one that is out of date and one of an incomplete transcript: links to the lines and back, changes, the export, and all of it after a restart |
| `written-summary` | The language model writes a summary of a meeting, with Cancel, and dictations with and without the same model meanwhile. Each link leads to a line. A newer summary waits and leaves the changes of the user alone. Quitting and deleting the meeting end it. Takes about 15 min in a VM. Skipped without the model as above |
| `sharing` | An MCP client starts the signed `rym-mcp` of `RYM.app`. It reads the lines and the summary of a meeting that were approved in the preview, and nothing else, nothing before that, and nothing after Stop Sharing, a deletion, the switch, Quit or `kill -9`. Without the virtual microphone, only what needs no meeting |
| `journey` | A whole meeting from Start to Delete, of any length: dictations before, during and after it, a pause, corrections, search, summary, export, sharing, and `kill -9` in another one. It measures memory, disk and delay, and looks for network connections. Skipped without [`RYM_JOURNEY`](#a-whole-meeting) |
| `full-disk` | A meeting on a small disk image: a warning, then a stop with everything saved |
| `together` | The app and `rym run` at once: one press gives the text once, and the one that came second says why it does not dictate. `rym transcribe` still works, and after `kill -9` of one the other can start |
| `quit` | Quitting during a recording gives up the event tap and the microphone |
| `first-launch`, `timings` | How fast the app and the tool are, also with the language model |

It uses a temporary data folder. When it ends or fails, it closes what it opened and gives back your clipboard, keyboard layout and focus.

`cargo run --release --example archive` saves and transcribes a meeting from two WAV files, faster than real time and without a window.

Three more scripts measure one thing each. `scripts/bench.sh` compares every installed model, and `scripts/live.sh` compares text while you speak with the text of the complete clip, both unattended. `scripts/capture.sh` plays sounds, records and changes the input for 2 min.

### A whole meeting

`journey` needs a folder with the sound of a meeting, which is made once. This one is an hour; `3` in place of `60` makes one of 3 min:

```sh
mkdir -p ~/hour
cargo run --release --example speakers -- meeting tests/fixtures/meetings/hour.txt 60 ~/hour
RYM_JOURNEY=~/hour scripts/desktop-test.sh journey
```

It also needs the speaker model and the language model. It presses keys and plays sound, so leave the Mac alone meanwhile.

### On Linux

`scripts/linux-test.sh` pastes into real apps, and `scripts/linux-dictation-test.sh` makes whole dictations with a virtual keyboard and microphone. `MODEL=path scripts/linux-app-test.sh` does the same with the app: its first start, its menu, a dictation with the overlay, and a meeting. `scripts/linux-sound-test.sh` pauses and mutes players, and finds the app that has a call. All of them use a desktop and sound of their own, without a screen, and leave yours alone. `scripts/check-systems.sh` checks that the code still compiles for macOS and Linux, on either of them.

## Known limits

- English only, except with Whisper large-v3-turbo Chinese from the library, which is for Mandarin. English words in between can go missing, and numbers can come out as characters. Meeting summaries are made for English only. A Chinese model of your own still transcribes as English.
- RYM needs about a second after it opens, and 8 to 12 s the first time. A dictation key that you press while the menu bar item still says "Starting…" records nothing. The app says so at the bottom of the screen, as soon as it has checked its permissions. `rym run` does not.
- RYM finds a cut-off model file, but not one whose weights changed. Only the download has a checksum to compare.
- The microphone is off between takes and needs 35 to 55 ms to start, so a word spoken at the very moment of the press can lose its first sound.
- Clips over 30 s take longer: a 40 s clip took 1.7 s. Parakeet and Cohere Transcribe get a long clip in parts of up to 25 s, cut at pauses, because Cohere Transcribe (03-2026) skipped words in a clip of a minute.
- Some apps, such as many terminals, do not expose their text. Pastes there are always unconfirmed and keep the transcript on the clipboard for 2 s.
- RYM pauses only the one app that the media keys control. If several play, the others go on, muted.
- macOS cannot mute some outputs, such as most displays. What RYM cannot pause is heard there while you dictate.
- If RYM crashes or is killed during a recording, the Mac stays muted and paused until you change that.
- macOS has no public way to pause other apps, so RYM uses a private one, which an update of macOS can break. RYM then only mutes.
- While a password field has focus, macOS hides every key but the modifier keys from `rym`. A hold still ends when you release the key. A hands-free recording with one of F13 to F20 goes on until you press the key outside the field, or choose Pause.
- In a meeting without headphones, your microphone also hears the others from the loudspeakers, so their words are on both tracks.
- If an app stalls for a moment, macOS can stop giving its sound to RYM. RYM notices and starts again, but a second of that app is missing, or more if another app plays as well.
- While the Mac sleeps, a meeting records nothing, and the time of the sleep is missing from its clock.
- Killing `rym` with `kill -9` in the moment between paste and restore loses the previous clipboard.

## License

[MIT](LICENSE). The app contains [software of others](assets/third-party.txt) under their own licenses, and [Silero VAD](assets/silero-vad/LICENSE). All of these are in `RYM.app`, in `Contents/Resources/licenses`.

After you change a dependency, run `scripts/notices.sh` to write that list of licenses again. It needs the network and cargo-about 0.9 (`cargo install cargo-about`). [`about.toml`](about.toml) names the licenses it accepts for Rust crates, and [`scripts/notices.hbs`](scripts/notices.hbs) is the template for their text.
