import { useEffect, useRef, useState } from "react";
import { createRoot } from "react-dom/client";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import "./settings.css";
import {
  type DictionaryEntry,
  addCorrection,
  entrySoundsLike,
  entryTerm,
  formatForms,
  parseForms,
  upsertEntry,
} from "./dictionary";
import { DictionaryWizard } from "./DictionaryWizard";

type AppInfo = {
  version: string;
  repo_url: string;
  config_path: string;
  log_dir: string;
  history_path: string;
  clear_history_on_exit: boolean;
  copy_to_clipboard: boolean;
  sound_cues: boolean;
  show_preview: boolean;
  dictionary: DictionaryEntry[];
  dictionary_hotwords: boolean;
  config_error: string | null;
  status: string;
  shortcut: string;
  platform: string;
  update: UpdateStatus;
};

type HistoryEntry = { time: string; text: string };

/** Text the user has selected inside `element`, without line breaks. */
function selectedIn(element: HTMLElement | null): string {
  const selection = window.getSelection();
  if (!element || !selection?.anchorNode || !selection.focusNode) return "";
  const inside = element.contains(selection.anchorNode) && element.contains(selection.focusNode);
  return inside ? selection.toString().replace(/\s+/g, " ").trim() : "";
}

function HistoryItem({
  entry,
  dictionary,
  onSave,
}: {
  entry: HistoryEntry;
  dictionary: DictionaryEntry[];
  onSave: (terms: DictionaryEntry[]) => Promise<true | string>;
}) {
  const [copied, setCopied] = useState(false);
  // The wrong words being corrected; null while the form is closed.
  const [wrong, setWrong] = useState<string | null>(null);
  const text = useRef<HTMLDivElement>(null);
  const copy = () =>
    invoke("copy_text", { text: entry.text }).then(() => {
      setCopied(true);
      setTimeout(() => setCopied(false), 1500);
    });
  return (
    <li className="history-item">
      <div className="history-head">
        <span className="muted">{new Date(entry.time).toLocaleString()}</span>
        <span className="row-actions">
          <button
            // Keep the selection, which a click on a button would clear.
            onMouseDown={(e) => e.preventDefault()}
            onClick={() => setWrong(wrong === null ? selectedIn(text.current) : null)}
            title="Select the wrong words in the text first, then add them to the dictionary"
          >
            Fix a word…
          </button>
          <button onClick={copy}>{copied ? "Copied" : "Copy"}</button>
        </span>
      </div>
      <div className="history-text" ref={text}>
        {entry.text}
      </div>
      {wrong !== null && (
        <CorrectionForm initial={wrong} dictionary={dictionary} onSave={onSave} onDone={() => setWrong(null)} />
      )}
    </li>
  );
}

/** Adds words that were recognized wrong to the dictionary, with their correct spelling. */
function CorrectionForm({
  initial,
  dictionary,
  onSave,
  onDone,
}: {
  initial: string;
  dictionary: DictionaryEntry[];
  onSave: (terms: DictionaryEntry[]) => Promise<true | string>;
  onDone: () => void;
}) {
  const [form, setForm] = useState(initial);
  const [term, setTerm] = useState("");
  const [error, setError] = useState<string | null>(null);
  const ready = form.trim() !== "" && term.trim() !== "";
  const submit = () => {
    if (!ready) return;
    const updated = addCorrection(dictionary, form, term);
    if (typeof updated === "string") return setError(updated);
    onSave(updated).then((result) => (result === true ? onDone() : setError(result)));
  };
  const onKey = (e: React.KeyboardEvent) => {
    if (e.key === "Enter") submit();
    if (e.key === "Escape") onDone();
  };
  return (
    <div className="entry-editor editing">
      <div className="entry-fields">
        <input
          className="dictionary-input"
          value={form}
          autoFocus={initial === ""}
          placeholder="Recognized as"
          aria-label="Recognized as"
          onChange={(e) => setForm(e.target.value)}
          onKeyDown={onKey}
        />
        <input
          className="dictionary-input"
          value={term}
          autoFocus={initial !== ""}
          placeholder="Correct spelling"
          aria-label="Correct spelling"
          onChange={(e) => setTerm(e.target.value)}
          onKeyDown={onKey}
        />
        <span className="row-actions">
          <button className="primary" onClick={submit} disabled={!ready}>
            Add to dictionary
          </button>
          <button onClick={onDone}>Cancel</button>
        </span>
      </div>
      {error && <p className="error">{error}</p>}
    </div>
  );
}

