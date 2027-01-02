# Meetings

`src/meeting.rs` records two tracks: the [microphone](microphone.md), and what all apps play. They are never mixed. `src/archive` saves them and their transcript. [What it does for a user](../README.md#meetings).

## The stream

A meeting is a stream of events. Each belongs to one track and has a time on one clock, the host time that Core Audio stamps on every device.

| Event | Meaning |
| --- | --- |
| `On` | The track records from here, with the name of its input |
| `Audio` | About 100 ms of mono sound at 16 kHz, and the time of its first sample |
| `Dropped` | This part is missing, because the Mac or the reader was too slow, or macOS lost the sound of an app |
| `Silent`, `Heard` | Nothing was to hear for 10 s, and the end of that |
| `Off` | No sound from here, and the input is released: paused, muted, another input, lost, or stopped |

From `On` to `Off`, all time is in an `Audio` or a `Dropped`. Two devices run at slightly different speeds, so place each buffer by its time and do not count samples. At most 60 s wait in memory for a slow reader. Then the oldest become a `Dropped`. A silence of the system audio can come 3 to 4 s late, for [this reason](#a-tap-can-lose-an-app). Its times are right.

Whoever reads the events should know:

- The host time stands still while the Mac sleeps. A meeting goes on after a sleep, but the time of the sleep is not in it.
- Without headphones, the microphone also hears the loudspeakers. The words of the others are then on both tracks, a little later on the microphone.
- The system track has every app, also music and notifications.

## A tap, not a screen recording

macOS has two ways to record what other apps play. Both were tried in a virtual machine with macOS 26.6:

| | Core Audio process tap | ScreenCaptureKit |
| --- | --- | --- |
| macOS asks | "would like access to record your system audio", with Allow | "record this computer's screen and audio", which needs System Settings and an administrator |
| Works after Allow | At once | Not tried |
| Clock | Host time, with no step between buffers over 12 s | Not measured |
| Output changes | Goes on | Not measured |
| If denied | No error, only silence | Not tried |

RYM uses the tap. It asks for less, and it cannot see the screen.

The price is the last row. macOS has no public way to ask whether a tap is allowed, and a denied one looks like a quiet meeting. RYM therefore asks with a private function, `TCCAccessPreflight`, that it looks up while it runs. If a later macOS does not have it, RYM still records. If the system audio is then silent from the start, RYM says that macOS may not allow it, and opens System Settings.

### A tap can lose an app

If an app stalls for some milliseconds while it plays, a tap can go wrong for as long as that app goes on: it hears cuts, and after more stalls only zeros. The user still hears the app, and Core Audio reports no error. A busy Mac is enough. Stopping an app for 40 ms (`SIGSTOP`) shows it within some attempts, on two different outputs. Five ways to set up the aggregate device, also with drift compensation or with the output device in it, all lost the sound at the same moment. Only a new tap hears it again.

`src/meeting/stuck.rs` watches for that. If the system audio is exactly zero for 1 s while any app has its output open, or is cut five times in a second, RYM opens a second tap and changes over at its first buffer. If the new tap has sound within 50 ms, the zeros before it were a loss, and RYM reports them as `Dropped`. Else the app may just be silent, and RYM looks again after 2 s, 4 s and so on, at last once a minute, until something is heard.

A silent app thus costs little. In the first minute of one, RYM opened a new tap 1, 3, 7, 16, 32 and 64 s after the start. None left a gap, and the indicator of macOS did not change. Nothing plays then that the user could hear break. With a sound that stopped and came back 28 times in 73 s, RYM opened a tap each time, and no tone was lost or cut by it. RYM used 3 to 4% of a core then.

Some things remain:

- Up to about 1.3 s of the app's sound is lost, as a `Dropped`. The longest in the test runs was 1.2 s. It can take up to a minute if the app stalls after a long silence, before it is heard again.
- **One app can go missing unnoticed while another one plays**, for as long as the other one does. No event tells of it. RYM notices when the other one is quiet too, or if the sound is cut. This was seen in 1 of 13 test runs, one with a build beside it. A tap for each app could tell.
- If the app was silent for some seconds before it was lost, was cut and not silent, or ended before the new tap was open, the lost part is on the track as silence.
- A real silence of 1.0 to 1.3 s can be reported as a `Dropped`, if it ends just when the new tap opens. That was so for 2 of the 28 above.

## On the disk

Each meeting is a folder with its start as the name, in `~/Library/Application Support/rym/meetings`, readable only by you and not encrypted:

| File | Content |
| --- | --- |
| `microphone.pcm`, `system.pcm` | The sound of each track, and nothing else: 16 kHz, 16 bits, one channel. Only ever longer |
| `meeting.sqlite3` | When each stretch of sound was heard, the gaps with their reason, the transcript and how far it is, what is missing, and a search index |

It takes 64 kB a second for both tracks, 230 MB an hour. The dictations have their own [history](../README.md#history), with another file and another setting.

**Why files for the sound.** Audio is written once, in order, and read in parts. The length of the file is all the progress there is to know, so a `kill -9` between two writes leaves a file that is right up to there. In a database, each part of the sound would pass through the journal too. A WAV file has its length at the start, which is wrong until the end.

**Why SQLite for the rest.** A piece of the transcript, and the time until which the track is read, must change together or not at all. That is a transaction. One database per meeting makes deleting it a matter of deleting a folder, and a damaged one costs one meeting.

The rules that make a stop at any moment harmless:

1. A stretch is noted before its first sound is written. All sound has a time.
2. Text and progress are one transaction. The progress is a number of samples, not a time, because the clocks of devices drift. So the next process goes on at the very sample where the last one stopped: it reads no sound twice, and leaves none out.
3. A segment keeps its number for good. A number is never used again, also not after a retry.
4. A new meeting gets its name when it is complete, and one that you delete first loses it. RYM removes what is left of either when it starts.

Against a power failure, the sound goes to the disk every 10 s, and each transaction at once (`F_FULLFSYNC`).

## The transcript

RYM transcribes while the meeting records, with [windows that end at a pause](live.md), one for each track. It reads the sound from the disk. If the model is slow, the disk has the rest, and the memory does not grow. After a stop, the same code finishes the transcript.

- A dictation comes first. The meeting gives up the window that it reads, and reads it again later.
- A window that fails twice is marked as missing, with its place and the reason. RYM offers to retry exactly that window. The rest of the transcript goes on.
- The model stays loaded during a meeting. If you unload it, the next window loads it again.

**Text from noise.** Whisper invents words for noise, and is as sure of them as of real ones. `large-v3-turbo` wrote these with 0.00 as its chance that nobody speaks:

| Sound | Text | Certainty |
| --- | --- | --- |
| Knocks | "Thank you.", 17 of 20 times | 0.40 to 0.98 |
| Music | "Thank you.", 4 of 4 times | 0.41 to 0.92 |
| Fan | "Thank you.", "I'm going to go to the next one." | 0.26 to 0.74 |
| Typing | "I'm going to go ahead and see you next time." | 0.40 to 0.73 |
| A person who says "Thanks." | "Thanks." | 0.62 and 0.82 |

So RYM asks a second model, [Silero VAD](https://github.com/snakers4/silero-vad) 6.2.0, whether anybody speaks. It gives each 32 ms a probability. A window with fewer than 4 parts above 0.5 is unclear:

| Sound | Parts above 0.5 |
| --- | --- |
| Hiss, a fan, music, typing, a ringing phone, knocks | 2 at most |
| "Yes.", "Okay.", "Bye." and other short sentences, also as loud as noise or music, or 40 dB softer | 10 or more |

RYM **keeps** unclear text and marks it, also where the model itself doubts that anybody speaks. It does not drop it, because the detector misses voices that are far away. In 45 min of the [AMI meetings](https://groups.inf.ed.ac.uk/ami/corpus/) it marked 73 of the 75 windows without speech, and also 53 of the 383 with speech. Nearly all of the 53 came from one microphone in the middle of a table, and most of their text was wrong.

The detector is in RYM, so nothing is downloaded: 0.9 MB, `ggml-silero-v6.2.0.bin` from [ggml-org/whisper-vad](https://huggingface.co/ggml-org/whisper-vad), SHA-256 `2aa269b785eeb53a82983a20501ddf7c1d9c48e33ab63a41391ac6c9f7fb6987`, under the [MIT license](../assets/silero-vad/LICENSE), which is in the app too. If it does not load or fails, RYM writes that to its log, and the transcript goes on without marks.

## What stays, and for how long

- **The audio stays after transcription, unless you choose otherwise.** It is the only way to check a doubtful text, to retry a part that failed, or to find out who spoke. It is only on this Mac, and RYM shows how much each meeting takes. If you switch it off, RYM deletes the audio of a meeting as soon as all of it is transcribed and its [speakers](speakers.md#in-a-meeting) are found. If a part is missing or the search for the speakers failed, the audio stays until you retry or delete it. Without a speaker model, RYM does not wait for one.
- **RYM says all this before the first meeting**, and records nothing until you agree.
- **After a crash or a loss of power**, RYM opens the window with the meetings and offers to finish the transcript or to discard the meeting. It does neither by itself.
- **A disk with little room** gives a warning when there is less than 2 h left. With 250 MB free, RYM stops the meeting and keeps what it has. No other starts until there is room.
- **Deleting a meeting** removes its folder: the audio, the transcript, the search index and what other parts of RYM noted about it. A note that is replaced is also overwritten in the database. A backup, such as Time Machine, can still have a copy.

## Reading a meeting

One window has the list of all meetings and the transcript of one. `src/review.rs` has what does not depend on a window: the title, the search, the gaps, the sound, and the text to copy or export. `desktop/src/meetings` shows it.

- **The title** is a note in the database of the meeting. Without one, it comes from the time of the start. An empty title brings that back.
- **The search** asks the index of each meeting, and also looks at the titles and at the names of the speakers. There is no other index, so nothing of a deleted meeting is left in one. A meeting that cannot be read is in the list as failed, and the search goes on without it.
- **What was said is data.** The window sets it as text and never as HTML. The log has no text, no title and no name.
- **All lines are in the page**, so that VoiceOver and the selection of text reach them. Only lines that change are drawn again.

### The way of the sound

The page asks for 10 s at a time. RYM reads that part of both tracks from the disk, puts it on the clock of the meeting with silence in the gaps, mixes it, and answers with the samples. The page has at most three parts, however long the meeting is, and skips what was paused.

An `<audio>` element would need one file or address for the whole meeting. That means mixing an hour first, or a server for parts of files, and access to files for the page. This way the page gets the number of a meeting and a time to ask with, and never a path. The rules for the content of the page stay as strict as before.

RYM plays nothing while a meeting records, because the system track would have it too.

### Copy and export

- Gaps, missing parts and the end of an unfinished transcript are in the text, each at its time in parentheses. Unclear text has `[unclear]` behind it, and a speaker of whom RYM is not sure has `(guess)`. Without times and speakers, all but the guess stay, because then there is no name to doubt.
- **An echo is left out if the same words are there without it.** Without headphones, the microphone hears the loudspeakers, so what the others say is on both tracks. The window shows both, and marks the one from the microphone as an echo. A copy has only the one from the system audio, and its last line says how many parts it left out. If less than half of its time has text from the system audio, the echo stays, with "Echo" as its speaker. Give it a speaker, and it is a line like any other.
- In Markdown, everything that was said is escaped. No name, title or sentence can make a heading, a hidden link or HTML. A web address stays readable, and some apps make it clickable.

## Decisions

- **Pause and Mute Me close the input.** RYM does not record and then throw away. macOS turns its indicator off, and there is nothing from that time to leak.
- **The microphone follows the choice in the menu, or else the default input**, as the user would expect after connecting a headset. A dictation instead ends with the input it began with.
- **A dictation and a meeting record apart.** Each has its own stream of the same microphone, so neither waits for the other or changes it.
- **A meeting needs permission for the microphone** but not for the system audio.
- **The code of a meeting has no way to paste.**

## What was tested

In a virtual machine with macOS 26.6, on 2026-12-31, with BlackHole 2ch as the microphone and test tones as the sound. Its times are not those of a real Mac. `scripts/desktop-test.sh meeting` repeats the first part, on the samples that RYM recorded:

| Check | Result |
| --- | --- |
| A tone into both tracks | At the same time to within 24 ms |
| A tone that only the Mac plays | On the system track only |
| Tones during a pause of 2.4 s | No buffer from the pause, silence on both sides of it, and no trace of the tones, on both tracks |
| A tone from before a mute until after it | On the microphone track up to the mute and again after it, and all of it on the system track |
| A second input appears, becomes the default and is removed | The microphone track goes on with the new one, then with the old one |
| The default output changes while one app plays on the old one and another starts on the new one | Both on the system track, unless the tap [loses one](#a-tap-can-lose-an-app). RYM has it back once the other one is quiet |
| The device in use for both changes to 16 kHz, as a Bluetooth headset can | The tone keeps its pitch on both tracks |
| An app that stalls for 40 ms, until the tap loses it, at least six times | The microphone, on the same virtual device, hears all of it. The system track has it again within 1.6 s each time, and reports the loss |
| A dictation during the meeting | Its text is pasted once. No gap in the meeting |
| Text field and clipboard, apart from that dictation | Untouched |
| Pause, Stop, Quit, `kill -9` | macOS shows neither source as in use: about 1 s after Quit and at once after `kill -9` |

By hand:

| Check | Result |
| --- | --- |
| System audio denied in the prompt | RYM records only the microphone, and says so |
| Microphone denied in the prompt | No meeting. Settings says what to allow |
| Both allowed in the prompts | Both recorded, without reopening RYM |
| `kill -9` while macOS asks for the system audio | Nothing of RYM is left |
| Core Audio killed during a meeting | RYM says what is lost. The system audio came back after 1.4 s, the microphone after 1.9 s |

`tests/meeting.rs` checks the order and the times of the events on fake inputs, also with drops, late sound and a slow reader.

What is saved, in the same virtual machine:

| Check | Result |
| --- | --- |
| 200 `kill -9` of a process that records and transcribes, each at a random moment: 131 during the recording, 56 during the transcription, 13 before a meeting was there (`tests/archive.rs`, which does 25, with test tones and a stand-in for the speech model) | Every meeting finished. No sound and no text is lost or there twice |
| `kill -9` of RYM.app during a meeting and during its transcription, with Whisper (`scripts/desktop-test.sh saved-meetings`) | RYM offers to finish or to discard. Both do |
| A meeting is deleted (the same script) | No audio, no text and no search index of it is left in the files of RYM |
| An hour of the AMI meetings, read from files (`examples/archive.rs`, Whisper Base), and `kill -9` 12 times during the transcription | All 60 min of both tracks transcribed, 1841 segments, none twice, no part missing. The text from before each kill is unchanged. At most 554 MB of memory, also with nearly the whole hour still to do |
| A small disk that fills up (`scripts/desktop-test.sh full-disk`) | A warning, then a stop. What was heard until then is saved and transcribed |

Reading it, in the same virtual machine, with 13 meetings: an hour of 1800 lines, two tracks of audio and four speakers, eight more hours of 1800 lines without audio, a short one, and one each that was cut off, failed or cannot be read. `scripts/desktop-test.sh review` repeats it in RYM.app and drives it with the keyboard. The times include the test's own look at the window:

| Check | Result |
| --- | --- |
| The hour opens, with all lines | 0.2 to 0.3 s |
| A search in all meetings, with 14,400 matches | 0.2 to 0.3 s |
| The next match, the next line or the last line | 0.07 s at most |
| A new name for a speaker, in all lines | 0.2 s at most |
| Playback from 40:00, with a different tone on each track every 10 min, recorded by a second RYM | Both tones of that time at the same level, nothing else, and no click where two parts of the sound meet |
| Memory while it plays | 502 MB for RYM with the speech model, and 489 MB for the second RYM, which has no such meeting open. The page has 260 to 300 MB |
| Text that looks like HTML, a link and Markdown | The window shows it as it is. The Markdown file has it escaped. A parser finds only text in it (`tests/review.rs`) |
| Deleted while it is open and plays | The window says so. No file has its words. The history of the dictations is the same as before |

Not tested:

- VoiceOver itself. The test reads the names and roles that VoiceOver gets.
- A real microphone, headset or loudspeakers, and a real call.
- macOS older than 26, although Apple has the tap since 14.2.
- Sleep. macOS keeps the Mac from going to sleep by itself while a source records, but not when you close the lid.
- A meeting of an hour or more with real devices. The hour above came from files.

## Test by hand

With a call or a video that plays speech, and RYM built with your [signing identity](../README.md#build):

1. Choose Start Meeting. Check that both levels move when you and the others speak, and that macOS shows its indicator.
2. Choose Pause. Check that the indicator goes away after a few seconds. Choose Resume.
3. Connect a wired or USB headset, then a Bluetooth headset. Check that the window names each one, and that the level of the system audio still moves.
4. Disconnect the headset. Check that the window names the built-in microphone.
5. Close the lid for a minute, with no display connected, and open it. Check that both levels move again.
6. Choose Stop. Check that the indicator goes away.

Results: not done.
