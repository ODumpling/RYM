#!/bin/bash
# Live text against a transcription of the complete clip: wrong words, times and memory. Unattended.
# The clips have pauses, repeated phrases, silence and more than 30 s of speech. macOS speaks them.
#
#   scripts/live.sh                   the small model base.en, if it is there, or the default model
#   scripts/live.sh <model file>
set -euo pipefail
cd "$(dirname "$0")/.."

cargo build --release --quiet --example live
models="$HOME/Library/Application Support/rym/models"
model=${1:-$models/ggml-base.en.bin}
[ -e "$model" ] || model=$models/ggml-large-v3-turbo-q5_0.bin
clips=$(mktemp -d)
trap 'rm -r "$clips"' EXIT

# Name, voice, words. "[[slnc 900]]" is a pause of 900 ms.
speak() {
    tr '\n' ' ' <<<"$3" >"$clips/spoken"
    sed 's/\[\[[^]]*\]\]//g' "$clips/spoken" >"$clips/$1.txt"
    say -v "$2" -o "$clips/$1.wav" --data-format=LEI16@16000 -f "$clips/spoken"
}
speak pauses Samantha "Please book the small room for Tuesday. [[slnc 2500]] Then ask Maria whether she can bring
the projector. [[slnc 1200]] I would like to start at noon, [[slnc 1800]] but if that is too
early, we can move it to the afternoon. [[slnc 4000]] Also, remind the team to send their
notes before the meeting. [[slnc 900]] Thank you very much for your help."
speak repeats Daniel "No, no, no, that is not what I meant. I said the red box, not the blue box. The red box. The
red box goes on the shelf, and the blue box goes on the floor. Check the list. Check the
list. Then check the list again. It was very, very, very cold, and we waited and waited and
waited. The answer is yes. Yes, the answer is yes. We had had enough, and I know that that
is true."
speak long Samantha "Good morning everyone, and thank you for joining. Today I want to talk about the garden
behind the library. Last spring, the city asked us to look after it, and at first nobody
knew what to do. The soil was dry, the fence was broken, and most of the old trees had died.
We started with the paths. Two volunteers cleared the leaves and laid new stones, while the
others repaired the fence. In May we planted beans, tomatoes and sunflowers. The children
from the school next door came every Friday to water them. By the end of June the first
flowers opened, and people began to stop and look. Some of them stayed for a while and asked
if they could help. That was the moment when the project changed. It was no longer our
garden, it was a garden for the whole street. In August we held a small party with music and
soup, and more than a hundred people came. Now the winter is close, and we have to decide
what happens next. I suggest that we build a simple shed for the tools, repair the water
pump, and write a plan for the spring. We also need somebody who keeps the calendar, because
last year three groups arrived on the same afternoon. If you have an idea, please tell me
after the meeting or write it on the board near the door. Before I finish, I would like to
thank the library for the coffee, and Peter for the photographs on the wall. Are there any
questions?"
speak nopause Karen "so the thing about the new office is that it has a kitchen and a balcony and a big table
where everybody can sit and eat together and when the weather is good we open the doors and
carry the chairs outside and somebody always brings a cake or some fruit and then we talk
about the week and about the plans for the weekend and nobody looks at a screen for an hour
which is the best part because after lunch the work goes much faster and people help each
other more than they did in the old building where every team had a separate floor and we
only met in the elevator or at the front door when it was raining and the taxi was late"
speak silent Samantha "[[slnc 12000]] Can you hear me now? [[slnc 25000]] I think the connection was lost for a
moment."
speak short Daniel "Send the report to Anna."

uptime
for pace in 0 0.5; do # Without live text, then with a reading every 0.5 s at most.
    /usr/bin/time -l target/release/examples/live "$model" $pace tests/fixtures/meeting.wav "$clips"/*.wav 2>&1 |
        grep -E '^[a-z]+, |^  (batch|live)|peak memory|Error'
done
