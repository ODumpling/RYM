import { Field } from "./Field";
import { clock } from "./sound";
import type { Edit, Person, Segment } from "./speakers";
import { computer, isMac } from "./system";

type Change = (edit: Edit) => void;

const places = { here: "On your microphone", there: `In the sound of ${computer}` };

/** The people in a meeting: gives them names, and says who is the same person. */
export function People({ people, change }: { people: Person[]; change: Change }) {
  return (
    <ul role="list" className="people" aria-label="Speakers">
      {people.map((person) => (
        <li key={person.id}>
          <div className="person">
            <Field
              key={person.name}
              label={`Name of ${person.title}`}
              placeholder={person.title}
              value={person.name ?? ""}
              save={(name) => change({ action: "rename", speaker: person.id, name })}
            />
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

/** Who says a segment, and a way to correct that. */
export function SpeakerPicker(props: {
  segment: Segment;
  people: Person[];
  change: Change;
  tabIndex: number;
}) {
  const { segment, people, change, tabIndex } = props;
  const { id, speaker, echo, byUser, start, place } = segment;
  // Without speakers, it is at least known where it was heard. Like `who` in src/review/text.rs.
  const nobody = people.length > 0 ? "Unknown" : place === "here" ? "Microphone" : isMac ? "This Mac" : "This computer";
  return (
    <select
      aria-label={`Speaker at ${clock(start)}`}
      tabIndex={tabIndex}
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
          {echo ? "Echo" : nobody}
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
    speaker === null && !echo && people.length > 0 && "RYM does not know who said this.",
    echo && "Your microphone heard the loudspeakers.",
    also.length > 0 && !byUser && `${new Intl.ListFormat("en").format(also)} can be heard too.`,
    byUser && "You chose the speaker.",
  ].filter((doubt) => doubt !== false);
  return doubts.length > 0 && <p className="doubts">{doubts.join(" ")}</p>;
}