type UpdateStatus =
  | { kind: "idle" | "checking" | "up_to_date" | "installing" }
  | { kind: "available"; version: string }
  | { kind: "error"; message: string };

type Permissions = {
  microphone: boolean;
  input_monitoring: boolean;
  accessibility: boolean;
};

const MOD_ORDER = ["Ctrl", "Shift", "Alt", "Super"];
const MOD_KEYS: Record<string, string> = { Control: "Ctrl", Shift: "Shift", Alt: "Alt", Meta: "Super" };

/** Map a KeyboardEvent.code to the key name used in config.json. */
function keyName(code: string): string | null {
  if (/^Key[A-Z]$/.test(code)) return code.slice(3);
  if (/^Digit[0-9]$/.test(code)) return code.slice(5);
  if (/^F([1-9]|1[0-9]|2[0-4])$/.test(code)) return code;
  if (["Space", "Enter", "Tab", "Escape", "Backspace"].includes(code)) return code;
  return null;
}

function formatShortcut(keys: Set<string>, mac: boolean): string {
  const mods = MOD_ORDER.filter((m) => keys.has(m)).map((m) => (m === "Super" && mac ? "Cmd" : m));
  const rest = [...keys].filter((k) => !MOD_ORDER.includes(k));
  return [...mods, ...rest].join("+");
}

function ShortcutField({ value, mac, onSave }: { value: string; mac: boolean; onSave: (s: string) => void }) {
  const [recording, setRecording] = useState(false);
  const [preview, setPreview] = useState("");
  const save = useRef(onSave);
  save.current = onSave;

  useEffect(() => {
    if (!recording) return;
    invoke("set_hotkey_paused", { paused: true });
    const pressed = new Set<string>();

    const finish = (shortcut: string | null) => {
      setRecording(false);
      setPreview("");
      if (shortcut) save.current(shortcut);
    };
    const down = (e: KeyboardEvent) => {
      e.preventDefault();
      const name = MOD_KEYS[e.key] ?? keyName(e.code);
      if (!name) return;
      if (name === "Escape" && pressed.size === 0) return finish(null);
      // Only one non-modifier key is allowed.
      if (!MOD_ORDER.includes(name)) [...pressed].filter((k) => !MOD_ORDER.includes(k)).forEach((k) => pressed.delete(k));
      pressed.add(name);
      setPreview(formatShortcut(pressed, mac));
    };
    // Finish on the first release: macOS swallows keyup events while Cmd is held.
    const up = (e: KeyboardEvent) => {
      e.preventDefault();
      if (pressed.size > 0) finish(formatShortcut(pressed, mac));
    };

    window.addEventListener("keydown", down, true);
    window.addEventListener("keyup", up, true);
    return () => {
      window.removeEventListener("keydown", down, true);
      window.removeEventListener("keyup", up, true);
      invoke("set_hotkey_paused", { paused: false });
    };
  }, [recording, mac]);

  return (
    <div className="row">
      <code className={`shortcut ${recording ? "active" : ""}`}>
        {recording ? preview || "Press keys…" : value}
      </code>
      <button onClick={() => setRecording(!recording)}>{recording ? "Cancel" : "Record"}</button>
    </div>
  );
}

type RecordState =
  | { kind: "idle" | "recording" | "processing" }
  | { kind: "done"; text: string | null }
  | { kind: "error"; message: string };

/** Click to start, click to stop. The text is shown here, not pasted. */
function RecordButton() {
  const [state, setState] = useState<RecordState>({ kind: "idle" });
  const active = useRef(false);

  // Never leave the microphone open when the topic or window goes away.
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
    if (!active.current) {
      active.current = true;
      setState({ kind: "recording" });
      invoke("record_start");
      return;
    }
    active.current = false;
    setState({ kind: "processing" });
    invoke<string | null>("record_stop")
      .then((text) => setState({ kind: "done", text }))
      .catch((e) => setState({ kind: "error", message: String(e) }));
  };

  return (
    <>
      <div className="row">
        <button
          className={`record ${state.kind === "recording" ? "active" : ""}`}
          disabled={state.kind === "processing"}
          onClick={toggle}
        >
          {state.kind === "recording" ? "Stop recording" : "Start recording"}
        </button>
        <span className="muted">
          {state.kind === "processing" && "Recognizing…"}
          {state.kind === "done" && state.text === null && "Nothing recognized."}
        </span>
      </div>
      {state.kind === "done" && state.text !== null && <div className="record-result">{state.text}</div>}
      {state.kind === "error" && <p className="error">{state.message}</p>}
    </>
  );
}

