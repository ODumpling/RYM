# The model library

RYM offers a short list of models, in Settings under Models, Model library. The list is `CATALOG` in [`files.rs`](../desktop/src-tauri/src/library/files.rs), with the publisher's size and SHA-256 at one commit. The first model of each type is the one that RYM recommends. RYM transcribes only English, also with a model that knows more languages.

| Model | Type | File | Speed | Accuracy | License |
| --- | --- | --- | --- | --- | --- |
| Whisper large-v3-turbo (default) | Speech | 574 MB | 3 | 4 | MIT |
| Whisper large-v3 | Speech | 1.08 GB | 2 | 5 | MIT |
| Whisper small | Speech | 488 MB | 4 | 3 | MIT |
| Whisper small.en | Speech, English only | 488 MB | 4 | 3 | MIT |
| Whisper base | Speech | 148 MB | 5 | 2 | MIT |
| Whisper base.en | Speech, English only | 148 MB | 5 | 2 | MIT |
| Gemma 4 E2B | Language | 3.35 GB | 3 | 5 | Apache 2.0 |
| Qwen3.5 2B | Language | 1.40 GB | 4 | 3 | Apache 2.0 |
| Granite 4.2 3B | Language | 2.24 GB | 3 | 3 | Apache 2.0 |
| Nemotron 3 Diarization | Speakers | 107 MB | | | [OpenMDW 1.1](speakers.md) |

## What the ratings mean

Speed and accuracy go from 1 to 5. They are our estimates and compare only models of the same type.

**Speech.** The accuracy follows the order that [OpenAI publishes](https://github.com/openai/whisper#available-models-and-languages): a larger model makes fewer mistakes, and turbo is a little behind large-v3. The speed follows this measurement of the 4.8 s fixture. It ran in a macOS 26.6 VM without a GPU, so the times show only the order. [On an M3 Pro](../README.md#get-a-model), the three that we measured take 68 to 668 ms.

| Model | Median | Runs | Fixture text exact |
| --- | --- | --- | --- |
| base.en | 2.2 s | 3 | 0/3 |
| base | 2.3 s | 3 | 0/3 |
| small | 5.7 s | 3 | 3/3 |
| small.en | 7.8 s | 3 | 0/3 |
| large-v3-turbo | 10.5 s | 3 | 3/3 |
| large-v3 | 12.2 s | 1 | 1/1 |

**Language.** The accuracy sums up [what each one did with 23 dictations](language-model.md#why-this-model). The speed is a guess from the size of the file, because a smaller one has less to read for each word. We measured only Gemma's. Ministral 3 3B is not in the library, because it answered the dictations.

Every file in the library was loaded and used by RYM's code before it got in.

## To add a model

Add an `Entry` to `CATALOG`, with the values from `https://huggingface.co/api/models/<page>/tree/main` and a URL with the commit. Try it in RYM first, and add it to the tables here.
