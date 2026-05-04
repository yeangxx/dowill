use super::*;

pub(super) struct DesktopPermissionEngine {
    pub(super) mode: Mutex<PermissionMode>,
    pub(super) authorization_level: Mutex<AuthorizationLevel>,
    pub(super) auto_allow: Mutex<HashSet<String>>,
    pub(super) rules: Mutex<Vec<PermissionRule>>,
    pub(super) pending: Mutex<HashMap<String, PendingPermission>>,
    pub(super) early_responses: Mutex<HashMap<String, PermissionResponse>>,
    pub(super) session_allow: Mutex<HashSet<String>>,
}

pub(super) struct PendingPermission {
    pub(super) request: PermissionRequest,
    pub(super) sender: oneshot::Sender<PermissionResolution>,
}

#[derive(Clone, Copy)]
pub(super) struct PermissionResponse {
    pub(super) allow: bool,
    pub(super) always_allow_session: bool,
}

impl DesktopPermissionEngine {
    pub(super) fn new(
        mode: PermissionMode,
        authorization_level: AuthorizationLevel,
        auto_allow: Vec<String>,
        rules: Vec<PermissionRule>,
    ) -> Self {
        Self {
            mode: Mutex::new(mode),
            authorization_level: Mutex::new(authorization_level),
            auto_allow: Mutex::new(auto_allow.into_iter().collect()),
            rules: Mutex::new(rules),
            pending: Mutex::new(HashMap::new()),
            early_responses: Mutex::new(HashMap::new()),
            session_allow: Mutex::new(HashSet::new()),
        }
    }

    pub(super) fn set_policy(
        &self,
        mode: PermissionMode,
        auto_allow: Vec<String>,
        rules: Vec<PermissionRule>,
    ) {
        *self.mode.lock().unwrap() = mode;
        *self.auto_allow.lock().unwrap() = auto_allow.into_iter().collect();
        *self.rules.lock().unwrap() = rules;
        self.clear_session_allow();
    }

    pub(super) fn set_authorization_level(&self, level: AuthorizationLevel) {
        *self.authorization_level.lock().unwrap() = level;
        self.clear_session_allow();
    }

    pub(super) fn clear_session_allow(&self) {
        self.session_allow.lock().unwrap().clear();
    }

    pub(super) fn respond(
        &self,
        request_id: &str,
        allow: bool,
        always_allow_session: bool,
    ) -> Result<()> {
        let response = PermissionResponse {
            allow,
            always_allow_session,
        };
        if let Some(pending) = self.pending.lock().unwrap().remove(request_id) {
            self.resolve_pending(pending, response);
        } else {
            self.early_responses
                .lock()
                .unwrap()
                .insert(request_id.to_owned(), response);
        }
        Ok(())
    }

    pub(super) fn take_early_response(&self, request_id: &str) -> Option<PermissionResponse> {
        self.early_responses.lock().unwrap().remove(request_id)
    }

    pub(super) fn resolve_pending(&self, pending: PendingPermission, response: PermissionResponse) {
        let resolution = self.resolution_from_response(&pending.request, response);
        let _ = pending.sender.send(resolution);
    }

    pub(super) fn resolution_from_response(
        &self,
        request: &PermissionRequest,
        response: PermissionResponse,
    ) -> PermissionResolution {
        if response.allow && response.always_allow_session {
            self.session_allow
                .lock()
                .unwrap()
                .insert(permission_key(request));
        }
        if response.allow {
            PermissionResolution::allow()
                .with_scope(if response.always_allow_session {
                    PermissionRuleScope::Session
                } else {
                    PermissionRuleScope::Once
                })
                .with_reason(if response.always_allow_session {
                    "allowed for this session"
                } else {
                    "allowed once"
                })
        } else {
            PermissionResolution::deny()
                .with_scope(PermissionRuleScope::Once)
                .with_reason("denied from permission panel")
        }
    }

    pub(super) fn deny_all_pending(&self) {
        self.early_responses.lock().unwrap().clear();
        let pending = std::mem::take(&mut *self.pending.lock().unwrap());
        for (_, pending) in pending {
            let _ = pending
                .sender
                .send(PermissionResolution::deny().with_reason("generation stopped"));
        }
    }
}

