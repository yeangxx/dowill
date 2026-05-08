import { Button } from "./Button";
import { cx } from "./utils";

export function Tabs({
  className,
  children,
  ...props
}: React.HTMLAttributes<HTMLDivElement>) {
  return (
    <div className={cx("ui-tabs", className)} {...props}>
      {children}
    </div>
  );
}

export function TabButton({
  active,
  className,
  ...props
}: React.ButtonHTMLAttributes<HTMLButtonElement> & {
  active?: boolean;
}) {
  return (
    <Button
      type="button"
      variant="ghost"
      size="sm"
      selected={active}
      className={cx("ui-tab-button", className)}
      aria-pressed={active}
      {...props}
    />
  );
}
