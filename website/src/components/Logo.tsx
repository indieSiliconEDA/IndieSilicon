import { useId } from "react";

// The IndieSilicon mark: three EUV rays falling on a die on a wafer (same drawing as brand/ and app/src/ui/Logo.tsx).
// Colours come from the theme tokens, so one component serves dark and light. `small` is the bold two-ray drawing for <= 48 px.
const BEAMS: [[number, number], [number, number], number][] = [
  [[345, 350], [577.5, 669], 782],
  [[363.6, 296], [631, 660], 808],
  [[385.6, 243], [683, 648], 782],
];

export function Mark({ size = 24, small = size <= 48, animate = false, title }: { size?: number; small?: boolean; animate?: boolean; title?: string }) {
  const id = useId().replace(/[^a-zA-Z0-9]/g, "");
  const beams = small ? [BEAMS[0], BEAMS[2]] : BEAMS;
  return (
    <svg className={animate ? "mark" : undefined} viewBox="176 141 900 900" width={size} height={size} fill="none" role={title ? "img" : undefined} aria-label={title} aria-hidden={title ? undefined : true} focusable="false">
      <defs>
        {beams.map(([[x0, y0]], i) => (
          <linearGradient key={i} id={`${id}r${i}`} gradientUnits="userSpaceOnUse" x1={x0} y1={y0} x2={x0 + 110} y2={y0 + 150}>
            <stop offset="0" style={{ stopColor: "var(--teal-strong)", stopOpacity: small ? 1 : 0 }} />
            <stop offset="1" style={{ stopColor: "var(--teal-strong)" }} />
          </linearGradient>
        ))}
        <linearGradient id={`${id}f`} gradientUnits="userSpaceOnUse" x1="0" y1="662" x2="0" y2="735">
          <stop offset="0" stopColor="white" stopOpacity="0" />
          <stop offset="1" stopColor="white" />
        </linearGradient>
        <mask id={`${id}m`} maskUnits="userSpaceOnUse" x="150" y="600" width="960" height="400">
          <rect x="150" y="600" width="960" height="400" fill={`url(#${id}f)`} />
        </mask>
      </defs>
      <ellipse cx="626" cy="783" rx="406" ry="150" stroke="var(--fg-muted)" strokeWidth={small ? 40 : 9} mask={`url(#${id}m)`} />
      {beams.map(([[x0, y0], [xb, yb], ye], i) => (
        <path key={i} className="ray" pathLength={1} d={`M${x0} ${y0} L${xb} ${yb} L${xb} ${ye}`} stroke={`url(#${id}r${i})`} strokeWidth={small ? 38 : 8} />
      ))}
      <path d="M545 779 L630 750 L716 779 L630 813 Z" stroke="var(--fg)" strokeWidth={small ? 30 : 7} strokeLinejoin="miter" />
    </svg>
  );
}

/** "Indie" in the text colour, "Silicon" in teal, Inter 700. */
export function Wordmark({ className = "text-lg" }: { className?: string }) {
  return (
    <span className={`font-bold tracking-tight ${className}`}>
      Indie<span className="text-tealstrong">Silicon</span>
    </span>
  );
}