#[async_trait::async_trait]
impl PermissionEngine for DesktopPermissionEngine {
    fn needs_user_prompt(&self, request: &PermissionRequest) -> bool {
        let mode = *self.mode.lock().unwrap();
        let authorization_level = *self.authorization_level.lock().unwrap();
        // Full authorization: never need a user prompt.
        if authorization_level == AuthorizationLevel::Full {
            return false;
        }
        // A matching permission rule auto-resolves the request without a prompt.
        if evaluate_permission_rules(request, &self.rules.lock().unwrap(), chrono::Utc::now())
            .is_some()
        {
            return false;
        }
        // In Strict mode, skip mode-based auto-approve — everything needs a prompt
        // unless already covered by rules, auto-allow, or session-allow below.
        if authorization_level != AuthorizationLevel::Strict {
            // Operations that the current mode auto-approves never need a prompt.
            match mode {
                PermissionMode::Auto if !request.dangerous => return false,
                PermissionMode::Plan if request.risk == PermissionRisk::Read => return false,
                _ => {}
            }
        }
        // Non-dangerous tools in the auto-allow list are approved without a prompt.
        if !request.dangerous
            && self
                .auto_allow
                .lock()
                .unwrap()
                .contains(&tool_name(request))
        {
            return false;
        }
        // Session-allowed keys never need a prompt.
        if self
            .session_allow
            .lock()
            .unwrap()
            .contains(&permission_key(request))
        {
            return false;
        }
        // A pre-answered early response is already in the queue — no prompt needed.
        if self
            .early_responses
            .lock()
            .unwrap()
            .contains_key(request.id.as_str())
        {
            return false;
        }
        true
    }

    async fn check(&self, mut request: PermissionRequest) -> PermissionResolution {
        let mode = *self.mode.lock().unwrap();
        let authorization_level = *self.authorization_level.lock().unwrap();
        request.mode = mode;
        // Explicit permission rules take highest priority.
        if let Some(matched) =
            evaluate_permission_rules(&request, &self.rules.lock().unwrap(), chrono::Utc::now())
        {
            return PermissionResolution::new(matched.decision)
                .with_scope(matched.scope)
                .with_matched_rule(matched.rule_id.clone())
                .with_reason(format!("matched permission rule {}", matched.rule_id));
        }
        // Full authorization: auto-approve everything.
        if authorization_level == AuthorizationLevel::Full {
            return PermissionResolution::allow()
                .with_scope(PermissionRuleScope::Global)
                .with_reason("allowed by full authorization");
        }
        // Auto-approve operations that the current mode considers safe.
        // Nothing is ever auto-denied here — only auto-approved or forwarded to the user.
        // In Strict mode, skip mode-based auto-approve.
        if authorization_level != AuthorizationLevel::Strict {
            match mode {
                PermissionMode::Auto if !request.dangerous => {
                    return PermissionResolution::allow()
                        .with_scope(PermissionRuleScope::Global)
                        .with_reason("allowed by auto mode");
                }
                PermissionMode::Plan if request.risk == PermissionRisk::Read => {
                    return PermissionResolution::allow()
                        .with_scope(PermissionRuleScope::Global)
                        .with_reason("allowed by plan mode for read-only requests");
                }
                _ => {}
            }
        }
        // All remaining operations — dangerous in Auto, non-read in Plan, everything in Ask —
        // require an explicit user decision. Check fast-path caches before blocking.
        //
        // Non-dangerous tools in the auto-allow list are approved without a prompt.
        if !request.dangerous
            && self
                .auto_allow
                .lock()
                .unwrap()
                .contains(&tool_name(&request))
        {
            return PermissionResolution::allow()
                .with_scope(PermissionRuleScope::Global)
                .with_reason("allowed by configured auto-allow tool list");
        }
        // Session-allowed key — user already said “always allow this session”.
        let key = permission_key(&request);
        if self.session_allow.lock().unwrap().contains(&key) {
            return PermissionResolution::allow()
                .with_scope(PermissionRuleScope::Session)
                .with_reason("allowed by session permission");
        }
        let id = request.id.as_str().to_owned();
        // Early response — frontend answered before the backend started waiting.
        if let Some(response) = self.take_early_response(&id) {
            return self.resolution_from_response(&request, response);
        }
        // Block waiting for the user to respond in the UI.
        let (sender, receiver) = oneshot::channel();
        self.pending.lock().unwrap().insert(
            id.clone(),
            PendingPermission {
                request: request.clone(),
                sender,
            },
        );
        // Re-check for a race between inserting and the frontend responding.
        if let Some(response) = self.take_early_response(&id) {
            if let Some(pending) = self.pending.lock().unwrap().remove(&id) {
                self.resolve_pending(pending, response);
            }
        }
        match tokio::time::timeout(PERMISSION_REQUEST_TIMEOUT, receiver).await {
            Ok(Ok(resolution)) => resolution,
            Ok(Err(_)) => PermissionResolution::deny().with_reason("permission request cancelled"),
            Err(_) => {
                self.pending.lock().unwrap().remove(&id);
                PermissionResolution::deny().with_reason("permission request timed out")
            }
        }
    }
}

pub(super) fn permission_key(request: &PermissionRequest) -> String {
    request
        .context
        .get("permission_key")
        .and_then(serde_json::Value::as_str)
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| format!("{:?}:{}", request.risk, action_summary(&request.action)))
}

pub(super) fn tool_name(request: &PermissionRequest) -> String {
    request
        .context
        .get("tool_name")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_owned()
}