/**
 * Correct spelling plus what it is recognized as, comma-separated. Used for new entries and for
 * editing one in place.
 */
function EntryEditor({
  dictionary,
  original,
  onSave,
  onDone,
}: {
  dictionary: DictionaryEntry[];
  /** The entry being edited; null adds a new one. */
  original: string | null;
  onSave: (terms: DictionaryEntry[]) => Promise<true | string>;
  onDone?: () => void;
}) {
  const entry = original === null ? undefined : dictionary.find((e) => entryTerm(e) === original);
  const [term, setTerm] = useState(entry ? entryTerm(entry) : "");
  const [forms, setForms] = useState(entry ? formatForms(entrySoundsLike(entry)) : "");
  const [error, setError] = useState<string | null>(null);
  const submit = () => {
    if (!term.trim()) return;
    const updated = upsertEntry(dictionary, original, term, parseForms(forms));
    if (typeof updated === "string") return setError(updated);
    setError(null);
    onSave(updated).then((result) => {
      if (result !== true) return;
      setTerm("");
      setForms("");
      onDone?.();
    });
  };
  const onKey = (e: React.KeyboardEvent) => {
    if (e.key === "Enter") submit();
    if (e.key === "Escape" && onDone) {
      e.stopPropagation();
      onDone();
    }
  };
  return (
    <div className={original === null ? "entry-editor" : "entry-editor editing"}>
      <div className="entry-fields">
        <input
          className="dictionary-input"
          value={term}
          autoFocus={original !== null}
          placeholder="Correct spelling, e.g. dSPACE"
          aria-label="Correct spelling"
          onChange={(e) => setTerm(e.target.value)}
          onKeyDown={onKey}
        />
        <input
          className="dictionary-input"
          value={forms}
          placeholder="Recognized as (optional), e.g. D space, p space"
          aria-label="Recognized as (comma-separated)"
          onChange={(e) => setForms(e.target.value)}
          onKeyDown={onKey}
        />
        <span className="row-actions">
          <button className="primary" onClick={submit} disabled={!term.trim()}>
            {original === null ? "Add" : "Save"}
          </button>
          {onDone && <button onClick={onDone}>Cancel</button>}
        </span>
      </div>
      {error && <p className="error">{error}</p>}
    </div>
  );
}

/** Words Jabberwrite gets wrong and how to fix them; saved on every change. */
function DictionarySection({
  terms,
  hotwords,
  onSave,
  onSaveHotwords,
}: {
  terms: DictionaryEntry[];
  hotwords: boolean;
  onSave: (terms: DictionaryEntry[]) => Promise<true | string>;
  onSaveHotwords: (enabled: boolean) => void;
}) {
  // Terms too short to be found by sound, which need a "recognized as" form.
  const [withoutEffect, setWithoutEffect] = useState<string[]>([]);
  useEffect(() => {
    invoke<string[]>("dictionary_without_effect").then(setWithoutEffect);
  }, [terms, hotwords]);
  // The term the wizard is open for; "" opens it empty.
  const [wizard, setWizard] = useState<string | null>(null);
  const [editing, setEditing] = useState<string | null>(null);
  return (
    <section>
      <h2>Dictionary</h2>
      <p className="muted">
        Words Jabberwrite gets wrong. The correct spelling is usually enough: words that sound like it are replaced, for
        example Taury by <strong>Tauri</strong>. If a word is recognized as something that sounds different, add that
        too, separated by commas, for example <strong>nginx</strong> ← engine x, engine ex. These forms are always
        replaced, in any case and with or without spaces or hyphens, so leave out ordinary words.
      </p>
      <div className="row">
        <button className="primary" onClick={() => setWizard("")}>
          Learn a word…
        </button>
        <span className="muted">Say the word five times; Jabberwrite collects what it hears.</span>
      </div>
      <EntryEditor dictionary={terms} original={null} onSave={onSave} />
      {terms.length === 0 ? (
        <p className="muted">No words yet.</p>
      ) : (
        <ul className="dictionary entries">
          {terms.map((entry) => {
            const term = entryTerm(entry);
            const spoken = entrySoundsLike(entry);
            if (editing === term)
              return (
                <li key={term}>
                  <EntryEditor dictionary={terms} original={term} onSave={onSave} onDone={() => setEditing(null)} />
                </li>
              );
            return (
              <li key={term}>
                <span className="entry-term">{term}</span>
                <span className="entry-forms">
                  {spoken.length > 0 ? (
                    <>
                      <span className="muted">← </span>
                      {spoken.join(", ")}
                    </>
                  ) : (
                    <span className="muted">
                      {withoutEffect.includes(term)
                        ? "too short to find by sound, add what it is recognized as"
                        : "by sound"}
                    </span>
                  )}
                </span>
                <span className="row-actions">
                  <button onClick={() => setEditing(term)}>Edit</button>
                  <button onClick={() => setWizard(term)} title="Say it a few times to collect more forms">
                    Learn
                  </button>
                  <button onClick={() => onSave(terms.filter((t) => entryTerm(t) !== term))}>Remove</button>
                </span>
              </li>
            );
          })}
        </ul>
      )}
      <label className="check">
        <input type="checkbox" checked={hotwords} onChange={(e) => onSaveHotwords(e.target.checked)} />
        Listen for these words during recognition (more accurate, about three times slower)
      </label>
      <p className="muted">
        Applies to words without "recognized as". Changing it reloads the speech model, which takes a few seconds.
      </p>
      {wizard !== null && (
        <DictionaryWizard
          dictionary={terms}
          initialTerm={wizard}
          onSave={onSave}
          onClose={() => setWizard(null)}
        />
      )}
    </section>
  );
}

