import type { ButtonHTMLAttributes, ReactNode, Ref } from "react";

export type ButtonVariant = "primary" | "secondary" | "ghost" | "icon";

type Common = Omit<ButtonHTMLAttributes<HTMLButtonElement>, "type" | "aria-label"> & { ref?: Ref<HTMLButtonElement>; children: ReactNode };

/** An icon button has no text, so its accessible name is required (it doubles as the title). */
export type ButtonProps = (Common & { variant?: Exclude<ButtonVariant, "icon"> }) | (Common & { variant: "icon"; label: string });

export function Button(props: ButtonProps) {
  const { variant = "secondary", className, children, ...rest } = props;
  const label = "label" in rest ? (rest as { label: string }).label : undefined;
  if (label !== undefined) delete (rest as { label?: string }).label;
  return (
    <button type="button" {...rest} aria-label={label} title={rest.title ?? label} className={`ui-btn ui-btn--${variant}${className ? ` ${className}` : ""}`}>
      {children}
    </button>
  );
}
