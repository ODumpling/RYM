# Why the vocabulary does not prompt Whisper

Whisper takes a text before the sound and prefers its words. A prompt such as "Glossary: Siobhan, Tauri." could make it spell the names of the vocabulary right. It does, but it also writes text for sounds that are not speech, so RYM does not use it. The vocabulary corrects the text afterwards instead, which cannot add words that nobody said.

Measured on an M3 Pro with macOS 26 and the default model, 2026-12-31. The speech is from five voices of `say`: 50 clips of sentences with 85 names and terms in them, and 25 clips of plain sentences. The other clips are 11 system sounds and 18 made of noise and hum, all of which pass the speech check of RYM. No recording of a person was used.

| Prompt | Names and terms right | Plain sentences exact | Text for a sound that is not speech |
| --- | --- | --- | --- |
| none | 46 of 85 | 21 of 25 | 21 of 29 |
| 1 term | 49 | 21 | 28 |
| 17 terms, each of them spoken | 63 | 21 | 28 |
| 55 terms, 17 of them spoken | 52 | 21 | 27 |

- The invented text was mostly a phrase such as "The End", and twice the word "Glossary" from the prompt itself.
- The gain shrinks as the vocabulary grows. Whisper also reads only the last 224 tokens of a prompt.
- A list without "Glossary:" and a final period gave 61 of 85, and lost the period at the end of many plain sentences.
- With 17 terms, the median clip took 668 ms instead of 660 ms. No other RYM ran then, but the Mac was not idle.
- That RYM without a prompt already writes "Thank you." for some of these sounds is a separate problem.
