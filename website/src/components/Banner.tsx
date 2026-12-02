import { useState } from "react";
import { X } from "lucide-react";
import { siteConfig } from "../site.config.ts";

const KEY = "indiesilicon.site.banner";

export function Banner() {
  const [hidden, setHidden] = useState(() => {
    try {
      return localStorage.getItem(KEY) === siteConfig.version;
    } catch {
      return false;
    }
  });
  if (hidden) return null;
  const close = () => {
    setHidden(true);
    try {
      localStorage.setItem(KEY, siteConfig.version);
    } catch {
      /* storage blocked: the banner returns on the next visit */
    }
  };
  return (
    <div role="region" aria-label="Release status" className="border-b text-sm" style={{ background: "var(--teal-bg)", borderColor: "var(--line)" }}>
      <div className="wrap flex items-start justify-between gap-3 py-2">
        <p className="m-0">
          <strong>Preview release {siteConfig.version}.</strong> It works, with rough edges. The Windows installer is not code-signed yet, so Windows will warn you. Check the SHA-256 before you run it.
        </p>
        <button type="button" onClick={close} aria-label="Dismiss this notice" className="shrink-0 rounded p-1 hover:bg-s3">
          <X size={16} aria-hidden />
        </button>
      </div>
    </div>
  );
}
