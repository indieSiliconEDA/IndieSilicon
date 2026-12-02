// The five stages of the flow. A contribution lists the stages it appears in (`stages`);
// docs/ui-roadmap.md section 3 says which feature belongs where.

export const STAGES = [
  { id: "design", label: "Design" },
  { id: "verify", label: "Verify" },
  { id: "synthesize", label: "Synthesize" },
  { id: "implement", label: "Implement" },
  { id: "analyze", label: "Analyze" },
] as const;

export type Stage = (typeof STAGES)[number]["id"];

export const ALL_STAGES: Stage[] = STAGES.map((s) => s.id);

/** A contribution without `stages` shows in every stage. */
export function inStage(c: { stages?: Stage[] }, stage: Stage): boolean {
  return !c.stages || c.stages.includes(stage);
}
