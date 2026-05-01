import type React from "react";

export function Panel({
  title,
  className = "",
  children,
}: {
  title: string;
  className?: string;
  children: React.ReactNode;
}) {
  return (
    <section className={["panel", className].filter(Boolean).join(" ")}>
      <h2 className="section-title">{title}</h2>
      {children}
    </section>
  );
}

export function List<T>({
  items,
  empty,
  render,
}: {
  items: T[];
  empty: string;
  render: (item: T) => React.ReactNode;
}) {
  if (items.length === 0) return <div className="muted">{empty}</div>;
  return <div className="list">{items.map(render)}</div>;
}

