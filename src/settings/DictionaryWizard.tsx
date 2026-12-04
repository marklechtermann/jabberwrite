import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import {
  type DictionaryEntry,
  type Variant,
  cleanTake,
  containsTerm,
  entryTerm,
  groupTakes,
  mergeEntry,
  splitByTerm,
  variantKey,
} from "./dictionary";

const TARGET_TAKES = 5;
const MIN_TAKES = 3;
const STEPS = ["Term", "Record", "Variants", "Test"];

type Step = 1 | 2 | 3 | 4;
type RecState = "idle" | "recording" | "processing";
type Take = { id: number; text: string };
type TestResult = { id: number; raw: string; text: string; hit: boolean };

/**
 * Raw recordings for the wizard: no dictionary, no history. Never leaves the microphone open
 * when the dialog goes away.
 */
function useRawRecorder(onText: (text: string | null) => void, onError: (message: string) => void) {
  const [state, setState] = useState<RecState>("idle");
  const active = useRef(false);
  const handlers = useRef({ onText, onError });
  handlers.current = { onText, onError };

  useEffect(
    () => () => {
      if (active.current) {
        active.current = false;
        invoke("record_stop").catch(() => {});
      }
    },
    [],
  );

  const toggle = () => {
    if (state === "processing") return;
    if (!active.current) {
      active.current = true;
      setState("recording");
      invoke("record_start", { raw: true });
      return;
    }
    active.current = false;
    setState("processing");
    invoke<string | null>("record_stop")
      .then((text) => handlers.current.onText(text))
      .catch((e) => handlers.current.onError(String(e)))
      .finally(() => setState("idle"));
  };

  return { state, toggle };
}

function RecordToggle({ state, onToggle, label }: { state: RecState; onToggle: () => void; label: string }) {
  return (
    <button
      autoFocus
      className={`record ${state === "recording" ? "active" : ""}`}
      disabled={state === "processing"}
      onClick={onToggle}
    >
      {state === "recording" ? "Stop" : state === "processing" ? "Recognizing…" : label}
    </button>
  );
}

