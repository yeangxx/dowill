use serde::{Deserialize, Serialize};

use crate::ToolCallId;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MessageRole {
    System,
    User,
    Assistant,
    Tool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolCallInfo {
    pub id: ToolCallId,
    /// The call_id used to correlate function_call with function_call_output.
    /// For OpenAI Responses API, this is separate from the item id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub call_id: Option<String>,
    pub name: String,
    pub arguments: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MessageAttachmentKind {
    Text,
    Image,
    Binary,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageAttachment {
    pub id: String,
    pub name: String,
    pub mime_type: String,
    pub kind: MessageAttachmentKind,
    pub size: u64,
    pub sha256: String,
    /// Path relative to the session store root.
    pub storage_path: String,
    /// Runtime-only absolute path used after staging or session loading.
    #[serde(skip)]
    pub local_path: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Message {
    pub role: MessageRole,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    /// Provider reasoning state that some OpenAI-compatible thinking models
    /// require on follow-up requests.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_content: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<MessageAttachment>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tool_calls: Vec<ToolCallInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine_call_id: Option<ToolCallId>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn message_deserializes_legacy_without_attachments() {
        let message: Message = serde_json::from_value(json!({
            "role": "user",
            "content": "hello"
        }))
        .unwrap();

        assert_eq!(message.role, MessageRole::User);
        assert_eq!(message.content.as_deref(), Some("hello"));
        assert!(message.reasoning_content.is_none());
        assert!(message.attachments.is_empty());
    }

    #[test]
    fn message_skips_empty_attachments_when_serializing() {
        let value = serde_json::to_value(Message {
            role: MessageRole::User,
            content: Some("hello".to_owned()),
            reasoning_content: None,
            attachments: Vec::new(),
            tool_calls: Vec::new(),
            engine_call_id: None,
        })
        .unwrap();

        assert!(value.get("attachments").is_none());
        assert!(value.get("reasoning_content").is_none());
    }

    #[test]
    fn assistant_message_round_trips_reasoning_content() {
        let value = serde_json::to_value(Message {
            role: MessageRole::Assistant,
            content: Some("answer".to_owned()),
            reasoning_content: Some("thinking state".to_owned()),
            attachments: Vec::new(),
            tool_calls: Vec::new(),
            engine_call_id: None,
        })
        .unwrap();

        assert_eq!(value["reasoning_content"], "thinking state");

        let decoded: Message = serde_json::from_value(value).unwrap();
        assert_eq!(decoded.reasoning_content.as_deref(), Some("thinking state"));
    }

    #[test]
    fn attachment_message_round_trips_metadata_without_local_path() {
        let message = Message {
            role: MessageRole::User,
            content: Some("see attached".to_owned()),
            reasoning_content: None,
            attachments: vec![MessageAttachment {
                id: "att-1".to_owned(),
                name: "photo.png".to_owned(),
                mime_type: "image/png".to_owned(),
                kind: MessageAttachmentKind::Image,
                size: 3,
                sha256: "abc123".to_owned(),
                storage_path: "attachments/session/att-1/photo.png".to_owned(),
                local_path: Some("C:/tmp/photo.png".to_owned()),
            }],
            tool_calls: Vec::new(),
            engine_call_id: None,
        };

        let encoded = serde_json::to_string(&message).unwrap();
        assert!(!encoded.contains("local_path"));

        let decoded: Message = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded.attachments.len(), 1);
        assert_eq!(decoded.attachments[0].kind, MessageAttachmentKind::Image);
        assert_eq!(
            decoded.attachments[0].storage_path,
            "attachments/session/att-1/photo.png"
        );
        assert!(decoded.attachments[0].local_path.is_none());
    }
}
