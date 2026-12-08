// Validation of the settings form. Mirrors `Settings::errors` in Rust, which stays the
// authority: the backend refuses anything this lets through.

import { FONT_SIZE_RANGE, KEYBINDING_PRESETS, THEMES } from "./types.ts";
import type { KeyStatus, LoadedSettings, Settings } from "./types.ts";

export type SettingsErrors = Partial<Record<keyof Settings, string>>;

const hasControl = (s: string) => /\p{Cc}/u.test(s);

/** Trims text fields and drops blank or repeated tool directories (same as Rust `normalized`). */
export function normalizeSettings(s: Settings): Settings {
  const seen = new Set<string>();
  const dirs: string[] = [];
  for (const raw of s.tool_path_extras) {
    const d = raw.trim();
    if (d !== "" && !seen.has(d)) {
      seen.add(d);
      dirs.push(d);
    }
  }
  return {
    ...s,
    version: 1,
    editor_font_family: s.editor_font_family.trim(),
    wsl_distro: s.wsl_distro.trim(),
    docker_image: s.docker_image.trim(),
    agent_model: s.agent_model.trim(),
    tool_path_extras: dirs,
  };
}

/** One message per invalid field. An empty object means the settings are valid. */
export function validateSettings(input: Settings): SettingsErrors {
  const s = normalizeSettings(input);
  const errors: SettingsErrors = {};

  if (!THEMES.includes(s.theme)) errors.theme = `Theme must be one of ${THEMES.join(", ")}.`;

  if (s.editor_font_family === "" || s.editor_font_family.length > 200 || !/^[\p{L}\p{N} ,'"\-_.]+$/u.test(s.editor_font_family)) {
    errors.editor_font_family = "Use a font list such as 'Cascadia Code', Consolas, monospace.";
  }

  const { min, max } = FONT_SIZE_RANGE;
  if (!Number.isInteger(s.editor_font_size) || s.editor_font_size < min || s.editor_font_size > max) {
    errors.editor_font_size = `Font size must be a whole number from ${min} to ${max}.`;
  }

  if (!KEYBINDING_PRESETS.includes(s.keybinding_preset)) {
    errors.keybinding_preset = `Keybinding preset must be one of ${KEYBINDING_PRESETS.join(", ")}.`;
  }

  if (s.wsl_distro !== "" && (s.wsl_distro.length > 64 || s.wsl_distro.startsWith("-") || hasControl(s.wsl_distro))) {
    errors.wsl_distro = "Use a plain distro name (see `wsl -l -q`), or leave it empty.";
  }

  if (s.docker_image !== "" && (s.docker_image.length > 200 || s.docker_image.startsWith("-") || !/^[A-Za-z0-9._\-/:@]+$/.test(s.docker_image))) {
    errors.docker_image = "Use an image such as name:tag or registry/name@sha256:..., or leave it empty.";
  }

  if (s.tool_path_extras.length > 32) {
    errors.tool_path_extras = "At most 32 extra directories.";
  } else if (s.tool_path_extras.some((d) => d.length > 1024 || hasControl(d))) {
    errors.tool_path_extras = "Directories must be plain paths.";
  }

  if (s.agent_model !== "" && (s.agent_model.length > 100 || !/^[A-Za-z0-9._\-:]+$/.test(s.agent_model))) {
    errors.agent_model = "Use a model id (letters, digits and . _ - :), or leave it empty.";
  }
  return errors;
}

export function isValid(s: Settings): boolean {
  return Object.keys(validateSettings(s)).length === 0;
}

export function sameSettings(a: Settings, b: Settings): boolean {
  return JSON.stringify(normalizeSettings(a)) === JSON.stringify(normalizeSettings(b));
}

// ---- runtime validation of what Rust sends ---------------------------------------------------

type Obj = Record<string, unknown>;

function obj(v: unknown, at: string): Obj {
  if (typeof v !== "object" || v === null || Array.isArray(v)) throw new Error(`${at}: expected an object`);
  return v as Obj;
}

function str(o: Obj, key: string, at: string): string {
  const v = o[key];
  if (typeof v !== "string") throw new Error(`${at}.${key}: expected a string`);
  return v;
}

function oneOf<T extends string>(o: Obj, key: string, allowed: readonly T[], at: string): T {
  const v = str(o, key, at);
  if (!(allowed as readonly string[]).includes(v)) throw new Error(`${at}.${key}: expected one of ${allowed.join(" | ")}`);
  return v as T;
}

export function parseStringList(v: unknown, at: string): string[] {
  if (!Array.isArray(v) || v.some((x) => typeof x !== "string")) throw new Error(`${at}: expected a list of strings`);
  return v as string[];
}

export function parseSettings(v: unknown, at = "settings"): Settings {
  const o = obj(v, at);
  const size = o["editor_font_size"];
  if (typeof size !== "number" || !Number.isFinite(size)) throw new Error(`${at}.editor_font_size: expected a number`);
  const version = o["version"];
  if (typeof version !== "number") throw new Error(`${at}.version: expected a number`);
  return {
    version,
    theme: oneOf(o, "theme", THEMES, at),
    editor_font_family: str(o, "editor_font_family", at),
    editor_font_size: size,
    keybinding_preset: oneOf(o, "keybinding_preset", KEYBINDING_PRESETS, at),
    wsl_distro: str(o, "wsl_distro", at),
    docker_image: str(o, "docker_image", at),
    tool_path_extras: parseStringList(o["tool_path_extras"], `${at}.tool_path_extras`),
    agent_model: str(o, "agent_model", at),
  };
}

export function parseLoaded(v: unknown): LoadedSettings {
  const o = obj(v, "loaded");
  return {
    settings: parseSettings(o["settings"], "loaded.settings"),
    warnings: parseStringList(o["warnings"], "loaded.warnings"),
    path: str(o, "path", "loaded"),
  };
}

export function parseKeyStatus(v: unknown): KeyStatus {
  const o = obj(v, "key");
  const hasKey = o["has_key"];
  if (typeof hasKey !== "boolean") throw new Error("key.has_key: expected a boolean");
  const source = o["source"];
  if (source !== null && source !== undefined && source !== "environment" && source !== "keychain") {
    throw new Error("key.source: expected environment | keychain | null");
  }
  const error = o["error"];
  return { has_key: hasKey, source: source ?? null, ...(typeof error === "string" ? { error } : {}) };
}
