import { cx } from "./utils";

export function Tooltip({
  label,
  className,
  children,
}: {
  label: string;
  className?: string;
  children: React.ReactNode;
}) {
  return (
    <span className={cx("ui-tooltip", className)} data-tooltip={label}>
      {children}
    </span>
  );
}
