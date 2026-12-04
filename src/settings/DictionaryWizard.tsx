import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import {
  type DictionaryEntry,
  type Variant,
  addForms,
  cleanTake,
  entrySoundsLike,
  entryTerm,
  formatForms,
  groupTakes,
  parseForms,
  splitByTerm,
  upsertEntry,
  variantKey,
} from "./dictionary";

const TARGET_TAKES = 5;
/** Pause between two takes, so the result of the last one can be read. */
const TAKE_GAP_MS = 700;
const STEPS = ["Word", "Speak", "Review"];

type Step = "word" | "speak" | "review";
type Take = { kind: "text"; text: string } | { kind: "empty" } | { kind: "no_speech" } | { kind: "cancelled" };
type Listening = "starting" | "waiting" | "speaking" | "recognizing";
type TakeProgress = { state: Exclude<Listening, "starting">; level: number };
type TestResult = { id: number; raw: string; text: string; hit: boolean };

/**
 * Hands-free takes (ADR 0014): the backend listens, ends the take when the speaker pauses and
 * returns the raw text. Never leaves the microphone open when the dialog goes away.
 */
function useTakes() {
  const [listening, setListening] = useState<Listening | null>(null);
  const [level, setLevel] = useState(0);
  const running = useRef(false);

  useEffect(() => {
    const unlisten = listen<TakeProgress>("take", (e) => {
      if (!running.current) return;
      setListening(e.payload.state);
      setLevel(e.payload.level);
    });
    return () => {
      unlisten.then((f) => f());
      if (running.current) invoke("record_take_cancel");
    };
  }, []);

  const take = async (): Promise<Take> => {
    running.current = true;
    setListening("starting");
    setLevel(0);
    try {
      return await invoke<Take>("record_take");
    } finally {
      running.current = false;
      setListening(null);
    }
  };
  const cancel = () => {
    if (running.current) invoke("record_take_cancel");
  };
  return { listening, level, take, cancel };
}

function ListeningIndicator({ listening, level, idle }: { listening: Listening | null; level: number; idle: string }) {
  const label =
    listening === null
      ? idle
      : listening === "recognizing"
        ? "Recognizing…"
        : listening === "speaking"
          ? "Listening…"
          : "Speak now";
  // Speech is roughly 0.02–0.3 RMS; the square root spreads it over the bar.
  const width = listening === "waiting" || listening === "speaking" ? Math.min(100, Math.sqrt(level / 0.25) * 100) : 0;
  return (
    <div className={`listening ${listening ?? "idle"}`}>
      <span className="listening-dot" aria-hidden="true" />
      <span className="listening-label">{label}</span>
      <span className="level" aria-hidden="true">
        <span style={{ width: `${width}%` }} />
      </span>
    </div>
  );
}

/**
 * Learn a word: type how it is written, say it five times (each take ends by itself when you
 * pause), then review and edit what was recognized before saving. `initialTerm` trains an
 * existing entry.
 */
