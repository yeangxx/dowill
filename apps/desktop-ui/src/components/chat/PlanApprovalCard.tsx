import { Fragment, useEffect, useMemo, useRef, useState } from "react";
import { ChevronLeft, ChevronRight } from "lucide-react";
import { t } from "../../i18n";
import { planCardCanApprove, planCardCanSubmitClarification } from "../../planCardState";
import {
  planStatusLabel,
  planStepMeta,
  planToolGroupLabel,
} from "../../planCardPresentation";
import type {
  PlanActionRef,
  PlanCardView,
  PlanClarificationResponseItem,
  TaskPlanClarification,
} from "../../types";
import { Button, IconButton, Textarea } from "../ui";
import { AgentAvatar } from "./ChatMessage";

export function PlanApprovalCard({
  planCard,
  busy,
  runInProgress,
  onApprovePlan,
  onPlanClarification,
  onRetryFailedStep,
}: {
  planCard: PlanCardView;
  busy: boolean;
  runInProgress: boolean;
  onApprovePlan?: (planRef: PlanActionRef) => void;
  onPlanClarification?: (
    planRef: PlanActionRef,
    response: string,
    responses?: PlanClarificationResponseItem[],
    options?: { allowEmpty?: boolean },
  ) => void | Promise<void>;
  onRetryFailedStep?: (planRef: PlanActionRef, stepId: string) => void;
}) {
  const clarification = planCard.clarification;
  const canApprove = planCardCanApprove(planCard);
  const approveActionRef = canApprove ? planCard.actionRef : undefined;
  const failedStep = planCard.actionable && planCard.status === "failed"
    ? planCard.steps.find((step) => step.status === "failed" && step.step_id)
    : undefined;
  const retryStepId = failedStep?.step_id;
  const retryActionRef = retryStepId ? planCard.actionRef : undefined;
  const canClarify =
    planCardCanSubmitClarification(planCard);
  const clarificationActionRef =
    canClarify && clarification?.id
      ? {
          ...planCard.actionRef,
          clarificationId: clarification.id,
        }
      : undefined;
  return (
    <article className="content-card content-card-assistant content-card-plan plan-approval-card">
      <div className="content-card-header">
        <AgentAvatar className="content-card-agent-avatar" />
        <span className="content-card-agent-name">{t("plan")}</span>
      </div>
      <div className="content-card-body">
        <div className="plan-approval-header">
          <span>{planStatusLabel(planCard.status)}</span>
          <strong>{planCard.summary ?? planCard.goal}</strong>
        </div>
        <div className="plan-approval-goal">
          <span>{t("planGoal")}</span>
          <strong>{planCard.goal}</strong>
        </div>
        {planCard.steps.length > 0 ? (
          <ol className="plan-approval-steps">
            {planCard.steps.map((step) => (
              <li
                key={step.step_id ?? step.id}
                className={`plan-approval-step ${step.status}`}
              >
                <div className="plan-approval-step-main">
                  <strong>{step.title}</strong>
                  <span>{planStepMeta(step)}</span>
                </div>
                <PlanStepDetailList step={step} />
              </li>
            ))}
          </ol>
        ) : (
          <div className="muted">{t("noPlan")}</div>
        )}
        {planCard.submittedClarification ? (
          <PlanClarificationSubmittedReview
            submitted={planCard.submittedClarification}
          />
        ) : clarification ? (
          <PlanClarificationReview
            key={`${planCard.key}:${clarification.id ?? "clarification"}`}
            clarification={clarification}
            busy={busy}
            runInProgress={runInProgress}
            canClarify={canClarify}
            onSubmit={(response, responses) =>
              clarificationActionRef
                ? onPlanClarification?.(
                    clarificationActionRef,
                    response,
                    responses,
                    { allowEmpty: clarification.submit_mode === "optional" },
                  )
                : undefined
            }
          />
        ) : null}
        {planCard.staleReason ? (
          <p className="plan-progress-stale">{planCard.staleReason}</p>
        ) : null}
        {approveActionRef ? (
          <div className="inline-plan-actions">
            <Button
              type="button"
              variant="primary"
              disabled={busy || runInProgress}
              onClick={() => onApprovePlan?.(approveActionRef)}
            >
              {t("approvePlan")}
            </Button>
          </div>
        ) : null}
        {retryActionRef && retryStepId ? (
          <div className="inline-plan-actions">
            <Button
              type="button"
              variant="primary"
              disabled={busy || runInProgress}
              onClick={() => onRetryFailedStep?.(retryActionRef, retryStepId)}
            >
              {t("fixIssues")}
            </Button>
          </div>
        ) : null}
      </div>
    </article>
  );
}

