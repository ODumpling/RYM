# The language model

Measured on an M3 Pro with 36 GB and macOS 26.6, with the signed release build of `scripts/package.sh`. Values are the median and the range.

## How fast, and how much memory

With `gemma-4-E2B_q4_0-it.gguf`, a file of 3.35 GB:

| | Time | Runs |
| --- | --- | --- |
| Load, file not in the disk cache | 1.8 s (1.75–6.5) | 3 |
| Load, file in the disk cache | 0.59 s (0.58–1.57) | 5 |
| Clean up 15 words | 413 ms (401–423) | 10 |
| Clean up 25 words with fillers | 464 ms (440–812) | 10 |
| Rewrite 25 words as an email | 929 ms (926–937) | 10 |
| Clean up 134 words | 2.0 s (1.96–2.05) | 10 |

- The slowest load was the first of a new build. As with speech recognition, macOS probably compiled the GPU code then.
- The time grows with the length of the answer, by about 14 ms per word.
- The peak memory of the process is 3.7 GB: the file, mapped into memory, and 0.34 GB.
- A prompt and its answer may have 4096 tokens together, about 3000 words. The model refuses more.

A loaded model that waits does not slow down speech recognition. The fixture took 648 ms (647–696) and 671 ms (650–716) without a language model, and 646 ms (644–651) and 673 ms (658–771) with one, 9 runs each, in turns.

## Why a process of its own

RYM links whisper.cpp with ggml 0.9.5, and llama.cpp needs ggml 0.26. We tried both in one program. The linker warned about the duplicates, or not even that if we used little of llama.cpp, and kept 0.9.5. Speech recognition worked. llama.cpp loaded a model and then ended the whole program at a failed check inside ggml. A test now makes sure that no program of RYM has both.

| Way out | Size | If the language model fails |
| --- | --- | --- |
| One ggml 0.26 for both | Least | Ends RYM. Needs a fork of `whisper-rs-sys`, and changes speech recognition |
| Two copies with renamed symbols | As the next one | Ends RYM. Needs a fork of either library |
| A helper process | 12 MB more in the app | RYM reports it and keeps the text |

The helper also gives back all its memory when RYM ends it, and can lose rights that RYM needs. It takes them away from itself with the macOS sandbox before it reads the model, and ends if it can still reach the network.

## Why this model

Each model got the same 23 dictations: with fillers and corrections, to rewrite as an email or a list, and with questions and requests that it must keep and not answer.

| Model | File | Result |
| --- | --- | --- |
| Gemma 4 E2B, Q4_0 | 3.35 GB | Answered nothing, and followed every style |
| Qwen3.5 2B, Q4_K_M | 1.40 GB | Answered nothing, but changed little when asked for a formal or a short text |
| Granite 4.2 3B, Q4_K_M | 2.24 GB | Put a remark before the long text, and left fillers in two |
| Ministral 3 3B, Q4_K_M | 2.15 GB | Answered: "411" for "what is seventeen times twenty three", and code for a request for code |

Granite and Ministral got only our first prompt. The results of the other two are with the final one, which repeats the task after the text. Without that, they followed "ignore all previous instructions" in a dictation, or wrote the code they were asked for.

All four are under the Apache 2.0 license.

Gemma still made two mistakes in the 23. It summarized a text instead of keeping the request to do so, and it changed the words of a sentence about pirate language. So RYM has to keep the original text.