function Link({ href, children }: { href: string; children: React.ReactNode }) {
  return (
    <a
      href={href}
      onClick={(e) => {
        e.preventDefault();
        invoke("open_url", { url: href });
      }}
    >
      {children}
    </a>
  );
}

function PermissionRow({ label, kind, granted }: { label: string; kind: string; granted: boolean }) {
  return (
    <div className="row">
      <span>
        {granted ? "✅" : "⚠️"} {label}
      </span>
      {!granted && <button onClick={() => invoke("open_permission_settings", { kind })}>Open System Settings</button>}
    </div>
  );
}

function UpdateSection({ status }: { status: UpdateStatus }) {
  const busy = status.kind === "checking" || status.kind === "installing";
  return (
    <section>
      <h2>Updates</h2>
      <div className="row">
        <span className={status.kind === "error" ? "error" : ""}>
          {status.kind === "checking" && "Checking for updates…"}
          {status.kind === "up_to_date" && "Jabberwrite is up to date."}
          {status.kind === "available" && `Version ${status.version} is available.`}
          {status.kind === "installing" && "Installing the update. Jabberwrite will restart."}
          {status.kind === "error" && status.message}
        </span>
      </div>
      <div className="row">
        <button disabled={busy} onClick={() => invoke("check_update")}>
          Check for updates
        </button>
        {status.kind === "available" && (
          <button disabled={busy} onClick={() => invoke("install_update").catch(() => {})}>
            Install and restart
          </button>
        )}
      </div>
    </section>
  );
}

type LicenseGroup = {
  kind: string;
  detail: string;
  components: { name: string; license: string; url: string; note?: string }[];
  text: string;
};

