import { useEffect, useState, type ReactNode } from "react";

/**
 * A button for something that can't be undone. The first click arms it and
 * it says what will happen; a second click within 3 seconds does it. Moving
 * focus away disarms it, so a stray click never deletes anything.
 */
export function ConfirmButton({
  label,
  confirmLabel = "Delete?",
  onConfirm,
  disabled,
  className = "icon-btn sm",
  skip,
  children,
}: {
  label: string;
  confirmLabel?: string;
  onConfirm: () => void;
  disabled?: boolean;
  className?: string;
  /** Act on the first click: there is nothing to lose this time. */
  skip?: boolean;
  children: ReactNode;
}) {
  const [armed, setArmed] = useState(false);
  useEffect(() => {
    if (!armed) return;
    const t = window.setTimeout(() => setArmed(false), 3000);
    return () => window.clearTimeout(t);
  }, [armed]);
  return (
    <button
      className={`${className} confirm-btn ${armed ? "armed" : ""}`}
      disabled={disabled}
      onClick={(e) => {
        e.stopPropagation();
        if (armed || skip) {
          setArmed(false);
          onConfirm();
        } else setArmed(true);
      }}
      onBlur={() => setArmed(false)}
      title={armed ? "Click again to confirm" : label}
      aria-label={armed ? `Confirm: ${label}` : label}
    >
      {children}
      {armed && <span className="confirm-text">{confirmLabel}</span>}
    </button>
  );
}
