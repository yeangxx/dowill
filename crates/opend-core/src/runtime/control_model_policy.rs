use opend_model::{ModelError, ModelResult};

pub(crate) enum ControlModelPolicyDecision<T> {
    Value(T),
    Cancelled,
    ProviderFailure(ModelError),
}

pub(crate) fn classify_control_model_result<T>(
    result: ModelResult<T>,
) -> ControlModelPolicyDecision<T> {
    match result {
        Ok(value) => ControlModelPolicyDecision::Value(value),
        Err(ModelError::Cancelled) => ControlModelPolicyDecision::Cancelled,
        Err(error) => ControlModelPolicyDecision::ProviderFailure(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_cancelled_control_model_call_separately() {
        assert!(matches!(
            classify_control_model_result::<()>(Err(ModelError::Cancelled)),
            ControlModelPolicyDecision::Cancelled
        ));
    }

    #[test]
    fn classifies_provider_failure_without_fallback_value() {
        assert!(matches!(
            classify_control_model_result::<()>(Err(ModelError::Provider("offline".to_owned()))),
            ControlModelPolicyDecision::ProviderFailure(ModelError::Provider(message))
                if message == "offline"
        ));
    }

    #[test]
    fn preserves_success_value() {
        assert!(matches!(
            classify_control_model_result(Ok::<_, ModelError>("plan")),
            ControlModelPolicyDecision::Value("plan")
        ));
    }
}
