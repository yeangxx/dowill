import {
  RunTraceInline,
  type RunTraceView,
} from "../../features/chat-runtime";
import { StreamingText } from "./StreamingText";

export function RunLiveCard({
  trace,
  progressStreamingText,
  answerStreamingText,
  onPermissionAction,
}: {
  trace: RunTraceView;
  progressStreamingText?: string;
  answerStreamingText?: string;
  onPermissionAction?: (
    requestId: string,
    allow: boolean,
    alwaysAllowSession: boolean,
  ) => void;
}) {
  return (
    <article
      className={`content-card content-card-assistant content-card-running content-card-transcript ${trace.active ? "is-active" : ""}`}
    >
      <div className="content-card-body">
        <RunTraceInline
          trace={trace}
          progressStreamingText={progressStreamingText}
          onPermissionAction={onPermissionAction}
        />
        <RunStreamingAnswer text={answerStreamingText ?? ""} />
      </div>
    </article>
  );
}

export function RunStreamingAnswer({ text }: { text: string }) {
  if (!text) return null;
  return (
    <div className="run-streaming-answer content-card-streaming">
      <StreamingText text={text} />
    </div>
  );
}
