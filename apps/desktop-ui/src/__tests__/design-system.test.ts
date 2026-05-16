import { readdirSync, readFileSync, statSync } from "node:fs";
import { dirname, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const testDir = dirname(fileURLToPath(import.meta.url));
const componentsDir = resolve(testDir, "../components");
const featuresDir = resolve(testDir, "../features");
const stylesDir = resolve(testDir, "../styles");
const i18nPath = resolve(testDir, "../i18n.ts");

const rawControlAllowed = new Set([
  "components/ui/Button.tsx",
  "components/ui/Form.tsx",
  "components/ui/Segmented.tsx",
]);
const rawControlPattern = /<(button|input|textarea|select)\b/g;
const legacyMarkers = ["className=\"command", "className=\"icon-command", "segmented-active", "dialog-close-btn"];
const hardCodedColorPattern = /#[0-9a-fA-F]{3,8}|rgba?\(/g;
const adHocMotionPattern = /transition:\s*all|\bcubic-bezier\(|\b[0-9]+ms\s+ease\b|\b0\.[0-9]+s\b|ease-in|ease-out|ease;/g;
const mojibakeMarkers = ["�", "鎿", "锟", "鐨", "闂", "瑙", "鈥", "鈫"];

type SourceFile = {
  path: string;
  text: string;
};

function walk(dir: string): string[] {
  return readdirSync(dir).flatMap((entry) => {
    const fullPath = resolve(dir, entry);
    return statSync(fullPath).isDirectory() ? walk(fullPath) : [fullPath];
  });
}

function loadSources(root: string, extension: string, prefix = ""): SourceFile[] {
  return walk(root)
    .filter((filePath) => filePath.endsWith(extension))
    .map((filePath) => ({
      path: `${prefix}${relative(root, filePath).replace(/\\/g, "/")}`,
      text: readFileSync(filePath, "utf8"),
    }));
}

function lineMatches(source: SourceFile, matcher: RegExp | string): string[] {
  return source.text
    .split(/\r?\n/)
    .flatMap((line, index) => {
      const matched = typeof matcher === "string" ? line.includes(matcher) : matcher.test(line);
      if (matcher instanceof RegExp) {
        matcher.lastIndex = 0;
      }
      return matched ? [`${source.path}:${index + 1}`] : [];
    });
}

describe("design system boundaries", () => {
  const components = [
    ...loadSources(componentsDir, ".tsx", "components/"),
    ...loadSources(featuresDir, ".tsx", "features/"),
  ];
  const styles = loadSources(stylesDir, ".css");

  it("keeps raw interactive controls inside ui primitives", () => {
    const offenders = components
      .filter((component) => !rawControlAllowed.has(component.path))
      .flatMap((component) => lineMatches(component, rawControlPattern));

    expect(offenders).toEqual([]);
  });

  it("keeps legacy ad hoc control classes out of component markup", () => {
    const offenders = components.flatMap((component) =>
      legacyMarkers.flatMap((marker) => lineMatches(component, marker)),
    );

    expect(offenders).toEqual([]);
  });

  it("keeps hard-coded colors centralized in tokens", () => {
    const offenders = styles
      .filter((style) => style.path !== "tokens.css")
      .flatMap((style) => lineMatches(style, hardCodedColorPattern));

    expect(offenders).toEqual([]);
  });

  it("keeps motion timing and easing centralized in tokens", () => {
    const offenders = styles
      .filter((style) => style.path !== "tokens.css")
      .flatMap((style) => lineMatches(style, adHocMotionPattern));

    expect(offenders).toEqual([]);
  });

  it("rejects mojibake in localized copy", () => {
    const text = readFileSync(i18nPath, "utf8");
    const offenders = mojibakeMarkers.filter((marker) => text.includes(marker));

    expect(offenders).toEqual([]);
  });

  it("keeps topbar overflow visible so popovers can open", () => {
    const baseCss = styles.find((style) => style.path === "base.css")?.text ?? "";

    expect(baseCss).toContain(".topbar-tools");
    expect(baseCss).not.toMatch(/\.topbar-tools\s*\{[^}]*overflow:\s*hidden/s);
  });
});
