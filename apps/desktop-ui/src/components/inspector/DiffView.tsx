import { t } from "../../i18n";

export function DiffView({ diff }: { diff: string }) {
  return (
    <pre className="diff diff-review" aria-label={t("diff")}>
      {diff.split(/\r?\n/).map((line, index) => (
        <span
          key={`${index}-${line}`}
          className={`diff-line ${diffLineClass(line)}`}
        >
          {line || " "}
        </span>
      ))}
    </pre>
  );
}

function diffLineClass(line: string) {
  if (line.startsWith("+") && !line.startsWith("+++")) return "diff-add";
  if (line.startsWith("-") && !line.startsWith("---")) return "diff-remove";
  if (line.startsWith("@@")) return "diff-hunk";
  return "diff-context";
}
