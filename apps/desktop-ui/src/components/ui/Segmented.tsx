import { cx } from "./utils";

export function Segmented({
  className,
  children,
  ...props
}: React.HTMLAttributes<HTMLDivElement>) {
  return (
    <div className={cx("ui-segmented", className)} {...props}>
      {children}
    </div>
  );
}

export function SegmentedButton({
  active,
  className,
  ...props
}: React.ButtonHTMLAttributes<HTMLButtonElement> & {
  active?: boolean;
}) {
  return (
    <button
      type="button"
      className={cx("ui-segmented-button", active && "active", className)}
      aria-pressed={active}
      {...props}
    />
  );
}