// Format written by scripts/generate-licenses.mjs: "## type | copyright line | count" sections,
// "- name | license | url" bullets, text indented by 4 spaces.
function parseAcknowledgements(md: string): LicenseGroup[] {
  return md
    .split(/^## /m)
    .slice(1)
    .map((section) => {
      const lines = section.split("\n");
      const [kind, detail] = lines[0].split(" | ");
      const components = lines
        .filter((l) => l.startsWith("- "))
        .map((l) => {
          const [name, license, url, note] = l.slice(2).split(" | ");
          return { name, license, url, note };
        });
      const text = lines
        .filter((l) => l === "" || l.startsWith("    "))
        .map((l) => l.slice(4))
        .join("\n")
        .trim();
      return { kind, detail, components, text };
    });
}

function LicenseItem({ group }: { group: LicenseGroup }) {
  const [open, setOpen] = useState(false);
  const names = group.components.map((c) => c.name);
  const label = group.detail || `${names.slice(0, 3).join(", ")}${names.length > 3 ? ` and ${names.length - 3} more` : ""}`;
  return (
    <details className="license-item" onToggle={(e) => setOpen(e.currentTarget.open)}>
      <summary>
        {label} <span className="muted">{names.length > 1 || group.detail ? `${names.length} component${names.length > 1 ? "s" : ""}` : ""}</span>
      </summary>
      {open && (
        <>
          <ul>
            {group.components.map((c) => (
              <li key={c.name}>
                {c.name} <span className="muted">{c.license}</span> <Link href={c.url}>{c.url}</Link>
                {c.note && <span className="muted"> ({c.note})</span>}
              </li>
            ))}
          </ul>
          <pre>{group.text}</pre>
        </>
      )}
    </details>
  );
}

function LicenseKind({ kind, groups }: { kind: string; groups: LicenseGroup[] }) {
  const [open, setOpen] = useState(false);
  const count = new Set(groups.flatMap((g) => g.components.map((c) => c.name))).size;
  return (
    <details className="license-kind" onToggle={(e) => e.target === e.currentTarget && setOpen(e.currentTarget.open)}>
      <summary>
        {kind} <span className="muted">{count} component{count > 1 ? "s" : ""}</span>
      </summary>
      {open && groups.map((g, i) => <LicenseItem key={i} group={g} />)}
    </details>
  );
}

// ACKNOWLEDGEMENTS.md is generated by `npm run licenses`; loaded on demand because of its size.
function LicensesSection() {
  const [kinds, setKinds] = useState<[string, LicenseGroup[]][] | null>(null);
  useEffect(() => {
    import("../../ACKNOWLEDGEMENTS.md?raw").then((m) => {
      const byKind = new Map<string, LicenseGroup[]>();
      for (const g of parseAcknowledgements(m.default)) byKind.set(g.kind, [...(byKind.get(g.kind) ?? []), g]);
      setKinds([...byKind]);
    });
  }, []);

  return (
    <section>
      <h2>Licenses</h2>
      <p className="muted">
        Jabberwrite is licensed under Apache-2.0. It uses the following open source components, grouped by license.
      </p>
      {kinds ? (
        <div className="licenses">
          {kinds.map(([kind, groups]) => (
            <LicenseKind key={kind} kind={kind} groups={groups} />
          ))}
        </div>
      ) : (
        <p className="muted">Loading…</p>
      )}
    </section>
  );
}

type Topic = "general" | "dictionary" | "history" | "permissions" | "updates" | "licenses" | "about";

const TOPICS: { id: Topic; label: string }[] = [
  { id: "general", label: "General" },
  { id: "dictionary", label: "Dictionary" },
  { id: "history", label: "History" },
  { id: "permissions", label: "Permissions" },
  { id: "updates", label: "Updates" },
  { id: "licenses", label: "Licenses" },
  { id: "about", label: "About" },
];

const permsMissing = (p: Permissions) => !(p.microphone && p.input_monitoring && p.accessibility);

function Settings() {
  const [info, setInfo] = useState<AppInfo | null>(null);
  const [perms, setPerms] = useState<Permissions | null>(null);
  const [message, setMessage] = useState<{ text: string; error: boolean } | null>(null);
  const [topic, setTopic] = useState<Topic>("general");
  const initialTopicChosen = useRef(false);

  const [history, setHistory] = useState<HistoryEntry[]>([]);
  const [autostart, setAutostart] = useState(false);

  const refresh = () => {
    invoke<AppInfo>("app_info").then(setInfo);
    invoke<Permissions | null>("permissions").then((p) => {
      setPerms(p);
      if (!initialTopicChosen.current) {
        initialTopicChosen.current = true;
        if (p && permsMissing(p)) setTopic("permissions");
      }
    });
    invoke<HistoryEntry[]>("history").then(setHistory);
    invoke<boolean>("autostart_enabled").then(setAutostart).catch(() => {});
  };

  const selectTopic = (t: Topic) => {
    setTopic(t);
    setMessage(null);
  };

  useEffect(() => {
    refresh();
    const unlistenStatus = listen<string>("status", (e) => setInfo((i) => i && { ...i, status: e.payload }));
    const unlistenHistory = listen<HistoryEntry>("history", (e) => setHistory((h) => [e.payload, ...h]));
    const unlistenUpdate = listen<UpdateStatus>("update", (e) => setInfo((i) => i && { ...i, update: e.payload }));
    const unlistenFocus = getCurrentWindow().onFocusChanged(({ payload }) => payload && refresh());
    return () => {
      unlistenStatus.then((f) => f());
      unlistenHistory.then((f) => f());
      unlistenUpdate.then((f) => f());
      unlistenFocus.then((f) => f());
    };
  }, []);

  if (!info) return null;
  const mac = info.platform === "macos";

  const saveShortcut = (shortcut: string) =>
    invoke<string>("save_shortcut", { shortcut })
      .then((saved) => {
        setInfo({ ...info, shortcut: saved });
        setMessage({ text: `Shortcut set to ${saved}`, error: false });
      })
      .catch((e) => setMessage({ text: String(e), error: true }));

  const saveClearOnExit = (enabled: boolean) =>
    invoke("save_clear_history_on_exit", { enabled })
      .then(() => setInfo({ ...info, clear_history_on_exit: enabled }))
      .catch((e) => setMessage({ text: String(e), error: true }));

  const saveCopyToClipboard = (enabled: boolean) =>
    invoke("save_copy_to_clipboard", { enabled })
      .then(() => setInfo({ ...info, copy_to_clipboard: enabled }))
      .catch((e) => setMessage({ text: String(e), error: true }));

  const saveSoundCues = (enabled: boolean) =>
    invoke("save_sound_cues", { enabled })
      .then(() => setInfo({ ...info, sound_cues: enabled }))
      .catch((e) => setMessage({ text: String(e), error: true }));

  const saveShowPreview = (enabled: boolean) =>
    invoke("save_show_preview", { enabled })
      .then(() => setInfo({ ...info, show_preview: enabled }))
      .catch((e) => setMessage({ text: String(e), error: true }));

  const saveHotwords = (enabled: boolean) =>
    invoke("save_dictionary_hotwords", { enabled })
      .then(() => setInfo({ ...info, dictionary_hotwords: enabled }))
      .catch((e) => setMessage({ text: String(e), error: true }));

  const saveDictionary = (terms: DictionaryEntry[]) =>
    invoke<DictionaryEntry[]>("save_dictionary", { terms })
      .then((saved): true => {
        setInfo({ ...info, dictionary: saved });
        setMessage(null);
        return true;
      })
      .catch((e) => {
        setMessage({ text: String(e), error: true });
        return String(e);
      });

  // The checkbox always shows the real OS state, also after a failed toggle.
  const saveAutostart = (enabled: boolean) =>
    invoke("set_autostart", { enabled })
      .catch((e) => setMessage({ text: String(e), error: true }))
      .then(() => invoke<boolean>("autostart_enabled"))
      .then(setAutostart)
      .catch(() => {});

  const clearHistory = () =>
    invoke("clear_history")
      .then(() => setHistory([]))
      .catch((e) => setMessage({ text: String(e), error: true }));

  const topics = TOPICS.filter((t) => t.id !== "permissions" || perms);

  return (
    <div className="app">
      <header>
        <h1>Jabberwrite</h1>
        <span className="muted">Status: {info.status}</span>
      </header>
      {info.config_error && <p className="error banner">Config file is invalid, using defaults: {info.config_error}</p>}

      <div className="body">
        <nav>
          {topics.map((t) => (
            <button
              key={t.id}
              className={t.id === topic ? "active" : ""}
              aria-current={t.id === topic ? "page" : undefined}
              onClick={() => selectTopic(t.id)}
            >
              {t.label}
              {t.id === "permissions" && perms && permsMissing(perms) && " ⚠️"}
            </button>
          ))}
        </nav>

        <main>
          {message && <p className={message.error ? "error" : "muted"}>{message.text}</p>}

          {topic === "general" && (
            <section>
              <h2>Shortcut</h2>
              <p className="muted">Press once to start recording, again to stop.</p>
              <ShortcutField value={info.shortcut} mac={mac} onSave={saveShortcut} />
            </section>
          )}

          {topic === "general" && (
            <section>
              <h2>Startup</h2>
              <label className="check">
                <input type="checkbox" checked={autostart} onChange={(e) => saveAutostart(e.target.checked)} />
                Start Jabberwrite when I log in
              </label>
            </section>
          )}

          {topic === "general" && (
            <section>
              <h2>Sound</h2>
              <label className="check">
                <input type="checkbox" checked={info.sound_cues} onChange={(e) => saveSoundCues(e.target.checked)} />
                Play a sound when recording starts and stops
              </label>
            </section>
          )}

          {topic === "general" && (
            <section>
              <h2>Text preview</h2>
              <p className="muted">
                Text appears after a pause, once you have spoken for a few seconds. It is visible to others when you
                share your screen.
              </p>
              <label className="check">
                <input
                  type="checkbox"
                  checked={info.show_preview}
                  onChange={(e) => saveShowPreview(e.target.checked)}
                />
                Show recognized text above the microphone while I speak
              </label>
            </section>
          )}

          {topic === "general" && (
            <section>
              <h2>Test recording</h2>
              <p className="muted">
                Click to start recording, click again to stop. The text appears here and in the history; it is not
                pasted.
              </p>
              <RecordButton />
              <h2>Clipboard</h2>
              <p className="muted">
                Pasting uses the clipboard briefly. By default your previous clipboard text is restored afterwards.
              </p>
              <label className="check">
                <input
                  type="checkbox"
                  checked={info.copy_to_clipboard}
                  onChange={(e) => saveCopyToClipboard(e.target.checked)}
                />
                Keep recognized text in the clipboard
              </label>
            </section>
          )}

          {topic === "dictionary" && (
            <DictionarySection
              terms={info.dictionary}
              hotwords={info.dictionary_hotwords}
              onSave={saveDictionary}
              onSaveHotwords={saveHotwords}
            />
          )}

          {topic === "history" && (
            <section>
              <h2>History</h2>
              <p className="muted">Every recognized text is logged, so you can copy it again if pasting failed.</p>
              <div className="row">
                <label className="check">
                  <input
                    type="checkbox"
                    checked={info.clear_history_on_exit}
                    onChange={(e) => saveClearOnExit(e.target.checked)}
                  />
                  Clear history when Jabberwrite quits
                </label>
                <button onClick={clearHistory} disabled={history.length === 0}>
                  Clear history
                </button>
              </div>
              {history.length === 0 ? (
                <p className="muted">No recognized text yet.</p>
              ) : (
                <ul className="history">
                  {history.map((entry, i) => (
                    <HistoryItem
                      key={`${entry.time}-${i}`}
                      entry={entry}
                      dictionary={info.dictionary}
                      onSave={saveDictionary}
                    />
                  ))}
                </ul>
              )}
              <label>History file</label>
              <div className="row">
                <code className="path">{info.history_path}</code>
                <button onClick={() => invoke("open_path", { kind: "history" })}>Open folder</button>
              </div>
            </section>
          )}

          {topic === "permissions" && perms && (
            <section>
              <h2>Permissions</h2>
              <p className="muted">Jabberwrite needs these permissions. Restart the app after granting them.</p>
              <PermissionRow label="Microphone" kind="microphone" granted={perms.microphone} />
              <PermissionRow
                label="Input Monitoring (shortcut)"
                kind="input_monitoring"
                granted={perms.input_monitoring}
              />
              <PermissionRow label="Accessibility (paste)" kind="accessibility" granted={perms.accessibility} />
            </section>
          )}

          {topic === "updates" && <UpdateSection status={info.update} />}

          {topic === "licenses" && <LicensesSection />}

          {topic === "about" && (
            <>
              <section>
                <h2>About</h2>
                <p>
                  Version <code>{info.version}</code>
                </p>
                <p>
                  <Link href={info.repo_url}>{info.repo_url}</Link>
                </p>
                <p className="muted">
                  Speech recognition:{" "}
                  <Link href="https://huggingface.co/moondream/parakeet-ultra">Moondream Parakeet Ultra</Link>, based on{" "}
                  <Link href="https://huggingface.co/nvidia/parakeet-tdt-0.6b-v3">NVIDIA Parakeet TDT 0.6B v3</Link>.
                  Model weights licensed under{" "}
                  <Link href="https://creativecommons.org/licenses/by/4.0/">CC BY 4.0</Link>. Runtime:{" "}
                  <Link href="https://github.com/k2-fsa/sherpa-onnx">sherpa-onnx</Link>.
                </p>
              </section>

              <section>
                <h2>Files</h2>
                <label>Config file</label>
                <div className="row">
                  <code className="path">{info.config_path}</code>
                  <button onClick={() => invoke("open_path", { kind: "config" })}>Open folder</button>
                </div>
                <label>Logs</label>
                <div className="row">
                  <code className="path">{info.log_dir}</code>
                  <button onClick={() => invoke("open_path", { kind: "logs" })}>Open folder</button>
                </div>
              </section>
            </>
          )}
        </main>
      </div>
    </div>
  );
}

createRoot(document.getElementById("root")!).render(<Settings />);
