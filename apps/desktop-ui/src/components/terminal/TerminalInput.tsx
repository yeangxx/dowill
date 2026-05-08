import { useState, useRef, useCallback, useEffect, useMemo } from "react";
import { t } from "../../i18n";
import type { TermCompletionItem } from "../../types";
import { isNaturalLanguage } from "./outputFormatter";
import { TerminalCompletion } from "./TerminalCompletion";
import { Input } from "../ui";

interface TerminalInputProps {
  onSubmit: (command: string) => void;
  getCompletions: (input: string) => TermCompletionItem[];
  onNlInput: (text: string) => void;
}

export function TerminalInput({
  onSubmit,
  getCompletions,
  onNlInput,
}: TerminalInputProps) {
  const [value, setValue] = useState("");
  const [compVisible, setCompVisible] = useState(false);
  const [compIndex, setCompIndex] = useState(0);
  const inputRef = useRef<HTMLInputElement>(null);

  const completions = useMemo(
    () => getCompletions(value),
    [value, getCompletions],
  );

  const isNl = useMemo(() => isNaturalLanguage(value), [value]);

  useEffect(() => {
    setCompVisible(completions.length > 0 && value.length > 0);
    setCompIndex(0);
  }, [completions, value]);

  const handleKeyDown = useCallback(
    (e: React.KeyboardEvent<HTMLInputElement>) => {
      if (e.key === "Tab" && compVisible && completions.length > 0) {
        e.preventDefault();
        setValue(completions[compIndex].text);
        setCompVisible(false);
        return;
      }
      if (e.key === "ArrowDown" && compVisible) {
        e.preventDefault();
        setCompIndex((i) => (i < completions.length - 1 ? i + 1 : 0));
        return;
      }
      if (e.key === "ArrowUp" && compVisible) {
        e.preventDefault();
        setCompIndex((i) => (i > 0 ? i - 1 : completions.length - 1));
        return;
      }
      if (e.key === "Escape") {
        setCompVisible(false);
        return;
      }
      if (e.key === "Enter" && value.trim()) {
        if (isNl) {
          onNlInput(value.trim());
        } else {
          onSubmit(value.trim());
        }
        setValue("");
        setCompVisible(false);
      }
    },
    [compVisible, completions, compIndex, value, isNl, onSubmit, onNlInput],
  );

  const handleCompletionSelect = useCallback((text: string) => {
    setValue(text);
    setCompVisible(false);
    inputRef.current?.focus();
  }, []);

  const focusInput = useCallback(() => {
    inputRef.current?.focus();
  }, []);

  return (
    <div className="term-input-row" onClick={focusInput}>
      <span className="term-input-prompt" aria-hidden="true">
        ›
      </span>
      <Input
        ref={inputRef}
        className="term-input"
        type="text"
        value={value}
        onChange={(e) => setValue(e.target.value)}
        onKeyDown={handleKeyDown}
        placeholder={isNl ? t("termNlPlaceholder") : t("termCompletionHint")}
        autoComplete="off"
        spellCheck={false}
      />
      {compVisible && (
        <TerminalCompletion
          items={completions}
          activeIndex={compIndex}
          onSelect={handleCompletionSelect}
        />
      )}
    </div>
  );
}
