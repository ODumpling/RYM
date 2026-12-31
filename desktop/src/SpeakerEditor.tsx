import { useState } from "react";
import { clock } from "./sound";
import { type Edit, editSpeakers, type Person, type Segment, useSpeakers } from "./speakers";

type Change = (edit: Edit) => void;

const places = { here: "On your microphone", there: "In the sound of this Mac" };

/** Everything to correct the speakers of a meeting, with its transcript. */
export function SpeakerEditor({ meeting }: { meeting: number }) {
  const { speakers, problem } = useSpeakers(meeting);
  const [refusal, setRefusal] = useState<string>();
  const change: Change = (edit) =>
    void editSpeakers(meeting, edit).then(() => setRefusal(undefined), setRefusal);
  return (
    <div className="speakers">
      <div role="status">{(refusal ?? problem) && <p>{refusal ?? problem}</p>}</div>
      {speakers && (
        <>
          {speakers.people.length === 0 && <p>RYM heard nobody clearly.</p>}
          <People people={speakers.people} change={change} />
          <ol className="entries" aria-label="Transcript" tabIndex={0}>
            {speakers.segments.map((segment) => (
              <li key={segment.id} className="said">
                <time>{clock(segment.start)}</time>
                <SpeakerPicker {...{ segment, change }} people={speakers.people} />
                <div>
                  <p>{segment.text}</p>
                  <Doubts segment={segment} people={speakers.people} />
                </div>
              </li>
            ))}
          </ol>
        </>
      )}
    </div>
  );
}

/** The people in a meeting: gives them names, and says who is the same person. */
export function People({ people, change }: { people: Person[]; change: Change }) {
  return (
    <ul className="people" aria-label="Speakers">
      {people.map((person) => (
        <li key={person.id}>
          <div className="person">
            <Name key={person.name} {...{ person, change }} />
            {people.length > 1 && (
              <select
                aria-label={`${person.title} is the same person as`}
                value=""
                onChange={({ target }) =>
                  change({ action: "merge", speaker: person.id, into: Number(target.value) })
                }
              >
                <option value="" disabled>
                  Same person as…
                </option>
                {people
                  .filter(({ id }) => id !== person.id)
                  .map(({ id, title }) => (
                    <option key={id} value={id}>
                      {title}
                    </option>
                  ))}
              </select>
            )}
          </div>
          <p>{person.place ? places[person.place] : "Added by you"}</p>
          {person.merged.map(([id, title]) => (
            <p key={id}>
              {`Also ${title} `}
              <button onClick={() => change({ action: "separate", speaker: id })}>
                Separate<span className="spoken">{` ${title}`}</span>
              </button>
            </p>
          ))}
        </li>
      ))}
    </ul>
  );
}

function Name({ person, change }: { person: Person; change: Change }) {
  const { id, title, name } = person;
  const [draft, setDraft] = useState(name ?? "");
  const save = () => {
    if (draft.trim() !== (name ?? "")) change({ action: "rename", speaker: id, name: draft });
  };
  return (
    <input
      type="text"
      aria-label={`Name of ${title}`}
      placeholder={title}
      value={draft}
      onChange={({ target }) => setDraft(target.value)}
      onBlur={save}
      onKeyDown={(event) => event.key === "Enter" && !event.nativeEvent.isComposing && save()}
    />
  );
}

/** Who says a segment, and a way to correct that. */
export function SpeakerPicker(props: { segment: Segment; people: Person[]; change: Change }) {
  const { segment, people, change } = props;
  const { id, speaker, echo, byUser, start } = segment;
  return (
    <select
      aria-label={`Speaker at ${clock(start)}`}
      value={speaker ?? "nobody"}
      onChange={({ target: { value } }) =>
        change(
          value === "release"
            ? { action: "release", segment: id }
            : { action: "assign", segment: id, speaker: value === "new" ? null : Number(value) },
        )
      }
    >
      {speaker === null && (
        <option value="nobody" disabled>
          {echo ? "Echo" : "Unknown"}
        </option>
      )}
      {people.map(({ id, title }) => (
        <option key={id} value={id}>
          {title}
        </option>
      ))}
      <option value="new">Somebody Else</option>
      {byUser && <option value="release">Undo My Correction</option>}
    </select>
  );
}

/** Why the speaker or the text of a segment can be wrong. */
export function Doubts({ segment, people }: { segment: Segment; people: Person[] }) {
  const { speaker, sure, others, echo, byUser, unclear } = segment;
  const also = people.filter(({ id }) => others.includes(id)).map(({ title }) => title);
  const doubts = [
    unclear && "Nobody was clearly heard, so this text can be wrong.",
    speaker !== null && !sure && "The speaker is a guess.",
    speaker === null && !echo && "RYM does not know who said this.",
    echo && "Your microphone heard the loudspeakers.",
    also.length > 0 && !byUser && `${new Intl.ListFormat("en").format(also)} can be heard too.`,
    byUser && "You chose the speaker.",
  ].filter((doubt) => doubt !== false);
  return doubts.length > 0 && <p className="doubts">{doubts.join(" ")}</p>;
}
