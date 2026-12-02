import { useEffect, useId, useState } from "react";

import { useStore } from "../../core/store.ts";
import { Button, Card, KeyValueList, ProgressBar, icons } from "../../ui/index.ts";
import { Notice } from "../panel/Notice.tsx";
import { PRESETS } from "./appearance.ts";
import { saveSettings, settingsStore } from "./api.ts";
import { settingsBridge } from "./bridge.ts";
import { DoctorSection } from "./DoctorSection.tsx";
import { KeySection } from "./KeySection.tsx";
import { KEYBINDING_PRESETS, THEMES } from "./types.ts";
import type { KeybindingPreset, Settings, ThemeSetting } from "./types.ts";
import { sameSettings, validateSettings } from "./validate.ts";

/** One form row: the label and its hint on the left, the control and its error on the right. */
function Field({ label, hint, error, children, htmlFor }: { label: string; hint?: string; error?: string | undefined; children: React.ReactNode; htmlFor: string }) {
  return (
    <div className="settings__field">
      <div className="settings__label">
        <label htmlFor={htmlFor}>{label}</label>
        {hint && <div className="pf-hint">{hint}</div>}
      </div>
      <div className="settings__control">
        {children}
        {error && (
          <div className="pf-error" role="alert">
            <icons.CircleX size={12} aria-hidden="true" /> {error}
          </div>
        )}
      </div>
    </div>
  );
}

const THEME_LABELS: Record<ThemeSetting, string> = { system: "Follow the system", light: "Light", dark: "Dark" };
const PRESET_LABELS: Record<KeybindingPreset, string> = { vscode: "VS Code (default)", none: "No app shortcuts" };

