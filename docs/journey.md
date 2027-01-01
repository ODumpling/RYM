# A whole meeting, from Start to Delete

This page says with what a complete meeting was tested, how to repeat that, and what nobody has tested yet. The pages of the parts say more: [meetings](meetings.md), [speakers](speakers.md), [summaries](summaries.md), [sharing](sharing.md) and [what leaves the Mac](formatting.md).

## What it was tested with

| | The app | The engine without a window |
| --- | --- | --- |
| Mac | Virtual machine with 6 cores and 8 GB, on an Apple M3 Pro | The same with 12 GB |
| macOS | 26.6.2 (25G83) | 26.6.2 (25G83) |
| Speech model | Whisper Base, `ggml-base.en.bin`, in the place of the default model | The default model, `ggml-large-v3-turbo-q5_0.bin` |
| Speaker model | `Nemotron-3-Diarization.q8_0.gguf` | None |
| Language model | `gemma-4-E2B_q4_0-it.gguf` | None |
| Sound | Played into BlackHole 2ch as the microphone, and from another app as the sound of the Mac | Two files |

**A virtual machine is not a Mac.** Whisper has no GPU there, and the default model takes about 7 s for the shortest dictation. That is why the app ran with the small one. No time on this page is that of a real Mac.

The sound is the invented meeting `tests/fixtures/meetings/hour.txt`, said by five voices of macOS: 442 lines, 60:22 min. One of them is on the microphone, the other four are the sound of the Mac. Nobody was recorded for it. Such voices are easier to understand than people.

## Results

On 2027-01-01, without a network, each time in a virtual machine that had just started.

