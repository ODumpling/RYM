# Meetings

`src/meeting.rs` records two tracks: the default microphone, and what all apps play. They are never mixed. [What it does for a user](../README.md#meetings).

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

## Decisions

- **Pause and Mute Me close the input.** RYM does not record and then throw away. macOS turns its indicator off, and there is nothing from that time to leak.
- **The microphone follows the default input**, as the user would expect after connecting a headset. A dictation instead ends with the input it began with.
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

Not tested:

- A real microphone, headset or loudspeakers, and a real call.
- macOS older than 26, although Apple has the tap since 14.2.
- Sleep. macOS keeps the Mac from going to sleep by itself while a source records, but not when you close the lid.
- A meeting of an hour or more.

## Test by hand

With a call or a video that plays speech, and RYM built with your [signing identity](../README.md#build):

1. Choose Start Meeting. Check that both levels move when you and the others speak, and that macOS shows its indicator.
2. Choose Pause. Check that the indicator goes away after a few seconds. Choose Resume.
3. Connect a wired or USB headset, then a Bluetooth headset. Check that the window names each one, and that the level of the system audio still moves.
4. Disconnect the headset. Check that the window names the built-in microphone.
5. Close the lid for a minute, with no display connected, and open it. Check that both levels move again.
6. Choose Stop. Check that the indicator goes away.

Results: not done.
