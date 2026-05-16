import type { ComponentProps } from "react";
import { OverviewView } from "../../../components/chat/OverviewView";

type RuntimeDocumentProps = ComponentProps<typeof OverviewView>;

export function RuntimeDocument(props: RuntimeDocumentProps) {
  return (
    <section className="runtime-document" aria-label="Runtime document">
      <OverviewView {...props} />
    </section>
  );
}