function PlanClarificationReview({
  clarification,
  busy,
  runInProgress,
  canClarify,
  onSubmit,
}: {
  clarification: TaskPlanClarification;
  busy: boolean;
  runInProgress: boolean;
  canClarify: boolean;
  onSubmit: (
    response: string,
    responses: PlanClarificationResponseItem[],
  ) => void | Promise<void>;
}) {
  const items = useMemo(
    () => clarificationItems(clarification),
    [clarification],
  );
  const [activeIndex, setActiveIndex] = useState(0);
  const [responses, setResponses] = useState<Record<string, string>>({});
  const [reviewing, setReviewing] = useState(false);
  const [submitting, setSubmitting] = useState(false);
  const activeItem = items[Math.min(activeIndex, Math.max(0, items.length - 1))];
  const activeTextRef = useRef<HTMLTextAreaElement>(null);
  useEffect(() => {
    if (canClarify && !submitting && !reviewing && activeItem?.allowFreeText) {
      activeTextRef.current?.focus();
    }
  }, [activeItem, canClarify, reviewing, submitting]);
  if (!activeItem) return null;

  const activeKey = clarificationItemKey(activeItem, activeIndex);
  const activeResponse = responses[activeKey] ?? activeItem.defaultResponse ?? "";
  const canGoBack = activeIndex > 0;
  const canGoForward = activeIndex < items.length - 1;
  const submitMode = clarification.submit_mode ?? "all_required";
  const configurationReview = isConfigurationReview(clarification);
  const itemAnswer = (item: ReturnType<typeof clarificationItems>[number], index: number) =>
    (responses[clarificationItemKey(item, index)] ?? item.defaultResponse ?? "").trim();
  const answeredCount = items.filter((item, index) => itemAnswer(item, index)).length;
  const missingRequired = items.some(
    (item, index) => item.required && !itemAnswer(item, index),
  );
  const responseRequirementUnmet =
    submitMode === "all_required"
      ? missingRequired
      : submitMode === "any_one"
        ? answeredCount === 0
        : false;
  const submitDisabled =
    submitting ||
    !canClarify ||
    responseRequirementUnmet;
  const answerSummaries = clarificationAnswerSummaries(items, itemAnswer);

  function updateActiveResponse(value: string) {
    setReviewing(false);
    setResponses((current) => ({
      ...current,
      [activeKey]: value,
    }));
  }

  function editAnswer(index: number) {
    setActiveIndex(index);
    setReviewing(false);
  }

  async function submit() {
    if (submitDisabled) return;
    const responseItems = clarificationResponseItems(items, itemAnswer);
    const response = clarificationResponseText(items, itemAnswer);
    if (response || responseItems.length > 0 || submitMode === "optional") {
      setSubmitting(true);
      try {
        await onSubmit(response, responseItems);
      } finally {
        setSubmitting(false);
      }
    }
  }

  if (reviewing) {
    return (
      <section className="plan-clarification plan-clarification-card">
        <div className="plan-clarification-topline">
          <strong>
            {configurationReview
              ? t("reviewConfigurationAnswers")
              : t("reviewClarificationAnswers")}
          </strong>
          <span>
            {answeredCount} / {items.length}
          </span>
        </div>
        <p className="plan-clarification-note">
          {configurationReview
            ? t("configurationAnswersReady")
            : t("clarificationAnswersReady")}
        </p>
        <ClarificationAnswerList
          answers={answerSummaries}
          editable
          onEdit={editAnswer}
        />
        <div className="plan-clarification-actions">
          <Button
            type="button"
            variant="secondary"
            disabled={submitting}
            onClick={() => setReviewing(false)}
          >
            <ChevronLeft size={14} aria-hidden="true" />
            {t("previous")}
          </Button>
          <Button
            type="button"
            variant="primary"
            disabled={submitDisabled}
            onClick={() => void submit()}
          >
            {configurationReview ? t("submitConfiguration") : t("submitClarification")}
          </Button>
        </div>
      </section>
    );
  }

  return (
    <section className="plan-clarification plan-clarification-card">
      <div className="plan-clarification-topline">
        <strong>{activeItem.question}</strong>
        <span>
          {activeIndex + 1} / {items.length}
        </span>
      </div>
      {items.length > 1 ? (
        <div className="plan-clarification-progress" aria-label={t("steps")}>
          {items.map((item, index) => {
            const completed = Boolean(itemAnswer(item, index));
            return (
              <IconButton
                key={clarificationItemKey(item, index)}
                type="button"
                size="sm"
                variant="ghost"
                className={`plan-clarification-progress-dot ${index === activeIndex ? "active" : ""} ${completed ? "complete" : ""}`}
                aria-label={`${index + 1}. ${item.question}`}
                aria-current={index === activeIndex ? "step" : undefined}
                onClick={() => {
                  setActiveIndex(index);
                  setReviewing(false);
                }}
                disabled={submitting}
              >
                <span className="plan-clarification-progress-dot-inner" aria-hidden="true" />
              </IconButton>
            );
          })}
        </div>
      ) : null}
      {activeItem.options.length > 0 ? (
        <div className="plan-clarification-options">
          {activeItem.options.map((option) => {
            const selected = activeResponse.trim() === option.response_text.trim();
            return (
              <Button
                key={`${option.label}:${option.response_text}`}
                type="button"
                variant={selected ? "primary" : "secondary"}
                disabled={submitting || !canClarify}
                onClick={() => updateActiveResponse(option.response_text)}
              >
                {option.label}
              </Button>
            );
          })}
        </div>
      ) : null}
      {activeItem.allowFreeText ? (
        <Textarea
          ref={activeTextRef}
          aria-label={activeItem.question}
          value={activeResponse}
          onChange={(event) => updateActiveResponse(event.target.value)}
          rows={3}
          disabled={submitting || !canClarify}
          placeholder={
            configurationReview
              ? t("configurationFreeTextPlaceholder")
              : t("clarificationFreeTextPlaceholder")
          }
        />
      ) : null}
      <div className="plan-clarification-actions">
        <Button
          type="button"
          variant="secondary"
          disabled={!canGoBack || submitting}
          onClick={() => setActiveIndex((current) => Math.max(0, current - 1))}
        >
          <ChevronLeft size={14} aria-hidden="true" />
          {t("previous")}
        </Button>
        {canGoForward ? (
          <Button
            type="button"
            variant="secondary"
            disabled={!canGoForward || submitting}
            onClick={() =>
              setActiveIndex((current) => Math.min(items.length - 1, current + 1))
            }
          >
            {t("next")}
            <ChevronRight size={14} aria-hidden="true" />
          </Button>
        ) : (
          <Button
            type="button"
            variant="primary"
            disabled={submitDisabled}
            onClick={() => (items.length > 1 ? setReviewing(true) : void submit())}
          >
            {items.length > 1
              ? configurationReview
                ? t("reviewConfigurationAnswers")
                : t("reviewClarificationAnswers")
              : configurationReview
                ? t("submitConfiguration")
                : t("submitClarification")}
          </Button>
        )}
      </div>
    </section>
  );
}

