import { useState } from "react";
import { Copy, Download, Check } from "lucide-react";
import { Button } from "../ui";

interface TableCardProps {
  rows: string[][];
}

export function tableToCsv(rows: string[][]): string {
  return rows
    .map((row) =>
      row
        .map((field) => {
          if (field.includes(",") || field.includes('"') || field.includes("\n")) {
            return '"' + field.replace(/"/g, '""') + '"';
          }
          return field;
        })
        .join(",")
    )
    .join("\n");
}

export function TableCard({ rows }: TableCardProps) {
  const [copied, setCopied] = useState(false);

  const handleCopyCsv = () => {
    const csv = tableToCsv(rows);
    navigator.clipboard.writeText(csv).then(() => {
      setCopied(true);
      setTimeout(() => setCopied(false), 2000);
    });
  };

  const handleDownloadCsv = () => {
    const csv = tableToCsv(rows);
    const blob = new Blob([csv], { type: "text/csv;charset=utf-8" });
    const url = URL.createObjectURL(blob);
    const anchor = document.createElement("a");
    anchor.href = url;
    anchor.download = "table-data.csv";
    document.body.appendChild(anchor);
    anchor.click();
    document.body.removeChild(anchor);
    URL.revokeObjectURL(url);
  };

  if (rows.length === 0) return null;

  const [headerRow, ...bodyRows] = rows;

  return (
    <div className="tablecard">
      <table className="tablecard-table">
        {headerRow && (
          <thead>
            <tr>
              {headerRow.map((cell, ci) => (
                <th key={ci}>{cell}</th>
              ))}
            </tr>
          </thead>
        )}
        <tbody>
          {bodyRows.map((row, ri) => (
            <tr key={ri}>
              {row.map((cell, ci) => (
                <td key={ci}>{cell}</td>
              ))}
            </tr>
          ))}
        </tbody>
      </table>
      <div className="tablecard-actions">
        <Button
          type="button"
          variant="ghost"
          size="sm"
          className="tablecard-btn"
          onClick={handleCopyCsv}
        >
          {copied ? <Check size={14} /> : <Copy size={14} />}
          {copied ? "Copied!" : "Copy CSV"}
        </Button>
        <Button
          type="button"
          variant="ghost"
          size="sm"
          className="tablecard-btn"
          onClick={handleDownloadCsv}
        >
          <Download size={14} />
          Download CSV
        </Button>
      </div>
    </div>
  );
}