export function SettingsView() {
  const id = useId();
  const { settings, warnings, path, saving, error, loaded } = useStore(settingsStore);
  const [draft, setDraft] = useState<Settings>(settings);
  const [sizeText, setSizeText] = useState(String(settings.editor_font_size));
  const [distros, setDistros] = useState<string[]>([]);

  // A load or a save replaces the form's contents (adjusting state while rendering, not in an effect).
  const [seen, setSeen] = useState(settings);
  if (seen !== settings) {
    setSeen(settings);
    setDraft(settings);
    setSizeText(String(settings.editor_font_size));
  }

  useEffect(() => {
    let cancelled = false;
    settingsBridge
      .wslDistros()
      .then((d) => {
        if (!cancelled) setDistros(d);
      })
      .catch(() => undefined);
    return () => {
      cancelled = true;
    };
  }, []);

  const set = <K extends keyof Settings>(key: K, value: Settings[K]) => setDraft((d) => ({ ...d, [key]: value }));
  const size = sizeText.trim() === "" ? Number.NaN : Number(sizeText);
  const current: Settings = { ...draft, editor_font_size: size };
  const errors = validateSettings(current);
  const invalid = Object.keys(errors).length > 0;
  const dirty = !sameSettings(current, settings) || Number.isNaN(size);
  const f = (name: string) => `${id}-${name}`;

  return (
    <div className="settings pf ui-scope" data-testid="settings-view">
      <div className="settings__head">
        <h2 className="settings__title">Settings</h2>
        <div className="settings__actions">
          <Button disabled={!dirty || saving} onClick={() => (setDraft(settings), setSizeText(String(settings.editor_font_size)))}>
            Revert
          </Button>
          <Button variant="primary" disabled={!dirty || invalid || saving} onClick={() => void saveSettings(current)}>
            {saving ? "Saving..." : "Save"}
          </Button>
        </div>
      </div>
      <KeyValueList
        items={[
          {
            label: "Stored in",
            value: path ? <span className="pf-mono">{path}</span> : "your user config folder",
          },
          { label: "Scope", value: "App-level settings, never written into a project." },
        ]}
      />
      {!loaded && <ProgressBar label="Loading settings" />}
      {warnings.length > 0 && (
        <Notice kind="warn" title="Some saved values were invalid and were reset to their defaults:" role="status" next="Check the values below and save to keep them.">
          <ul className="settings__warnings">
            {warnings.map((w) => (
              <li key={w}>{w}</li>
            ))}
          </ul>
        </Notice>
      )}
      {error && (
        <Notice kind="error" title="The settings could not be loaded or saved." next="Check that your user config folder can be written to, then press Save again.">
          {error}
        </Notice>
      )}

      <Card title="Appearance">
        <Field label="Theme" htmlFor={f("theme")} error={errors.theme}>
          <select id={f("theme")} value={draft.theme} onChange={(e) => set("theme", e.target.value as ThemeSetting)}>
            {THEMES.map((t) => (
              <option key={t} value={t}>
                {THEME_LABELS[t]}
              </option>
            ))}
          </select>
        </Field>
        <Field label="Editor font" htmlFor={f("font")} error={errors.editor_font_family} hint="A CSS font list. The terminal uses it too.">
          <input id={f("font")} type="text" value={draft.editor_font_family} onChange={(e) => set("editor_font_family", e.target.value)} />
        </Field>
        <Field label="Editor font size" htmlFor={f("size")} error={errors.editor_font_size}>
          <input id={f("size")} type="number" min={8} max={40} value={sizeText} onChange={(e) => setSizeText(e.target.value)} />
        </Field>
      </Card>

      <Card title="Keyboard">
        <Field label="Shortcut preset" htmlFor={f("preset")} error={errors.keybinding_preset} hint="The editor itself always uses VS Code key bindings.">
          <select id={f("preset")} value={draft.keybinding_preset} onChange={(e) => set("keybinding_preset", e.target.value as KeybindingPreset)}>
            {KEYBINDING_PRESETS.map((p) => (
              <option key={p} value={p}>
                {PRESET_LABELS[p]}
              </option>
            ))}
          </select>
        </Field>
        {PRESETS[draft.keybinding_preset].length > 0 && (
          <ul className="settings__keys">
            {PRESETS[draft.keybinding_preset].map((b) => (
              <li key={b.command}>{b.label}</li>
            ))}
          </ul>
        )}
      </Card>

      <Card title="Tools and backends">
        <Field label="WSL distro" htmlFor={f("wsl")} error={errors.wsl_distro} hint="Empty picks the first installed distro. Sets which distro tools and the WSL terminal use.">
          <input id={f("wsl")} type="text" list={f("distros")} placeholder="automatic" value={draft.wsl_distro} onChange={(e) => set("wsl_distro", e.target.value)} />
          <datalist id={f("distros")}>
            {distros.map((d) => (
              <option key={d} value={d} />
            ))}
          </datalist>
        </Field>
        <Field label="Docker image" htmlFor={f("image")} error={errors.docker_image} hint="Empty uses the project's [backends.docker] image or the default engine image.">
          <input id={f("image")} type="text" placeholder="default" value={draft.docker_image} onChange={(e) => set("docker_image", e.target.value)} />
        </Field>
        <Field label="Extra tool directories" htmlFor={f("dirs")} error={errors.tool_path_extras} hint="One directory per line, searched before PATH (like INDIE_TOOL_PATH).">
          <textarea id={f("dirs")} rows={3} spellCheck={false} value={draft.tool_path_extras.join("\n")} onChange={(e) => set("tool_path_extras", e.target.value.split("\n"))} />
        </Field>
      </Card>

      <Card title="AI assistant">
        <Field label="Model" htmlFor={f("model")} error={errors.agent_model} hint="Empty uses the project's [agent] model or the default (claude-sonnet-5-5).">
          <input id={f("model")} type="text" placeholder="default" value={draft.agent_model} onChange={(e) => set("agent_model", e.target.value)} />
        </Field>
      </Card>

      <KeySection />
      <DoctorSection />
    </div>
  );
}
