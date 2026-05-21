import {
  RunTraceInline,
  type RunTraceView,
} from "../../features/chat-runtime";
import { AgentAvatar } from "./ChatMessage";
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
      className={`content-card content-card-assistant content-card-running ${trace.active ? "is-active" : ""}`}
    >
      <div className="content-card-header">
        <AgentAvatar
          className={`content-card-agent-avatar ${trace.active ? "is-breathing" : ""}`}
        />
        <div className="content-card-header-status">
          <RunTraceInline
            trace={trace}
            progressStreamingText={progressStreamingText}
            onPermissionAction={onPermissionAction}
          />
        </div>
      </div>
      <div className="content-card-body">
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
