import { useState } from "react";
import { t } from "../../i18n";
import { api as defaultApi } from "../../ipc";
import type { ArtifactRef } from "../../types";
import { Button } from "../ui";

export function ArtifactRefActions({ refs }: { refs: ArtifactRef[] }) {
  if (refs.length === 0) return null;
  return (
    <div className="artifact-ref-actions">
      {refs.map((reference) => (
        <ArtifactRefLoader key={reference.uri} reference={reference} />
      ))}
    </div>
  );
}

function ArtifactRefLoader({ reference }: { reference: ArtifactRef }) {
  const [state, setState] = useState<{
    status: "idle" | "loading" | "loaded" | "failed";
    text: string;
  }>({ status: "idle", text: "" });

  async function load() {
    if (state.status === "loading") return;
    setState({ status: "loading", text: "" });
    try {
      const read = await defaultApi.readArtifact(
        reference.uri,
        sessionIdFromArtifactUri(reference.uri),
        0,
        1024 * 1024,
      );
      const text = decodeArtifactChunk(read.bytes_base64);
      setState({
        status: "loaded",
        text: read.eof ? text : `${text}\n... truncated ...`,
      });
    } catch {
      setState({ status: "failed", text: t("artifactLoadFailed") });
    }
  }

  return (
    <div className="artifact-ref-loader">
      <Button type="button" variant="secondary" onClick={() => void load()}>
        {state.status === "loading" ? t("loading") : t("loadArtifact")}
      </Button>
      <small>
        {[reference.mime_type, `${reference.size_bytes} bytes`, shortHash(reference.sha256)]
          .filter(Boolean)
          .join(" - ")}
      </small>
      {state.status === "loaded" || state.status === "failed" ? (
        <pre className="artifact-ref-preview">{state.text}</pre>
      ) : null}
    </div>
  );
}

function sessionIdFromArtifactUri(uri: string) {
  const rest = uri.replace(/^opend-artifact:\/\/session\//, "");
  const [sessionId] = rest.split("/");
  return sessionId || undefined;
}

function decodeArtifactChunk(base64: string) {
  const binary = atob(base64);
  const bytes = Uint8Array.from(binary, (char) => char.charCodeAt(0));
  return new TextDecoder().decode(bytes);
}

function shortHash(hash: string) {
  return hash ? hash.slice(0, 12) : "";
}