export function DictionaryWizard({
  dictionary,
  initialTerm,
  onSave,
  onClose,
}: {
  dictionary: DictionaryEntry[];
  initialTerm: string;
  onSave: (terms: DictionaryEntry[]) => Promise<true | string>;
  onClose: () => void;
}) {
  const [step, setStep] = useState<Step>(initialTerm ? "speak" : "word");
  const [term, setTerm] = useState(initialTerm);
  const [takes, setTakes] = useState<{ id: number; text: string }[]>([]);
  const [paused, setPaused] = useState(false);
  const [busy, setBusy] = useState(false);
  const [variants, setVariants] = useState<Variant[]>([]);
  const [formsText, setFormsText] = useState<string | null>(null);
  const [tests, setTests] = useState<TestResult[]>([]);
  const [notice, setNotice] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const nextId = useRef(0);
  const alive = useRef(true);
  const recorder = useTakes();

  // The entry this wizard trains: the one it was opened for, or the one with the typed term.
  const [original, setOriginal] = useState<string | null>(initialTerm || null);
  const name = term.trim().replace(/\s+/g, " ");
  const exists = dictionary.some((e) => entryTerm(e) === name);
  const existingForms = original ? entrySoundsLike(dictionary.find((e) => entryTerm(e) === original)!) : [];
  const forms = parseForms(formsText ?? "");
  const draft = upsertEntry(dictionary, original, name, forms);

  useEffect(() => {
    alive.current = true;
    return () => {
      alive.current = false;
    };
  }, []);

  // The global hotkey would start a dictation into this window.
  useEffect(() => {
    invoke("set_hotkey_paused", { paused: true });
    return () => {
      invoke("set_hotkey_paused", { paused: false });
    };
  }, []);

  const close = useRef(onClose);
  close.current = onClose;
  useEffect(() => {
    const down = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        close.current();
      }
    };
    window.addEventListener("keydown", down);
    return () => window.removeEventListener("keydown", down);
  }, []);

  const toReview = (all: string[]) => {
    const grouped = groupTakes(all, name, dictionary, original);
    const found = grouped.filter((v) => v.status.kind === "new").map((v) => v.text);
    // Keep what was already there (existing entry or an earlier round) and add what is new.
    setFormsText((text) => formatForms(addForms(text === null ? existingForms : parseForms(text), found)));
    setVariants(grouped);
    setTests([]);
    setNotice(null);
    setStep("review");
  };

  // The hands-free loop: start the next take until there are enough.
  useEffect(() => {
    if (step !== "speak" || paused || busy) return;
    if (takes.length >= TARGET_TAKES) {
      const timer = setTimeout(() => toReview(takes.map((t) => t.text)), TAKE_GAP_MS);
      return () => clearTimeout(timer);
    }
    const timer = setTimeout(
      () => {
        setBusy(true);
        recorder
          .take()
          .then((result) => {
            if (!alive.current) return;
            setError(null);
            if (result.kind === "text" && cleanTake(result.text)) {
              setNotice(null);
              setTakes((t) => [...t, { id: nextId.current++, text: cleanTake(result.text) }]);
            } else if (result.kind === "text" || result.kind === "empty") {
              setNotice("Nothing recognized. Say it again.");
            } else if (result.kind === "no_speech") {
              setPaused(true);
              setNotice("Didn't hear anything. Click Continue when you are ready.");
            }
          })
          .catch((e) => {
            if (!alive.current) return;
            setPaused(true);
            setError(String(e));
          })
          .finally(() => alive.current && setBusy(false));
      },
      takes.length === 0 ? 300 : TAKE_GAP_MS,
    );
    return () => clearTimeout(timer);
  }, [step, paused, busy, takes.length]);

  const startSpeaking = () => {
    if (!name) return;
    if (step === "word") setOriginal(exists ? name : null);
    setTakes([]);
    setPaused(false);
    setNotice(null);
    setError(null);
    setStep("speak");
  };

  const pause = () => {
    setPaused(true);
    recorder.cancel();
  };

  const tryIt = () => {
    if (typeof draft === "string") return;
    setBusy(true);
    setError(null);
    recorder
      .take()
      .then(async (result) => {
        if (!alive.current) return;
        if (result.kind === "no_speech") return setNotice("Didn't hear anything.");
        if (result.kind !== "text") return setNotice(result.kind === "empty" ? "Nothing recognized." : null);
        setNotice(null);
        const text = await invoke<string>("apply_dictionary", { text: result.text, terms: draft });
        const id = nextId.current++;
        setTests((t) => [{ id, raw: result.text, text, hit: text.includes(name) }, ...t]);
      })
      .catch((e) => alive.current && setError(String(e)))
      .finally(() => alive.current && setBusy(false));
  };

  const save = () => {
    if (typeof draft === "string") return setError(draft);
    setError(null);
    onSave(draft).then((result) => (result === true ? onClose() : setError(result)));
  };

  const toggleForm = (text: string) => {
    const included = forms.some((f) => variantKey(f) === variantKey(text));
    setFormsText(
      formatForms(included ? forms.filter((f) => variantKey(f) !== variantKey(text)) : addForms(forms, [text])),
    );
  };

  const stepIndex = STEPS.indexOf(step === "word" ? "Word" : step === "speak" ? "Speak" : "Review");

  return (
    <div className="modal-backdrop">
      <div className="modal" role="dialog" aria-modal="true" aria-labelledby="wizard-title">
        <h2 id="wizard-title">Learn a word</h2>
        <ol className="steps">
          {STEPS.map((label, i) => (
            <li key={label} className={i === stepIndex ? "active" : i < stepIndex ? "done" : ""}>
              {label}
            </li>
          ))}
        </ol>

        {step === "word" && (
          <>
            <label htmlFor="wizard-term">How should it be written?</label>
            <p className="muted">Exactly as it should appear in the text, for example "dSPACE" or "nginx".</p>
            <input
              id="wizard-term"
              autoFocus
              className="dictionary-input wide"
              value={term}
              placeholder="Correct spelling"
              onChange={(e) => setTerm(e.target.value)}
              onKeyDown={(e) => e.key === "Enter" && startSpeaking()}
            />
            {exists && (
              <p className="muted">Already in the dictionary; new forms are added to the existing entry.</p>
            )}
          </>
        )}

        {step === "speak" && (
          <>
            <p>
              Say <strong className="term">{name}</strong> — just the word, then pause. Jabberwrite listens by itself;
              no need to click.
            </p>
            <div className="take-progress">
              <span className="take-count">
                {Math.min(takes.length + (takes.length < TARGET_TAKES ? 1 : 0), TARGET_TAKES)} / {TARGET_TAKES}
              </span>
              <ol className="take-dots" aria-hidden="true">
                {Array.from({ length: TARGET_TAKES }, (_, i) => (
                  <li key={i} className={i < takes.length ? "done" : i === takes.length ? "active" : ""} />
                ))}
              </ol>
            </div>
            <ListeningIndicator
              listening={recorder.listening}
              level={recorder.level}
              idle={paused ? "Paused" : takes.length >= TARGET_TAKES ? "Done" : "Get ready…"}
            />
            {takes.length > 0 && (
              <ul className="dictionary takes">
                {takes.map((take, i) => (
                  <li key={take.id}>
                    <span>
                      <span className="muted">{i + 1}.</span> {take.text}
                    </span>
                    <button
                      aria-label={`Delete take ${i + 1}`}
                      title="Delete this take (cough, slip); it is recorded again"
                      onClick={() => setTakes((t) => t.filter((x) => x.id !== take.id))}
                    >
                      ✕
                    </button>
                  </li>
                ))}
              </ul>
            )}
          </>
        )}

        {step === "review" && (
          <>
            <label htmlFor="wizard-review-term">Correct spelling</label>
            <input
              id="wizard-review-term"
              className="dictionary-input wide"
              value={term}
              onChange={(e) => setTerm(e.target.value)}
            />
            <label htmlFor="wizard-forms">Recognized as</label>
            <textarea
              id="wizard-forms"
              className="dictionary-input wide"
              rows={2}
              value={formsText ?? ""}
              placeholder="Separate with commas"
              onChange={(e) => setFormsText(e.target.value)}
            />
            <p className="muted">
              Separate with commas. Each form is replaced by <strong>{name}</strong> wherever it appears, in any case and
              with or without spaces or hyphens, so leave out ordinary words.
            </p>
            {variants.length > 0 && (
              <>
                <p className="muted">What Jabberwrite heard (click to add or remove):</p>
                <div className="chips">
                  {variants.map((v) => {
                    const included = forms.some((f) => variantKey(f) === variantKey(v.text));
                    const locked = v.status.kind === "correct" || v.status.kind === "conflict";
                    return (
                      <button
                        key={v.text}
                        className={`chip ${included ? "included" : ""}`}
                        disabled={locked}
                        onClick={() => toggleForm(v.text)}
                        title={
                          v.status.kind === "short"
                            ? "Very short words are usually ordinary words, so this one was left out"
                            : undefined
                        }
                      >
                        {included ? "✓ " : locked ? "" : "+ "}
                        {v.text} <span className="muted">×{v.count}</span>
                        {v.status.kind === "correct" && <span className="muted"> · already correct</span>}
                        {v.status.kind === "conflict" && <span className="muted"> · belongs to {v.status.owner}</span>}
                      </button>
                    );
                  })}
                </div>
              </>
            )}
            {forms.length === 0 && (
              <p className="muted">
                {variants.length > 0 && variants.every((v) => v.status.kind === "correct")
                  ? "Already recognized correctly. "
                  : ""}
                Without a "recognized as" form, "{name}" is saved as a hotword: recognition prefers it, but takes about
                three times as long while the dictionary has hotwords.
              </p>
            )}
            {forms.length > 0 && (
              <>
                <div className="row try-row">
                  <button disabled={busy || typeof draft === "string"} onClick={tryIt}>
                    Try it
                  </button>
                  {busy ? (
                    <ListeningIndicator listening={recorder.listening} level={recorder.level} idle="" />
                  ) : (
                    <span className="muted">Say the word, alone or in a sentence. Nothing is saved yet.</span>
                  )}
                </div>
                {tests.length > 0 && (
                  <ul className="dictionary tests">
                    {tests.map((t) => (
                      <TestRow
                        key={t.id}
                        result={t}
                        term={name}
                        added={forms.some((f) => variantKey(f) === variantKey(cleanTake(t.raw)))}
                        onAdd={() => setFormsText(formatForms(addForms(forms, [cleanTake(t.raw)])))}
                      />
                    ))}
                  </ul>
                )}
              </>
            )}
          </>
        )}

        {notice && <p className="muted">{notice}</p>}
        {error && <p className="error">{error}</p>}
        {step === "review" && typeof draft === "string" && name && <p className="error">{draft}</p>}

        <div className="row modal-actions">
          <button onClick={onClose}>Cancel</button>
          <span className="spacer" />
          {step === "word" && (
            <button className="primary" disabled={!name} onClick={startSpeaking}>
              Start
            </button>
          )}
          {step === "speak" &&
            (paused ? (
              <button className="primary" onClick={() => setPaused(false)}>
                Continue
              </button>
            ) : (
              <button disabled={takes.length >= TARGET_TAKES} onClick={pause}>
                Pause
              </button>
            ))}
          {step === "speak" && (
            <button
              disabled={takes.length === 0}
              onClick={() => {
                pause();
                toReview(takes.map((t) => t.text));
              }}
            >
              Review now
            </button>
          )}
          {step === "review" && (
            <>
              <button disabled={busy} onClick={startSpeaking}>
                Record again
              </button>
              <button className="primary" disabled={busy || !name || typeof draft === "string"} onClick={save}>
                Save
              </button>
            </>
          )}
        </div>
      </div>
    </div>
  );
}

function TestRow({
  result,
  term,
  added,
  onAdd,
}: {
  result: TestResult;
  term: string;
  added: boolean;
  onAdd: () => void;
}) {
  return (
    <li className="test-row">
      <span>
        {result.hit ? "✓ " : "✗ "}
        {splitByTerm(result.text, term).map((part, i) =>
          part.hit ? <mark key={i}>{part.text}</mark> : <span key={i}>{part.text}</span>,
        )}
      </span>
      {!result.hit && (
        <button disabled={added} onClick={onAdd}>
          {added ? "Added" : `Add "${cleanTake(result.raw)}"`}
        </button>
      )}
    </li>
  );
}
