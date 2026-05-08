import { useState, useCallback } from "react";
import { Copy, Check, RefreshCw, ArrowDown } from "lucide-react";
import { Button } from "../ui";

interface CopyButtonProps {
  text: string;
  className?: string;
  label?: string;
}

export function CopyButton({ text, className, label = "Copy" }: CopyButtonProps) {
  const [copied, setCopied] = useState(false);

  const handleCopy = useCallback(async () => {
    await navigator.clipboard.writeText(text);
    setCopied(true);
    setTimeout(() => setCopied(false), 2000);
  }, [text]);

  return (
    <Button
      type="button"
      variant="ghost"
      size="sm"
      className={`message-action-btn${className ? ` ${className}` : ""}`}
      onClick={handleCopy}
    >
      {copied ? <Check size={14} /> : <Copy size={14} />}
      {copied ? "Copied!" : label}
    </Button>
  );
}

interface MessageActionsProps {
  content: string;
  onRegenerate?: () => void;
  onContinue?: () => void;
}

export function MessageActions({ content, onRegenerate, onContinue }: MessageActionsProps) {
  return (
    <div className="message-actions">
      <CopyButton text={content} />
      {onRegenerate && (
        <Button
          type="button"
          variant="ghost"
          size="sm"
          className="message-action-btn"
          onClick={onRegenerate}
        >
          <RefreshCw size={14} />
          Regenerate
        </Button>
      )}
      {onContinue && (
        <Button
          type="button"
          variant="ghost"
          size="sm"
          className="message-action-btn"
          onClick={onContinue}
        >
          <ArrowDown size={14} />
          Continue
        </Button>
      )}
    </div>
  );
}
