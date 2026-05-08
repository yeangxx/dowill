import type { ReactNode } from "react";
import { Field as UiField, Input, Select } from "../ui";

export function Field({
  label,
  children,
}: {
  label: string;
  children: ReactNode;
}) {
  return (
    <UiField label={label} className="field">
      {children}
    </UiField>
  );
}

export function ProviderSelect({
  value,
  onChange,
}: {
  value: string;
  onChange: (v: string) => void;
}) {
  return (
    <Select value={value} onChange={(e) => onChange(e.target.value)}>
      <option value="openai-responses">openai-responses</option>
      <option value="openai-compatible">openai-compatible</option>
      <option value="anthropic">anthropic</option>
      <option value="custom-http">custom-http</option>
    </Select>
  );
}

export function ApiKeyField({
  present,
  value,
  onChange,
}: {
  present: boolean;
  value: string;
  onChange: (v: string) => void;
}) {
  return (
    <div className="api-key-row">
      <Input
        type="password"
        placeholder={present ? "(configured)" : "(not set)"}
        value={value}
        onChange={(e) => onChange(e.target.value)}
      />
    </div>
  );
}