type ClarificationItemView = ReturnType<typeof clarificationItems>[number];

interface ClarificationAnswerSummary {
  key: string;
  question: string;
  answer: string;
  itemIndex?: number;
}

function PlanClarificationSubmittedReview({
  submitted,
}: {
  submitted: NonNullable<PlanCardView["submittedClarification"]>;
}) {
  const answers = submittedClarificationAnswerSummaries(submitted);
  const configurationReview = submitted.clarification
    ? isConfigurationReview(submitted.clarification)
    : false;
  return (
    <section className="plan-clarification plan-clarification-card plan-clarification-submitted">
      <div className="plan-clarification-topline">
        <strong>
          {configurationReview
            ? t("submittedConfigurationAnswers")
            : t("submittedClarificationAnswers")}
        </strong>
        <span>{answers.length}</span>
      </div>
      <p className="plan-clarification-note">
        {configurationReview
          ? t("configurationAnswerRecorded")
          : t("clarificationAnswerRecorded")}
      </p>
      <ClarificationAnswerList answers={answers} />
    </section>
  );
}

function isConfigurationReview(clarification: TaskPlanClarification) {
  return clarification.kind === "review" && clarification.submit_mode === "optional";
}

function ClarificationAnswerList({
  answers,
  editable = false,
  onEdit,
}: {
  answers: ClarificationAnswerSummary[];
  editable?: boolean;
  onEdit?: (index: number) => void;
}) {
  if (answers.length === 0) {
    return <p className="muted">{t("empty")}</p>;
  }
  return (
    <div className="plan-clarification-answer-list">
      {answers.map((answer, index) => (
        <div key={answer.key} className="plan-clarification-answer">
          <div>
            <strong>{answer.question}</strong>
            <p>{answer.answer}</p>
          </div>
          {editable && answer.itemIndex != null ? (
            <Button
              type="button"
              variant="secondary"
              onClick={() => onEdit?.(answer.itemIndex ?? index)}
            >
              {t("editAnswer")}
            </Button>
          ) : null}
        </div>
      ))}
    </div>
  );
}