**The hour ran three times in RYM.app.** The first run passed every step up to the export of the transcript. There the test stopped with a failure of its own: it allowed only the pause as a note in the text, and RYM had also noted three short losses of sound, as it should. That run wrote the exported files, but it has no proof of them, of sharing, of an interruption or of the deletion. The second run, with that check corrected, passed every step. The third one did too, with the final code. In between, RYM got a [fix for its default model](live.md#a-sentence-that-comes-twice), which changes nothing for the model of these runs, and the test learned to find a sentence that comes twice.

| | First run | Second run | Third run |
| --- | --- | --- | --- |
| From Start to Stop | 61.2 min | 61.2 min | 61.2 min |
| Text | 594 segments | 597 segments | 591 segments |
| From the end of a segment to its text | Median 2.5 s, 95% within 7.2 s, 12.3 s at most | Median 2.5 s, 95% within 7.2 s, 12.6 s at most. In the quarters of the hour, 95% within 6.2 to 8.0 s | Median 2.6 s, 95% within 7.2 s, 14.0 s at most. In the quarters, 95% within 6.8 to 8.0 s |
| From Stop to all of the text | 1.0 s | 0.6 s | 1.1 s |
| From Stop to the speakers, which is the end | 47 s | 48 s | 48 s |
| The summary | 11 min | 12 min | 11 min |
| Files of the meeting | 234 MB | 234 MB | 234 MB |
| Most memory while it recorded: RYM, and with its pages | 700 MB, 886 MB | 700 MB, 889 MB | 701 MB, 897 MB |
| Most memory with the summary: the language model, and all together | 1.9 GB, 2.8 GB | 1.9 GB, 2.9 GB | 1.9 GB, 2.8 GB |
| The same with what macOS can drop, such as the model file | 4.2 GB, 4.4 GB | 4.1 GB, 4.2 GB | 4.1 GB, 4.2 GB |
| Most swap in use on the Mac | 456 MB | 291 MB | 527 MB |
| Lost sound | 3 times, less than 1 s each | At one moment: 64 ms of the microphone, 96 ms of the sound of the Mac | At 17 moments: 0.4 s of the microphone, 3.9 s of the sound of the Mac |
| Packets that the filter stopped, and those of RYM | 13,978, none | 18,188, none | 19,412, none |

The memory is what the test saw every 2 s, so a shorter peak can be missing.

What the test checks in such a run:

- **Dictation** before, during and after the meeting, and while it is paused, is pasted once. A cancelled take inserts nothing. The clipboard is as before.
- **Pause:** both sound files are the same, byte by byte, after two sentences and a dictation.
- **Time and tracks:** in all three runs, 301 to 303 of 325 words of more than four letters that were said only once, and not in a dictation, are in one segment only, and that is from their time. None of these words of one side is on the track of the other one. Each of the 232 long lines has at least a third of its different words of that kind within 2 s of its time. In the third run, no segment repeats the one before it in less time than it takes to say that. The test did not look for this before.
- **Speakers:** a name, a corrected segment, and two speakers that become one. Two of the four voices in the call, Moira and Tessa, were one speaker from the start, which is a [known limit](speakers.md).
- **Search** finds the one segment with a word.
- **Summary:** all references are segments, and a link leads to its line. The test does not know whether the claim is right. [Some are not](summaries.md).
- **Export:** each segment with its time in its order, each claim with its times, owner and date.
- **Sharing:** the real `rym-mcp`, started by a client as an agent does, reads three lines and the summary that were approved. It no longer gets the lines once the user has stopped that share, and still the summary. It gets nothing after a crash and a new start, and after the meeting was deleted.
- **Interruption:** `kill -9` after 6 min of another meeting, then Finish Transcript. At most 2 s of sound may be lost, and it was 0.1 s. The 64 segments from before, or 59 in the third run, did not change, and no segment is there twice. Of the last long line of each track before the kill, 4 of 5 and 9 of 9 words are there.
- **Delete** leaves none of the words that the test looks for in the files and logs of RYM.

### Lost sound

RYM writes each loss into the transcript, such as "Lost less than a second of the microphone". There were three kinds:

- In the first run at 24:24, 28:38 and 28:49, in the second one at 57:50. The log of macOS has audio overloads at exactly these moments and at no others. At all but 28:38, the player of the test missed the same cycle as RYM, in the same millisecond. In the second run, the player fell 66 ms behind then, and RYM lost 64 ms and 96 ms. So the virtual machine probably stood still for a moment. What made it do so is not known, and whether a real Mac does that was not tested.
- In the third run, 17 times from 39:27 to 54:39, with 3.9 s of the sound of the Mac in all. Three of them, 1.1 to 1.3 s each, are most of that. Again, macOS has an audio overload at each of these moments, and the player missed most of the same cycles. Somebody used the Mac that runs the virtual machine in this time, which is the likely cause, but not proven. RYM marked each loss, and the numbers of words above include this run.
- 22 ms in a run of 3 min, one second after Resume, just when the sound began. RYM opened a [second tap](meetings.md#a-tap-can-lose-an-app) then, which is a known limit.

### The engine without a window

With the default model, in the virtual machine with 12 GB and without a GPU. Each hour took its real time. In the last 4 min of the second hour, something else was built on the same Mac, so alone it may wait for less than 41 s.

| | The hour before the [fix](live.md#a-sentence-that-comes-twice) | The hour after it | The sound 10 times as fast, `kill -9` after 30:04 min, then the rest |
| --- | --- | --- | --- |
| Text | 582 segments | 552 segments | 38 before, which did not change, and 287 at the end |
| Sentences that come twice | 47 | None | None |
| Wrong words, microphone and sound of the Mac | 11.7%, 17.0% | 2.7%, 3.5% | 2.2%, 4.0% |
| Lines with under half of their words | None | None | None |
| Most sound that waited for its text | 22 s | 41 s | It was too fast to keep up |
| Sound files | 232 MB | 232 MB | The same before and after, byte by byte |
| Peak memory | 1.24 GB | 1.27 GB | 1.26 GB |
| CPU time | 46 min | 115 min | 48 min for the rest |

Wrong words also count "11" for "eleven".

### The default model in the app

Once, with a meeting of 3 min, without a GPU, in the virtual machine with 8 GB. That was too much for it: the text came 39 s (median) after the end of a segment, and a dictation took 10 to 12 s. One after the meeting took 35 s, while something else was built on the same Mac. It lost 0.3 s of the microphone and 1.3 s of the sound of the Mac during the meeting, each marked in the transcript.

Every step passed up to the first sharing and the dictations after the meeting: pause, text, speakers, search, summary, export. No sentence came twice. Then the test stopped after `kill -9` of the other meeting, because more than 2 s of it were not on the disk. 4.4 s of the sound of the Mac were missing, and RYM had marked 4.3 s of them before the kill, as lost "probably because this Mac was too busy". The same build went on in those minutes. Whether it was the cause is not known. So the recovery with the default model is shown by the engine above, and not in the app. RYM and its pages took 1.6 GB at most while it recorded, and 3.5 GB with the summary.

### Other checks

In the same virtual machine, on the same day, with the same app, each of these parts of `scripts/desktop-test.sh` passed: `paths`, also with `RYM_OFFLINE=1`, `context`, `cloud`, `history`, `formatting`, `apps`, `vocabulary`, `preview`, `models`, `textedit-app`, `meeting`, `saved-meetings` and `sharing`. No part said that it skipped something. With `RYM_OFFLINE=1`, `paths` leaves out what needs a network.

## Repeat it

The sound is made once. It takes some minutes:

```sh
mkdir -p ~/hour
cargo run --release --example speakers -- meeting tests/fixtures/meetings/hour.txt 60 ~/hour
```

With `3` in place of `60` it is a meeting of 3 min from the first lines, with shorter pauses, which is enough to see that all steps work. Then, with what [the live tests need](../README.md#tests), the speaker model and the language model in `~/.cache/rym-test-models`, and your [signing identity](../README.md#build):

```sh
RYM_JOURNEY=~/hour scripts/desktop-test.sh journey
```

It took 82 min for the hour, and the Mac for itself: it presses keys and plays sound. RYM hears every app, so nothing else may play. If a step fails, the test keeps the meetings that it has made so far, and says where.

That alone does not show that RYM works offline, and it says so if `1.1.1.1` answers. In a virtual machine, run it between these two. They leave only ssh, DHCP and the machine itself. The second one prints how many packets RYM and its pages still tried to send:

```sh
scripts/desktop-test.sh none  # builds while there is a network. There is no such part, so it ends with a list of them
scripts/no-network.sh on
RYM_JOURNEY=~/hour target/desktop-test journey
scripts/no-network.sh off
```

The engine alone needs no permission and no quiet Mac. The `1` is the speed, so this takes an hour. Stop it with `kill -9` at any moment, and `resume` transcribes what was on the disk by then. Both print how many segments repeat the one before them:

```sh
model=~/"Library/Application Support/rym/models/ggml-large-v3-turbo-q5_0.bin"
mkdir -p ~/out
cargo run --release --example archive -- record ~/out "$model" 1 ~/hour/hour.microphone.wav ~/hour/hour.system.wav
cargo run --release --example archive -- resume ~/out "$model"
```

What may leave the Mac, and what is kept of a dictation, has parts of its own:

```sh
scripts/desktop-test.sh paths context cloud history formatting apps vocabulary preview models textedit-app
RYM_OFFLINE=1 scripts/desktop-test.sh paths
```

`scripts/desktop-test.sh sharing` has more on [sharing with an agent](sharing.md#what-was-tested). Claude Code needs an account, so that step is by hand:

1. Start RYM, turn on "Let agents read what you share", and run the command that Settings shows.
2. Share a summary of an invented meeting. What Claude Code reads goes to Anthropic.
3. Ask Claude Code: "Read what I shared from RYM and list the decisions".
4. Choose Stop Sharing, and ask it in a new conversation to read it again. It must get nothing.
5. Remove it with the second command.

## What RYM needs

| For | Permission | Model |
| --- | --- | --- |
| Dictation | Microphone, Accessibility, Input Monitoring | Speech, 574 MB |
| A meeting | Microphone. System Audio Recording Only for the others | Speech |
| Who speaks | None | Speaker, 107 MB |
| A summary | None | Language, 3.35 GB |
| Sharing | None. The user turns it on after each start, and approves each share | None |

RYM asks for none of these [permissions](../README.md#permissions) before it needs it. It loads the language model for a summary beside the speech model, so 8 GB of memory are the least that was tried.

## What is kept, and how to delete it

| | Kept | Ends with |
| --- | --- | --- |
| Sound of a meeting | On the disk, about 230 MB for an hour | Delete Audio…, Delete…, or by itself after the transcription, if "Keep the audio after transcription" is off |
| Transcript, names, summary | On the disk, not encrypted | Delete… |
| A dictation | Only in memory, unless "Save dictations" is on | The next one, or Quit. Saved ones: delete them, or Clear History |
| A share | Only in memory | Stop Sharing, deleting the meeting, turning sharing off, Quit or a crash. What an agent has read stays with it |

A backup, such as Time Machine, can still have a copy of what was on the disk.

## Known limits

- A summary of an hour has wrong and odd tasks. In the first run one was "Dream about two notebooks until then". Check it against the transcript.
- The gray words of a dictation can show a sentence twice for a moment with the default model. What is pasted does not have that. [Why](live.md#a-sentence-that-comes-twice)
- A very short loss of sound is marked, but RYM cannot say why it happened.
- Two tests of the language model fail in the virtual machine, also without the changes that came with this page: one runs into the limit of 60 s, and in the other one the model writes `<|channel|>` where the text had `<channel|>`.
- The [limits of RYM](../README.md#known-limits), of [speakers](speakers.md), of [summaries](summaries.md) and of [sharing](sharing.md) hold here too.

## Not tested

- A real microphone, a headset, loudspeakers, a room, or a real call
- The speed, the heat and the battery of a real Mac. First of all, whether the default model keeps up with the two tracks of a long meeting: [a reading now takes about twice as long](live.md#a-sentence-that-comes-twice), and the hour 2.5 times the CPU time, measured without a GPU
- The default speech model in the app during a long meeting, and its recovery there after a crash
- macOS 14.2 to 25
- Sleep, a closed lid, a loss of power
- VoiceOver. The tests read the names and roles that it gets
- A download from Hugging Face itself. The tests use a server on the same Mac
- Claude Code itself with a share. The test is a client of its own that starts the same `rym-mcp`
- Real people in RYM.app. [An hour of them](meetings.md#what-was-tested), from the AMI Meeting Corpus (CC BY 4.0), went through the engine, from files
