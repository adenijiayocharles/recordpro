import { forwardRef, type ButtonHTMLAttributes, type InputHTMLAttributes, type SelectHTMLAttributes } from "react";

/** One height for every button, text box and drop-down, so rows of controls line up. */
export const CONTROL_HEIGHT = 32;

type Variant = "default" | "primary" | "danger";

interface ButtonProps extends ButtonHTMLAttributes<HTMLButtonElement> {
  variant?: Variant;
}

const join = (...parts: (string | false | undefined)[]) => parts.filter(Boolean).join(" ");

/** A text button. It is a `button` type by default, so inside a form it does not submit. */
export const Button = forwardRef<HTMLButtonElement, ButtonProps>(function Button({ variant = "default", className, type = "button", ...rest }, ref) {
  return <button ref={ref} type={type} className={join("btn", variant !== "default" && variant, className)} {...rest} />;
});

/** A single-line text, number, search or password box. */
export const TextInput = forwardRef<HTMLInputElement, InputHTMLAttributes<HTMLInputElement>>(function TextInput({ className, type = "text", ...rest }, ref) {
  return <input ref={ref} type={type} className={join("ui-input", className)} {...rest} />;
});

/** A drop-down list. */
export const Select = forwardRef<HTMLSelectElement, SelectHTMLAttributes<HTMLSelectElement>>(function Select({ className, ...rest }, ref) {
  return <select ref={ref} className={join("ui-select", className)} {...rest} />;
});
