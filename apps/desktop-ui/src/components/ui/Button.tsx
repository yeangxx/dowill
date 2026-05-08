import { forwardRef } from "react";
import { cx } from "./utils";

type ButtonVariant = "primary" | "secondary" | "ghost" | "danger";
type ButtonSize = "sm" | "md" | "icon";
type ButtonAlign = "center" | "start" | "between";

export interface ButtonProps
  extends React.ButtonHTMLAttributes<HTMLButtonElement> {
  variant?: ButtonVariant;
  size?: ButtonSize;
  align?: ButtonAlign;
  fullWidth?: boolean;
  selected?: boolean;
  loading?: boolean;
}

export const Button = forwardRef<HTMLButtonElement, ButtonProps>(
  function Button(
    {
      className,
      children,
      variant = "secondary",
      size = "md",
      align = "center",
      fullWidth = false,
      selected = false,
      loading = false,
      disabled,
      ...props
    },
    ref,
  ) {
    return (
      <button
        ref={ref}
        className={cx(
          "ui-button",
          `ui-button-${variant}`,
          `ui-button-${size}`,
          `ui-button-${align}`,
          fullWidth && "ui-button-full",
          selected && "ui-button-selected",
          loading && "ui-button-loading",
          className,
        )}
        disabled={disabled || loading}
        aria-busy={loading || undefined}
        {...props}
      >
        {children}
      </button>
    );
  },
);

export type IconButtonProps = Omit<ButtonProps, "size" | "children"> & {
  children: React.ReactNode;
  size?: "md" | "sm";
};

export const IconButton = forwardRef<HTMLButtonElement, IconButtonProps>(
  function IconButton(
    { className, variant = "ghost", size = "md", children, ...props },
    ref,
  ) {
    return (
      <Button
        ref={ref}
        className={cx(
          "ui-icon-button",
          size === "sm" && "ui-icon-button-sm",
          className,
        )}
        variant={variant}
        size="icon"
        {...props}
      >
        {children}
      </Button>
    );
  },
);
