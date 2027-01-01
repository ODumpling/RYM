# Who speaks when

RYM can find out which parts of a recording are from the same person, without the internet. It never knows a name: that comes from the user. This page has the comparison behind the choice of the model, how good the result is, and what it cannot do. The code is in `src/speakers`.

All numbers are from macOS 26.6 in a virtual machine with 6 cores on an M3 Pro, 2026-12-31. Other work ran on the same Mac, so the times are not those of the hardware.

## What we tested with

- Eight conversations of synthetic voices with exact times, from the scripts in `tests/fixtures/conversations`: interruptions, two people at once, silence, one speaker for a long time, voices that are nearly the same, and a call on loudspeakers that the microphone hears too.
- Two meetings of real people from the [AMI Meeting Corpus](https://groups.inf.ed.ac.uk/ami/corpus/), [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/), with four people each and much overlap: ES2004a, 17 min, and IS1009b, 34 min. They are not in this repository. The times of the words are from [AMI-diarization-setup](https://github.com/BUTSpeechFIT/AMI-diarization-setup). The model was trained on other meetings of this corpus, so meetings of other kinds can be harder.

Synthetic voices have no noise, no laughter and no distance to the microphone, which makes them easier than people. But two of them can also be more alike than two people are, and then every model here took them for one.

An error is time in which a speaker is missed, invented or confused with another one, as a part of all speech. A turn is wrong if most of it has the label of somebody else, or none.

## The choice

| | [Nemotron 3 Diarization](https://huggingface.co/nvidia/Nemotron-3-Diarization) in RYM | The same with NVIDIA's NeMo-Speech.cpp | [speakrs](https://crates.io/crates/speakrs) with pyannote community-1 | sherpa-onnx with pyannote 3.0 and CAM++ |
| --- | --- | --- | --- | --- |
| ES2004a, far microphone | **27.7%**, 14 of 113 turns wrong | 29.5%, 26 | **25.4%**, 24 | – |
| ES2004a, headsets | 20.8%, **6** | 21.4%, 9 | **18.6%**, 11 | – |
| IS1009b, far microphone | **10.0%**, **1** of 142 | 11.4%, 4 | – | – |
| Interruptions | **7.7%**, **1** of 17 | 23.1%, 2 | 31.9%, 5 | 33.2%, 5 |
| Five voices | **20.0%**, 4 of 16 | 26.8%, 4 | 37.7%, 8 | 28.6%, 7 |
| Two voices of one family | 53.9%, 5 of 10 | 56.6%, 5 | 54.3%, 5 | 57.9%, 5 |
| One minute of sound takes | 0.6 to 2 s | about 1 s | 3 to 5 s | 24 s with one thread |
| Peak memory | 193 MB | 178 MB | 361 to 464 MB | 212 MB |
| Download | 107 MB, one file | the same | 33 MB, ten files | 34 MB, two files |
| Added to the app | nothing but our code | a helper process | 3 MB | 35 MB |
| License of the model | OpenMDW 1.1 | OpenMDW 1.1 | CC BY 4.0 | MIT for pyannote, not checked for CAM++ |

- We set the thresholds of our version with ES2004a and the synthetic voices. IS1009b was not used for that, so its numbers are the honest ones. The others ran with their own settings.
- The dashes were not measured, because these two are slower.
- Nemotron hears a recording from start to end with the same memory for any length. The other two compare all voices at the end.
- The Core ML versions of these models are folders of many files, and RYM downloads single ones with a checksum. We did not measure them.

### Why without NVIDIA's runtime

NeMo-Speech.cpp has ggml 1.1, and [RYM cannot have two versions of ggml in one process](language-model.md#why-a-process-of-its-own). ONNX Runtime would add 29 MB. The network is small enough to run with Accelerate, which every Mac has. That needs no second process, and works in the process of whisper.cpp.

We checked our code against NVIDIA's official Python code, which has the weights in full precision. In the two meetings both make the same number of errors, give or take a few: 27.7% and 28.9% in ES2004a, 10.0% and 10.1% in IS1009b. The mean difference of a probability is 0.008 and 0.002. NeMo-Speech.cpp differs more, 0.04 to 0.1 in two of the synthetic conversations. We do not know why.

### License

The model is under [OpenMDW 1.1](https://openmdw.ai/license/1-1/), and may be used for any purpose, also commercial. Who gives it or a part of it to others has to include the license and its notices. RYM does not: each user downloads it from NVIDIA's page. NVIDIA itself made the file for that page, so there is no conversion by anybody else. The license makes no claim on what the model finds. It ends for whoever sues over patents or copyrights in the model.

## How it works

- **Both tracks at once.** The network hears the sum of the microphone and the sound of this Mac. So an echo of the loudspeakers is the same voice at the same time, not one more person. The microphone alone, heard by any of the four, had twice as much invented speech as real speech.
- **Here or there.** Then the power of the tracks says where a voice comes from. So the user and somebody in the call are two people even if the network takes them for one, and a part of the microphone's transcript that is only an echo is marked as one. In the call, all 15 segments got the right speaker, and all 7 echoes were found. That also worked with a user 24 dB softer.
- **A guess is marked as one.** Each label has a certainty. In IS1009b with the far microphone, 107 of 143 segments with mostly one speaker got a sure label, and 106 of those were right. 28 of the 32 unsure ones were right too, and 4 got no label. Of the 205 segments with mostly somebody else at the same time, 20 count as sure.
- **The user wins.** Names, merged speakers and corrected segments are kept apart from the analysis. A new analysis gets the same numbers for the same people, by the time that they share, so the edits still fit.

## In a meeting

RYM finds the speakers of a [saved meeting](meetings.md) when its transcript is complete, before it would delete the audio. It puts both tracks on the clock of the meeting, with silence in the gaps.

- **No model, no labels.** RYM never downloads the model by itself. A meeting from before the download can get its speakers later, if its audio is still there.
- **A failure costs only the labels.** The transcript is done, the window with the meetings shows the reason, and the audio stays for another try, also if it is not to be kept. Once that works, RYM deletes it. If RYM ends during the search, Finish Transcript goes on with it.
- **A dictation comes first.** The search waits while there is a take. The network hears 27 s of sound at once, which cannot be stopped, so the search has a lower priority too.
- **Two notes in the database of the meeting**, `speakers` and `speaker-edits`. The first has what RYM found, and a new search replaces it. The second has what you corrected, and only you change it. Both go with the meeting. Neither the names nor the text are in the log.
- **Unclear text makes no speaker.** Whisper [invents words for noise](meetings.md#the-transcript). Somebody who would only have such text is not in the list, and any speaker of such text is a guess.

`speakers::labels` gives a transcript with its people and labels, and `speakers::edit` corrects it. In the app, `desktop/src/speakers.ts` has both, `SpeakerEditor.tsx` the parts to show them, and [the window with the meetings](meetings.md#reading-a-meeting) uses them.

### How many labels are right

Whole meetings as the app saves them, with the segments of Whisper Base. A segment has one speaker if nobody else talks for more than half as long in it.

| | One speaker: right | Wrong | No label | Several speakers: marked as a guess |
| --- | --- | --- | --- | --- |
| IS1009b of AMI, far microphone, 34 min | 421 of 427 | 4 | 2 | 52 of 53 |
| A call, synthetic | 15 of 15 | 0 | 0 | 0 of 1 |
| Interruptions, synthetic | 13 of 13 | 0 | 0 | 5 of 5 |
| Five voices, synthetic | 17 of 21 | 4 | 0 | – |

- In IS1009b, all four people were found, and all 361 sure labels of one speaker were right. Where nobody talks, Whisper made 50 segments: 47 got no speaker, and 3 a guess.
- In the call, all 10 segments that were only an echo were marked as one.
- Of the five synthetic voices, two became one person. One of the four wrong labels counts as sure.

## Limits

- **Eight speakers.** The network has no place for a ninth, who gets the label of another one. It can also be less with many people: ten synthetic voices with a sentence each became five, and eight people from parts of the two meetings, one after the other, became five as well. NVIDIA's own programs found six and seven of them.
- **Voices that are alike.** Two people in the same call who sound nearly the same become one, and the label counts as sure. Karen and Samantha of `say` did in an hour of five voices, while the other three kept their labels to the end.
- **Who starts late.** The memory for a voice comes from its clearest seconds, so a person who only says "yes" may be nobody.
- **Not live.** Labels come about 30 s late, and the numbers of the speakers at the end.

## An hour

58 min of five voices took 113 s and 193 MB, with the model in it. The memory grows only by some bytes for each turn.

## Offline

Nothing in the analysis uses the network. With the network denied by the macOS sandbox, the call gave the same file, byte by byte.

## Try it

```sh
cargo run --release --example speakers build tests/fixtures/conversations/call.txt /tmp/call
cargo run --release --example speakers find model.gguf /tmp/call/call.microphone.wav /tmp/call/call.system.wav /tmp/call/result.json
cargo run --release --example speakers labels /tmp/call/call.rttm /tmp/call/result.json
cargo test --release --test speakers -- --ignored
```

The test needs the model in `~/.cache/rym-test-models` or at the path in `RYM_SPEAKER_MODEL`.
