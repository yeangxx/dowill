use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::{
    api_spec::{extract_api_spec_from_page, ApiEndpoint},
    engine::{source_id_from_url, EvidenceLocator, EvidenceRecord, WebErrorKind, WebFailure},
    parse::{truncate, WebPage},
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PricingExtractionSchema {
    pub required_fields: Vec<String>,
}

impl Default for PricingExtractionSchema {
    fn default() -> Self {
        Self {
            required_fields: vec![
                "model_name".to_owned(),
                "input_price".to_owned(),
                "output_price".to_owned(),
                "unit".to_owned(),
            ],
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApiEndpointExtractionSchema {
    pub required_fields: Vec<String>,
}

impl Default for ApiEndpointExtractionSchema {
    fn default() -> Self {
        Self {
            required_fields: vec![
                "method".to_owned(),
                "path".to_owned(),
                "auth".to_owned(),
                "error_codes".to_owned(),
                "example_request".to_owned(),
            ],
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectDiscoverySchema {
    pub required_fields: Vec<String>,
}

impl Default for ProjectDiscoverySchema {
    fn default() -> Self {
        Self {
            required_fields: vec![
                "name".to_owned(),
                "repo_url".to_owned(),
                "license".to_owned(),
                "activity".to_owned(),
            ],
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StructuredExtractionRequest {
    pub schema_id: String,
    pub strict: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StructuredExtractionResult {
    pub schema_id: String,
    pub records: Vec<Value>,
    pub field_evidence: Vec<FieldEvidence>,
    pub missing_fields: Vec<MissingField>,
    pub confidence: f64,
    pub failures: Vec<WebFailure>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FieldEvidence {
    pub record_index: usize,
    pub field: String,
    pub evidence_id: String,
    pub source_id: String,
    pub text: String,
    pub confidence: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MissingField {
    pub record_index: Option<usize>,
    pub field: String,
    pub reason: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PricingRecord {
    pub model_name: String,
    pub input_price: Option<String>,
    pub output_price: Option<String>,
    pub unit: Option<String>,
    pub currency: Option<String>,
    pub context_window: Option<String>,
    pub source_url: String,
    pub effective_date: Option<String>,
}

pub fn extract_structured(
    page: &WebPage,
    request: StructuredExtractionRequest,
) -> StructuredExtractionResult {
    match request.schema_id.as_str() {
        "pricing" | "pricing_extraction" | "PricingExtractionSchema" => {
            extract_pricing(page, request)
        }
        "api_endpoint" | "api_endpoint_extraction" | "ApiEndpointExtractionSchema" => {
            extract_api_endpoint(page, request)
        }
        other => StructuredExtractionResult {
            schema_id: other.to_owned(),
            records: Vec::new(),
            field_evidence: Vec::new(),
            missing_fields: Vec::new(),
            confidence: 0.0,
            failures: vec![WebFailure::new(
                WebErrorKind::SchemaValidationFailed,
                format!("unsupported structured extraction schema: {other}"),
            )],
        },
    }
}

fn extract_pricing(
    page: &WebPage,
    request: StructuredExtractionRequest,
) -> StructuredExtractionResult {
    let source_id = source_id_from_url(&page.final_url);
    let candidates = pricing_lines(page);
    let mut records = Vec::new();
    let mut field_evidence = Vec::new();
    let mut missing_fields = Vec::new();

    for line in candidates.into_iter().take(20) {
        let lower = line.to_ascii_lowercase();
        if !looks_like_pricing_line(&lower) {
            continue;
        }
        let model_name = infer_model_name(&line).unwrap_or_else(|| {
            page.title
                .clone()
                .unwrap_or_else(|| "unknown model".to_owned())
        });
        let prices = extract_prices(&line);
        let unit = infer_unit(&lower);
        let currency = infer_currency(&line);
        let record = PricingRecord {
            model_name: model_name.clone(),
            input_price: prices.first().cloned(),
            output_price: prices.get(1).cloned().or_else(|| prices.first().cloned()),
            unit: unit.clone(),
            currency,
            context_window: infer_context_window(&line),
            source_url: page.final_url.clone(),
            effective_date: None,
        };
        let record_index = records.len();
        records.push(json!(record));
        for (field, present) in [
            ("model_name", Some(model_name)),
            ("input_price", prices.first().cloned()),
            (
                "output_price",
                prices.get(1).cloned().or_else(|| prices.first().cloned()),
            ),
            ("unit", unit),
        ] {
            if let Some(value) = present.filter(|value| !value.trim().is_empty()) {
                let evidence_id = evidence_id(&source_id, field, record_index);
                field_evidence.push(FieldEvidence {
                    record_index,
                    field: field.to_owned(),
                    evidence_id,
                    source_id: source_id.clone(),
                    text: truncate(format!("{field}: {value}; evidence: {line}"), 500),
                    confidence: 0.75,
                });
            } else {
                missing_fields.push(MissingField {
                    record_index: Some(record_index),
                    field: field.to_owned(),
                    reason: "field was not present in the pricing evidence line".to_owned(),
                });
            }
        }
    }

    if records.is_empty() {
        for field in PricingExtractionSchema::default().required_fields {
            missing_fields.push(MissingField {
                record_index: None,
                field,
                reason: "no pricing record could be extracted from source".to_owned(),
            });
        }
    }

    let failures = if request.strict && !missing_fields.is_empty() {
        vec![WebFailure::new(
            WebErrorKind::RequiredFieldMissing,
            "strict pricing extraction is missing required fields",
        )]
    } else {
        Vec::new()
    };
    StructuredExtractionResult {
        schema_id: request.schema_id,
        confidence: if failures.is_empty() && !records.is_empty() {
            0.75
        } else {
            0.35
        },
        records,
        field_evidence,
        missing_fields,
        failures,
    }
}

fn extract_api_endpoint(
    page: &WebPage,
    request: StructuredExtractionRequest,
) -> StructuredExtractionResult {
    let source_id = source_id_from_url(&page.final_url);
    let summary = extract_api_spec_from_page(page);
    let mut records = Vec::new();
    let mut field_evidence = Vec::new();
    let mut missing_fields = Vec::new();
    for endpoint in summary.endpoints {
        let record_index = records.len();
        collect_endpoint_evidence(
            &source_id,
            record_index,
            &endpoint,
            &mut field_evidence,
            &mut missing_fields,
        );
        records.push(json!(endpoint));
    }
    if records.is_empty() {
        for field in ApiEndpointExtractionSchema::default().required_fields {
            missing_fields.push(MissingField {
                record_index: None,
                field,
                reason: "no API endpoint could be extracted from source".to_owned(),
            });
        }
    }
    let failures = if request.strict && !missing_fields.is_empty() {
        vec![WebFailure::new(
            WebErrorKind::ApiPackIncomplete,
            "strict API endpoint extraction is missing required fields",
        )]
    } else {
        Vec::new()
    };
    StructuredExtractionResult {
        schema_id: request.schema_id,
        confidence: if failures.is_empty() && !records.is_empty() {
            0.7
        } else {
            0.35
        },
        records,
        field_evidence,
        missing_fields,
        failures,
    }
}

fn collect_endpoint_evidence(
    source_id: &str,
    record_index: usize,
    endpoint: &ApiEndpoint,
    field_evidence: &mut Vec<FieldEvidence>,
    missing_fields: &mut Vec<MissingField>,
) {
    for (field, value) in [
        ("method", endpoint.method.clone()),
        ("path", endpoint.path.clone()),
        ("example_request", endpoint.example_request.clone()),
    ] {
        if let Some(value) = value.filter(|value| !value.trim().is_empty()) {
            field_evidence.push(FieldEvidence {
                record_index,
                field: field.to_owned(),
                evidence_id: evidence_id(source_id, field, record_index),
                source_id: source_id.to_owned(),
                text: truncate(value, 500),
                confidence: 0.72,
            });
        } else {
            missing_fields.push(MissingField {
                record_index: Some(record_index),
                field: field.to_owned(),
                reason: "field was not present in API evidence".to_owned(),
            });
        }
    }
}

pub fn evidence_record(
    source_id: String,
    field: &str,
    text: String,
    index: usize,
) -> EvidenceRecord {
    EvidenceRecord {
        evidence_id: evidence_id(&source_id, field, index),
        source_id,
        kind: "field".to_owned(),
        text,
        section: Some(field.to_owned()),
        locator: EvidenceLocator {
            kind: "field".to_owned(),
            value: field.to_owned(),
        },
        confidence: 0.72,
        char_range: None,
        needs_verification: false,
    }
}

fn pricing_lines(page: &WebPage) -> Vec<String> {
    if !page.tables.is_empty() {
        return page.tables.clone();
    }
    page.text.split(['\n', ';']).map(str::to_owned).collect()
}

fn looks_like_pricing_line(lower: &str) -> bool {
    (lower.contains("price")
        || lower.contains("pricing")
        || lower.contains("input")
        || lower.contains("output")
        || lower.contains("token")
        || lower.contains('$')
        || lower.contains("usd")
        || lower.contains("价格")
        || lower.contains("计费"))
        && (lower.contains('$')
            || lower.contains("usd")
            || lower.contains("¥")
            || lower.contains("token")
            || lower.contains("million")
            || lower.contains("千"))
}

fn infer_model_name(line: &str) -> Option<String> {
    let line = line.trim();
    if line.is_empty() {
        return None;
    }
    let before_price = line
        .split(['$', '¥'])
        .next()
        .unwrap_or(line)
        .split_whitespace()
        .take(6)
        .collect::<Vec<_>>()
        .join(" ");
    (!before_price.trim().is_empty()).then_some(before_price)
}

fn extract_prices(line: &str) -> Vec<String> {
    let Ok(regex) = regex::Regex::new(
        r#"(?i)(?:[$¥]\s*)?\d+(?:\.\d+)?\s*(?:usd|rmb|cny|/?m|per\s+million|/1m|/千)?|free"#,
    ) else {
        return Vec::new();
    };
    regex
        .find_iter(line)
        .map(|value| value.as_str().trim().to_owned())
        .filter(|value| !value.is_empty())
        .collect()
}

fn infer_unit(lower: &str) -> Option<String> {
    if lower.contains("1m") || lower.contains("million") {
        Some("per_1m_tokens".to_owned())
    } else if lower.contains("token") {
        Some("tokens".to_owned())
    } else if lower.contains("千") {
        Some("per_1k_tokens".to_owned())
    } else {
        None
    }
}

fn infer_currency(line: &str) -> Option<String> {
    let lower = line.to_ascii_lowercase();
    if line.contains('$') || lower.contains("usd") {
        Some("USD".to_owned())
    } else if line.contains('¥') || lower.contains("cny") || lower.contains("rmb") {
        Some("CNY".to_owned())
    } else {
        None
    }
}

fn infer_context_window(line: &str) -> Option<String> {
    let Ok(regex) = regex::Regex::new(r#"(?i)\b\d+\s*(?:k|m)\s*(?:context|tokens?)\b"#) else {
        return None;
    };
    regex.find(line).map(|value| value.as_str().to_owned())
}

fn evidence_id(source_id: &str, field: &str, index: usize) -> String {
    format!("{source_id}#field:{field}:{index}")
}
