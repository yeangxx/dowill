import { cx } from "./utils";

export function Card({
  className,
  children,
  ...props
}: React.HTMLAttributes<HTMLDivElement>) {
  return (
    <div className={cx("ui-card", className)} {...props}>
      {children}
    </div>
  );
}

export function Badge({
  className,
  tone = "neutral",
  children,
  ...props
}: React.HTMLAttributes<HTMLSpanElement> & {
  tone?: "neutral" | "accent" | "success" | "warning" | "danger";
}) {
  return (
    <span className={cx("ui-badge", `ui-badge-${tone}`, className)} {...props}>
      {children}
    </span>
  );
}

export function Table({
  className,
  children,
  ...props
}: React.TableHTMLAttributes<HTMLTableElement>) {
  return (
    <div className="ui-table-wrap">
      <table className={cx("ui-table", className)} {...props}>
        {children}
      </table>
    </div>
  );
}
