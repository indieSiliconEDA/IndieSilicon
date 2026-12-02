import { icons } from "../../ui/index.ts";
import { StatusButton } from "../panel/StatusButton.tsx";
import { editorErrorStore, useEditorError } from "./api.ts";

export function EditorErrorStatus() {
  const error = useEditorError();
  if (!error) return null;
  return (
    <StatusButton tone="error" icon={<icons.CircleX size={12} aria-hidden="true" />} title="Click to dismiss" onClick={() => editorErrorStore.set(null)}>
      {error}
    </StatusButton>
  );
}