/**
 * Guided dialog: type a term, speak it several times, pick which recognized variants become
 * spoken forms, try the draft, save. Nothing is saved before the last step.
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
  const [step, setStep] = useState<Step>(initialTerm ? 2 : 1);
  const [term, setTerm] = useState(initialTerm);
  const [takes, setTakes] = useState<Take[]>([]);
  const [variants, setVariants] = useState<Variant[]>([]);
  const [hotword, setHotword] = useState(false);
  const [tests, setTests] = useState<TestResult[]>([]);
  const [extra, setExtra] = useState<string[]>([]);
  const [notice, setNotice] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const nextId = useRef(0);

  const trimmedTerm = term.trim().replace(/\s+/g, " ");
  const spoken = [...variants.filter((v) => v.checked).map((v) => v.text.trim()), ...extra].filter(Boolean);
  const draft = mergeEntry(dictionary, trimmedTerm, spoken);
  const termExists = dictionary.some((e) => entryTerm(e) === trimmedTerm);
  const nothingNew = variants.length > 0 && variants.every((v) => v.status.kind === "correct" || v.status.kind === "saved");
  const allCorrect = variants.length > 0 && variants.every((v) => v.status.kind === "correct");

  const recorder = useRawRecorder(
    (raw) => {
      setError(null);
      const text = raw ? cleanTake(raw) : "";
      if (!text) {
        setNotice("Nothing recognized, please try again.");
        return;
      }
      setNotice(null);
      const id = nextId.current++;
      if (step === 2) {
        setTakes((t) => [...t, { id, text }]);
        return;
      }
      invoke<string>("apply_dictionary", { text: raw, terms: draft })
        .then((applied) => setTests((t) => [{ id, raw: raw!, text: applied, hit: containsTerm(applied, trimmedTerm) }, ...t]))
        .catch((e) => setError(String(e)));
    },
    (message) => {
      setNotice(null);
      setError(message);
    },
  );

  // The global hotkey would start a dictation into this window.
  useEffect(() => {
    invoke("set_hotkey_paused", { paused: true });
    return () => {
      invoke("set_hotkey_paused", { paused: false });
    };
  }, []);

  const cancel = useRef(onClose);
  cancel.current = onClose;
  const toggleRef = useRef(recorder.toggle);
  toggleRef.current = recorder.toggle;
  useEffect(() => {
    const down = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        cancel.current();
        return;
      }
      // Space on a focused button or field keeps its normal meaning.
      const target = e.target as HTMLElement;
      if (e.code === "Space" && !e.repeat && (step === 2 || step === 4) && !target.closest("button, input, textarea")) {
        e.preventDefault();
        toggleRef.current();
      }
    };
    window.addEventListener("keydown", down);
    return () => window.removeEventListener("keydown", down);
  }, [step]);

  const go = (to: Step) => {
    setNotice(null);
    setError(null);
    if (to === 3) {
      setVariants(groupTakes(takes.map((t) => t.text), trimmedTerm, dictionary));
      setHotword(false);
    }
    if (to === 4) setTests([]);
    setStep(to);
  };

  const save = () => {
    setError(null);
    onSave(draft).then((result) => (result === true ? onClose() : setError(result)));
  };

  const updateVariant = (key: string, change: Partial<Variant>) =>
    setVariants((vs) => vs.map((v) => (v.key === key ? { ...v, ...change } : v)));

  const addExtra = (form: string) => {
    const text = cleanTake(form.trim());
    if (!text || variantKey(text) === variantKey(trimmedTerm)) return;
    if (spoken.some((s) => variantKey(s) === variantKey(text))) return;
    setExtra((e) => [...e, text]);
  };

  const busy = recorder.state !== "idle";
  const hits = tests.filter((t) => t.hit).length;

  return (
    <div className="modal-backdrop">
      <div className="modal" role="dialog" aria-modal="true" aria-labelledby="wizard-title">
        <h2 id="wizard-title">Dictionary wizard</h2>
        <ol className="steps">
          {STEPS.map((label, i) => (
            <li key={label} className={i + 1 === step ? "active" : i + 1 < step ? "done" : ""}>
              {label}
            </li>
          ))}
        </ol>

        {step === 1 && (
          <>
            <p className="muted">Type the term the way it should appear in the text, for example "nginx" or "Supabase".</p>
            <input
              autoFocus
              className="dictionary-input wide"
              value={term}
              placeholder="Term"
              onChange={(e) => setTerm(e.target.value)}
              onKeyDown={(e) => e.key === "Enter" && trimmedTerm && go(2)}
            />
          </>
        )}

        {step === 2 && (
          <>
            <p className="muted">
              Say <strong>{trimmedTerm}</strong> on its own, about {TARGET_TAKES} times, one recording each. Click the
              button or press Space to start and stop. Delete takes where you coughed or misspoke.
            </p>
            <div className="row">
              <RecordToggle state={recorder.state} onToggle={recorder.toggle} label="Record take" />
              <span className="muted">
                {takes.length} / {TARGET_TAKES}
              </span>
            </div>
            {takes.length > 0 && (
              <ul className="dictionary">
                {takes.map((take, i) => (
                  <li key={take.id}>
                    <span>
                      <span className="muted">{i + 1}.</span> {take.text}
                    </span>
                    <button aria-label={`Delete take ${i + 1}`} onClick={() => setTakes((t) => t.filter((x) => x.id !== take.id))}>
                      ✕
                    </button>
                  </li>
                ))}
              </ul>
            )}
          </>
        )}

        {step === 3 && nothingNew && (
          <>
            {allCorrect ? (
              <p>Already recognized correctly, no entry needed.</p>
            ) : (
              <p>Every variant is already handled by the dictionary.</p>
            )}
            {allCorrect && !termExists && (
              <>
                <label className="check">
                  <input type="checkbox" checked={hotword} onChange={(e) => setHotword(e.target.checked)} />
                  Add "{trimmedTerm}" as a hotword anyway
                </label>
                <p className="muted">
                  While the dictionary has hotwords, recognition takes about three times as long. Hotwords take effect
                  after saving; try them in a normal dictation.
                </p>
              </>
            )}
          </>
        )}

        {step === 3 && !nothingNew && (
          <>
            <p className="muted">
              This is what Jabberwrite wrote. Checked variants become spoken forms of <strong>{trimmedTerm}</strong>:
              each is replaced by the term wherever it appears, in any case and with or without spaces and hyphens.
              Uncheck ordinary words, or they will be replaced in every dictation.
            </p>
            <ul className="dictionary variants">
              {variants.map((v) => {
                const editable = v.status.kind === "new";
                return (
                  <li key={v.key}>
                    <label className="check">
                      <input
                        type="checkbox"
                        checked={v.checked}
                        disabled={!editable}
                        onChange={(e) => updateVariant(v.key, { checked: e.target.checked })}
                      />
                      {editable ? (
                        <input
                          className="dictionary-input"
                          value={v.text}
                          aria-label="Spoken form"
                          onChange={(e) => updateVariant(v.key, { text: e.target.value })}
                        />
                      ) : (
                        <span>{v.text}</span>
                      )}
                    </label>
                    <span className="muted variant-note">
                      ×{v.count}
                      {v.status.kind === "correct" && " · already correct"}
                      {v.status.kind === "saved" && " · already saved"}
                      {v.status.kind === "conflict" && ` · belongs to ${v.status.owner}`}
                    </span>
                  </li>
                );
              })}
            </ul>
          </>
        )}

        {step === 4 && (
          <>
            <p className="muted">
              Try it: say <strong>{trimmedTerm}</strong>, alone or in a sentence. Nothing is saved yet.
            </p>
            <div className="row">
              <RecordToggle state={recorder.state} onToggle={recorder.toggle} label="Record test" />
              {tests.length > 0 && (
                <span className="muted">
                  {hits} / {tests.length} correct
                </span>
              )}
            </div>
            <p className="muted">Spoken forms to save: {spoken.join(", ") || "none"}</p>
            {tests.length > 0 && (
              <ul className="dictionary tests">
                {tests.map((t) => (
                  <TestRow key={t.id} result={t} term={trimmedTerm} onAdd={addExtra} />
                ))}
              </ul>
            )}
          </>
        )}

        {notice && <p className="muted">{notice}</p>}
        {error && <p className="error">{error}</p>}

        <div className="row modal-actions">
          <button onClick={onClose}>Cancel</button>
          <span className="spacer" />
          {step > 1 && (
            <button disabled={busy} onClick={() => go((step - 1) as Step)}>
              Back
            </button>
          )}
          {step === 1 && (
            <button disabled={!trimmedTerm} onClick={() => go(2)}>
              Next
            </button>
          )}
          {step === 2 && (
            <button disabled={busy || takes.length < MIN_TAKES} onClick={() => go(3)}>
              Next
            </button>
          )}
          {step === 3 && nothingNew && (
            <button disabled={!hotword} onClick={save}>
              Save
            </button>
          )}
          {step === 3 && !nothingNew && (
            <button disabled={spoken.length === 0} onClick={() => go(4)}>
              Next
            </button>
          )}
          {step === 4 && (
            <button disabled={busy || spoken.length === 0} onClick={save}>
              Save
            </button>
          )}
        </div>
      </div>
    </div>
  );
}

function TestRow({ result, term, onAdd }: { result: TestResult; term: string; onAdd: (form: string) => void }) {
  const [form, setForm] = useState(cleanTake(result.raw));
  const [added, setAdded] = useState(false);
  return (
    <li className="test-row">
      <div>
        {result.hit ? "✓ " : "✗ "}
        {splitByTerm(result.text, term).map((part, i) =>
          part.hit ? (
            <mark key={i}>{part.text}</mark>
          ) : (
            <span key={i}>{part.text}</span>
          ),
        )}
      </div>
      {!result.hit && (
        <div className="row">
          <input
            className="dictionary-input"
            value={form}
            aria-label="New spoken form"
            onChange={(e) => setForm(e.target.value)}
          />
          <button
            disabled={added || !form.trim()}
            onClick={() => {
              onAdd(form);
              setAdded(true);
            }}
          >
            {added ? "Added" : "Add as spoken form"}
          </button>
        </div>
      )}
    </li>
  );
}
