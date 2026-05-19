use opend_protocol::{Message, MessageRole, Session, SessionMessage};
use std::collections::HashSet;

pub(crate) fn recent_context_history(session: &Session, max_messages: usize) -> Vec<Message> {
    if session.messages.len() <= max_messages {
        return valid_context_history(&session.messages);
    }

    let start = session.messages.len().saturating_sub(max_messages);
    let mut slice = &session.messages[start..];

    // Skip leading Tool messages whose Assistant tool_call was truncated away.
    // These orphaned Tool results have no matching function_call and cause
    // a 400 error from the model provider ("No tool call found for function
    // call output with call_id ...").
    while matches!(slice.first(), Some(entry) if entry.message.role == MessageRole::Tool) {
        slice = &slice[1..];
    }

    // If the slice now starts with an Assistant message that has tool_calls,
    // some of those tool_calls may be missing their Tool result messages
    // (the results were truncated or skipped above). Remove any tool_call
    // entries whose corresponding Tool result is absent from the slice.
    //
    // Without this cleanup the API request would contain a function_call
    // item without a matching function_call_output, also a 400 error.
    if let Some(entry) = slice.first() {
        if entry.message.role == MessageRole::Assistant && !entry.message.tool_calls.is_empty() {
            let rest = &slice[1..];
            let mut filtered = entry.message.clone();
            filtered.tool_calls.retain(|call| {
                rest.iter().take(entry.message.tool_calls.len()).any(|e| {
                    e.message.role == MessageRole::Tool
                        && (e.message.engine_call_id.as_ref() == Some(&call.id)
                            || call.call_id.as_ref().is_some_and(|cid| {
                                e.message.engine_call_id.as_ref().map(|id| id.as_str())
                                    == Some(cid.as_str())
                            }))
                })
            });
            // If all tool_calls lost their results, drop the empty assistant too.
            if filtered.tool_calls.is_empty() && filtered.content.as_deref() == Some("") {
                slice = &slice[1..];
            } else {
                // Rebuild with the filtered first message.
                let mut rebuilt = Vec::with_capacity(slice.len());
                rebuilt.push(SessionMessage {
                    message: filtered,
                    timestamp: entry.timestamp,
                    metadata: entry.metadata.clone(),
                });
                rebuilt.extend(slice[1..].to_vec());
                return valid_context_history(&rebuilt);
            }
        }
    }

    valid_context_history(slice)
}

fn valid_context_history(messages: &[SessionMessage]) -> Vec<Message> {
    let mut history = Vec::new();
    let mut index = 0;
    while index < messages.len() {
        let message = messages[index].message.clone();
        if message.role == MessageRole::Assistant && !message.tool_calls.is_empty() {
            let end = index + 1 + message.tool_calls.len();
            let has_outputs = messages.get(index + 1..end).is_some_and(|items| {
                message.tool_calls.iter().all(|call| {
                    items.iter().any(|entry| {
                        entry.message.role == MessageRole::Tool
                            && (entry.message.engine_call_id.as_ref() == Some(&call.id)
                                || call.call_id.as_ref().is_some_and(|cid| {
                                    entry.message.engine_call_id.as_ref().map(|id| id.as_str())
                                        == Some(cid.as_str())
                                }))
                    })
                })
            });
            if has_outputs {
                history.push(message);
                history.extend(
                    messages[index + 1..end]
                        .iter()
                        .map(|entry| entry.message.clone()),
                );
                index = end;
                continue;
            }
            // Not all tool_calls have matching outputs.
            // Skip the assistant message AND any following Tool results that
            // belong to its tool_calls, so they don't appear as orphans.
            let dropped_tool_calls = message.tool_calls;
            index += 1;
            while index < messages.len() && messages[index].message.role == MessageRole::Tool {
                let belongs_to_dropped = dropped_tool_calls.iter().any(|call| {
                    messages[index].message.engine_call_id.as_ref() == Some(&call.id)
                        || call.call_id.as_ref().is_some_and(|cid| {
                            messages[index]
                                .message
                                .engine_call_id
                                .as_ref()
                                .map(|id| id.as_str())
                                == Some(cid.as_str())
                        })
                });
                if belongs_to_dropped {
                    index += 1;
                } else {
                    break;
                }
            }
            continue;
        }
        history.push(message);
        index += 1;
    }
    // Safety net: strip any Tool message whose engine_call_id does not
    // match any Assistant tool_call in the history.  This catches edge
    // cases such as Tool messages at the start of the history, or Tool
    // messages that appear between non-tool-call messages.
    let known_call_ids: HashSet<String> = history
        .iter()
        .filter(|m| m.role == MessageRole::Assistant)
        .flat_map(|m| m.tool_calls.iter())
        .flat_map(|call| {
            let mut ids = vec![call.id.as_str().to_owned()];
            if let Some(cid) = &call.call_id {
                ids.push(cid.clone());
            }
            ids
        })
        .collect();
    history.retain(|m| {
        if m.role != MessageRole::Tool {
            return true;
        }
        m.engine_call_id
            .as_ref()
            .map(|id| known_call_ids.contains(id.as_str()))
            .unwrap_or(false)
    });
    history
}
