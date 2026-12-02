import { Suspense, lazy, useState } from "react";

import { openTab } from "../../core/tabs.ts";
import { baseName } from "../../core/paths.ts";
import { Button, EmptyState, ProgressBar, StatusPill, icons } from "../../ui/index.ts";
import type { Status } from "../../ui/index.ts";
import { openFile } from "../editor/api.ts";
import { applyEdit, rejectEdit, useEdit } from "./api.ts";
import type { EditItem } from "./chat.ts";

const DiffView = lazy(() => import("./DiffView.tsx"));

export const DIFF_TAB_KIND = "agent-diff";

const STATUS_LABEL: Record<EditItem["status"], string> = {
  pending: "Proposed",
  applying: "Applying...",
  applied: "Applied",
  rejected: "Rejected",
  superseded: "Replaced by a newer proposal",
};

const STATUS_PILL: Record<EditItem["status"], Status> = { pending: "info", applying: "info", applied: "ok", rejected: "neutral", superseded: "neutral" };

/** The failure of an apply: the message itself is the alert (so its text is exact); the word and the next step sit beside it. */
function EditError({ edit }: { edit: EditItem }) {
  if (!edit.error) return null;
  return (
    <div className="agent-edit__error">
      <icons.CircleX size={14} aria-hidden="true" />
      <div>
        <strong>Could not apply this edit.</strong>
        <div role="alert">{edit.error}</div>
        <div className="agent-muted">{edit.stale ? "Dismiss this card and ask the assistant for a new proposal." : "Fix the cause, then press Apply again, or reject the proposal."}</div>
      </div>
    </div>
  );
}

/** Apply / Reject for a pending proposal, plus its outcome once decided. */
export function EditActions({ edit }: { edit: EditItem }) {
  if (edit.status === "applied") {
    return (
      <div className="agent-edit__actions">
        <StatusPill status="ok">Applied to disk</StatusPill>
        <Button variant="ghost" onClick={() => void openFile(edit.path)}>
          Open file
        </Button>
      </div>
    );
  }
  if (edit.status === "rejected" || edit.status === "superseded") {
    return (
      <div className="agent-edit__actions agent-edit__verdict">
        <icons.CircleSlash size={14} aria-hidden="true" />
        {edit.status === "rejected" ? "You rejected this proposal. The file is unchanged." : "A newer proposal for this file replaced this one."}
      </div>
    );
  }
  const busy = edit.status === "applying";
  return (
    <div className="agent-edit__actions">
      <Button variant="primary" disabled={busy || edit.stale} onClick={() => void applyEdit(edit.id)}>
        <icons.Check size={14} aria-hidden="true" />
        {busy ? "Applying..." : "Apply"}
      </Button>
      <Button disabled={busy} onClick={() => void rejectEdit(edit.id)}>
        <icons.X size={14} aria-hidden="true" />
        {edit.stale ? "Dismiss" : "Reject"}
      </Button>
    </div>
  );
}

/** A proposed file change, shown as a side-by-side diff the person approves or rejects. */
export function EditCard({ id }: { id: string }) {
  const edit = useEdit(id);
  const [sideBySide, setSideBySide] = useState(true);
  const [open, setOpen] = useState(true);
  if (!edit) return null;
  const collapsed = !open || edit.status === "rejected" || edit.status === "superseded";

  const openWide = () =>
    openTab({ id: `agent-diff:${edit.id}`, kind: DIFF_TAB_KIND, title: `Review ${baseName(edit.path)}`, params: { editId: edit.id } });

  return (
    <div className={`agent-edit agent-edit--${edit.status}`} role="group" aria-label={`Proposed edit to ${edit.path}`}>
      <div className="agent-edit__head">
        <button type="button" className="agent-edit__toggle" aria-expanded={!collapsed} onClick={() => setOpen(!open)}>
          {collapsed ? <icons.ChevronRight size={12} aria-hidden="true" /> : <icons.ChevronDown size={12} aria-hidden="true" />}
          <span className="agent-edit__path">{edit.path}</span>
          <StatusPill status={edit.isNewFile && edit.status === "pending" ? "info" : STATUS_PILL[edit.status]}>{edit.isNewFile ? "New file" : STATUS_LABEL[edit.status]}</StatusPill>
        </button>
      </div>
      {edit.rationale && <div className="agent-edit__why">{edit.rationale}</div>}
      {!collapsed && (
        <>
          <div className="agent-edit__tools">
            <Button variant="ghost" onClick={() => setSideBySide(!sideBySide)}>
              {sideBySide ? "Inline view" : "Side by side"}
            </Button>
            <Button variant="ghost" onClick={openWide}>
              Open in a tab
            </Button>
          </div>
          <Suspense fallback={<DiffLoading />}>
            <DiffView path={edit.path} original={edit.original} modified={edit.newContent} height={240} sideBySide={sideBySide} />
          </Suspense>
        </>
      )}
      <EditError edit={edit} />
      <EditActions edit={edit} />
    </div>
  );
}

function DiffLoading() {
  return (
    <div className="agent-diff__loading">
      <ProgressBar label="Loading the diff" />
      <span>Loading diff...</span>
    </div>
  );
}

/** The roomy review: the same proposal in an editor tab. */
export function DiffTab({ tab }: { tab: { params?: Record<string, unknown> } }) {
  const id = String(tab.params?.["editId"] ?? "");
  const edit = useEdit(id);
  const [sideBySide, setSideBySide] = useState(true);
  if (!edit) {
    return (
      <EmptyState
        icon={<icons.FileText size={28} aria-hidden="true" />}
        title="This proposal is gone."
        hint="The conversation was reset. Ask the assistant again, and the new proposal appears in the AI assistant panel."
      />
    );
  }
  return (
    <div className="agent-difftab ui-scope">
      <div className="agent-difftab__head">
        <strong className="agent-mono">{edit.path}</strong>
        <span className="agent-muted">{edit.rationale}</span>
        <Button variant="ghost" onClick={() => setSideBySide(!sideBySide)}>
          {sideBySide ? "Inline view" : "Side by side"}
        </Button>
      </div>
      <Suspense fallback={<DiffLoading />}>
        <div className="agent-difftab__body">
          <DiffView path={edit.path} original={edit.original} modified={edit.newContent} height={520} sideBySide={sideBySide} />
        </div>
      </Suspense>
      <EditError edit={edit} />
      <EditActions edit={edit} />
    </div>
  );
}
