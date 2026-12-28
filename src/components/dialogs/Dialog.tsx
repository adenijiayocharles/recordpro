import { useId, useRef, type FormEvent, type ReactNode, type Ref } from "react";
import { Icon, PATHS } from "@/components/common/Icon";
import { useEscape } from "@/lib/hooks/useEscape";

interface Props {
  /** The heading. Shown in the header and used as the dialog's accessible name. */
  title?: ReactNode;
  /** Used as the accessible name when there is no visible heading text to point at. */
  label?: string;
  /** Close the dialog: the X, a click on the backdrop and Escape all call this. */
  onClose: () => void;
  /** Something is running: the X, the backdrop and Escape do nothing until it ends. */
  busy?: boolean;
  /** Overrides when Escape works (the default is `!busy`). */
  escape?: boolean;
  /** Leave the X out for a dialog that must be answered with its own buttons. */
  closeButton?: boolean;
  /** Size and layout class: "sm", "export", "review" and so on. */
  className?: string;
  /** "form" makes Enter submit; the footer's submit button then needs no click handler. */
  as?: "div" | "form";
  onSubmit?: (e: FormEvent<HTMLFormElement>) => void;
  formRef?: Ref<HTMLFormElement>;
  /** `alertdialog` for a question that needs an answer. */
  role?: "dialog" | "alertdialog";
  /** The header, body and footer sections go here, below the heading. */
  children: ReactNode;
}

/** The frame every dialog shares: backdrop, panel, heading, close button, Escape and accessible name. */
export function Dialog({ title, label, onClose, busy = false, escape, closeButton = true, className = "", as = "div", onSubmit, formRef, role = "dialog", children }: Props) {
  const titleId = useId();
  const overlay = useRef<HTMLDivElement>(null);
  // The last modal in the page is the one on top.
  useEscape(onClose, escape ?? !busy, () => {
    const all = document.querySelectorAll('[aria-modal="true"]');
    return all[all.length - 1]?.closest(".overlay") === overlay.current;
  });
  const props = {
    className: ("dialog " + className).trim(),
    role,
    "aria-modal": true as const,
    "aria-labelledby": label ? undefined : titleId,
    "aria-label": label,
  };
  const head = (
    <div className="dialog-head">
      <h1 id={titleId}>{title}</h1>
      {closeButton && (
        <button type="button" className="icon-btn" aria-label="Close" disabled={busy} onClick={onClose}>
          <Icon d={PATHS.close} size={16} />
        </button>
      )}
    </div>
  );
  return (
    <div className="overlay" ref={overlay} onMouseDown={(e) => e.target === e.currentTarget && !busy && onClose()}>
      {as === "form" ? (
        <form ref={formRef} {...props} onSubmit={onSubmit}>
          {head}
          {children}
        </form>
      ) : (
        <div {...props}>
          {head}
          {children}
        </div>
      )}
    </div>
  );
}