function clarificationAnswerSummaries(
  items: ClarificationItemView[],
  itemAnswer: (item: ClarificationItemView, index: number) => string,
): ClarificationAnswerSummary[] {
  return items
    .map((item, index) => ({
      key: clarificationItemKey(item, index),
      question: item.question,
      answer: itemAnswer(item, index),
      itemIndex: index,
    }))
    .filter((item) => item.answer.trim().length > 0);
}

function submittedClarificationAnswerSummaries(
  submitted: NonNullable<PlanCardView["submittedClarification"]>,
): ClarificationAnswerSummary[] {
  const items = submitted.clarification
    ? clarificationItems(submitted.clarification)
    : [];
  const structuredAnswers = (submitted.responses ?? [])
    .map((response, index) => {
      const itemIndex = items.findIndex((item) => item.id === response.item_id);
      const item = itemIndex >= 0 ? items[itemIndex] : undefined;
      const answer = response.response_text.trim();
      return answer
        ? {
            key: response.item_id || `submitted-${index}`,
            question: item?.question ?? response.item_id,
            answer,
            itemIndex: itemIndex >= 0 ? itemIndex : undefined,
          }
        : undefined;
    })
    .filter(Boolean) as ClarificationAnswerSummary[];
  if (structuredAnswers.length > 0) return structuredAnswers;

  const response = submitted.response?.trim();
  if (!response) return [];
  if (items.length === 1) {
    return [
      {
        key: clarificationItemKey(items[0], 0),
        question: items[0].question,
        answer: response,
        itemIndex: 0,
      },
    ];
  }
  return [
    {
      key: submitted.clarificationId ?? "submitted-clarification",
      question: submitted.clarification?.question ?? t("submittedClarificationAnswers"),
      answer: response,
    },
  ];
}

function clarificationResponseItems(
  items: ClarificationItemView[],
  itemAnswer: (item: ClarificationItemView, index: number) => string,
): PlanClarificationResponseItem[] {
  return items
    .filter((item) => item.structured)
    .map((item, index) => {
      const answer = itemAnswer(item, index);
      return answer
        ? {
            item_id: item.id,
            response_text: answer,
          }
        : undefined;
    })
    .filter(Boolean) as PlanClarificationResponseItem[];
}

function clarificationResponseText(
  items: ClarificationItemView[],
  itemAnswer: (item: ClarificationItemView, index: number) => string,
) {
  return items
    .map((item, index) => {
      const answer = itemAnswer(item, index);
      if (!answer) return undefined;
      return items.length === 1
        ? answer
        : `${index + 1}. ${item.question}\n${answer}`;
    })
    .filter(Boolean)
    .join("\n\n");
}

function clarificationItems(clarification: TaskPlanClarification) {
  const hasStructuredItems =
    Array.isArray(clarification.items) && clarification.items.length > 0;
  const items = hasStructuredItems
    ? clarification.items ?? []
    : [
        {
          id: clarification.id,
          question: clarification.question,
          options: clarification.options,
          allow_free_text: clarification.allow_free_text,
        },
      ];
  return items
    .map((item, index) => ({
      id: item.id ?? `${clarification.id ?? "clarification"}-${index}`,
      question: item.question.trim(),
      options: item.options ?? [],
      allowFreeText: item.allow_free_text ?? clarification.allow_free_text ?? true,
      required: item.required ?? true,
      defaultResponse: item.default_response,
      structured: hasStructuredItems,
    }))
    .filter((item) => item.question.length > 0);
}

function clarificationItemKey(
  item: ReturnType<typeof clarificationItems>[number],
  index: number,
) {
  return item.id || `clarification-${index}`;
}

function PlanStepDetailList({ step }: { step: PlanCardView["steps"][number] }) {
  const details = [
    step.target_refs?.length
      ? [t("planStepTarget"), step.target_refs.join(", ")]
      : undefined,
    step.expected_effects?.length
      ? [t("planStepExpected"), step.expected_effects.join("; ")]
      : undefined,
    step.done_when?.length
      ? [t("planStepDoneWhen"), step.done_when.join("; ")]
      : undefined,
    step.evidence?.length
      ? [t("evidence"), step.evidence.join(", ")]
      : undefined,
    step.allowed_tool_groups?.length
      ? [t("planStepTools"), step.allowed_tool_groups.map(planToolGroupLabel).join(", ")]
      : undefined,
  ].filter(Boolean) as [string, string][];
  if (details.length === 0) return null;
  return (
    <dl className="plan-approval-step-details">
      {details.map(([label, value]) => (
        <Fragment key={label}>
          <dt>{label}</dt>
          <dd>{value}</dd>
        </Fragment>
      ))}
    </dl>
  );
}
