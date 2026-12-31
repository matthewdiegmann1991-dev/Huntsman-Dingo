#![forbid(unsafe_code)]
#![cfg_attr(test, allow(clippy::unwrap_used))]
//! Offline, bounded JSON entry point for evidence assessment and investigation planning.
use huntsman_dingo::{evidence_corroboration, investigation_dag};
use ring::digest::{SHA256, digest};
use serde::Deserialize;
use serde_json::{Value, json};
use std::io::{self, Read};
use std::process::ExitCode;

const MAX_INPUT_BYTES: u64 = 1_048_576;
const MAX_TASKS: usize = 256;
const MAX_BUDGET: u64 = 1_000_000;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ClaimInput {
    subject: String,
    predicate: String,
    value: String,
    origin: String,
    verified: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TaskInput {
    id: String,
    dependencies: Vec<String>,
    authorised: bool,
    cost_units: u32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PlanInput {
    tasks: Vec<TaskInput>,
    budget: u64,
}

fn evaluate(mode: &str, input: &[u8]) -> Result<Value, String> {
    let input_sha256 = digest(&SHA256, input)
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    match mode {
        "corroborate" => {
            let claims: Vec<ClaimInput> =
                serde_json::from_slice(input).map_err(|e| e.to_string())?;
            if claims.len() > evidence_corroboration::MAX_CLAIMS {
                return Err("too many claims".into());
            }
            let borrowed: Vec<_> = claims
                .iter()
                .map(|c| evidence_corroboration::Claim {
                    subject: &c.subject,
                    predicate: &c.predicate,
                    value: &c.value,
                    origin: &c.origin,
                    verified: c.verified,
                })
                .collect();
            let results = evidence_corroboration::assess(&borrowed).map_err(str::to_owned)?;
            Ok(json!({
                "schema": "huntsman-evidence-assessment-v1",
                "network_action": false,
                "input_sha256": input_sha256,
                "input_bytes": input.len(),
                "input_digest_algorithm": "sha256",
                "verification_is_caller_asserted": true,
                "assessments": results.iter().map(|a| json!({
                    "subject": a.subject,
                    "predicate": a.predicate,
                    "value": a.value,
                    "distinct_origins": a.distinct_origins,
                    "verified_origins": a.verified_origins,
                    "conflicts": a.conflicts,
                    "status": a.status
                })).collect::<Vec<_>>()
            }))
        }
        "plan" => {
            let request: PlanInput = serde_json::from_slice(input).map_err(|e| e.to_string())?;
            if request.tasks.len() > MAX_TASKS || request.budget > MAX_BUDGET {
                return Err("task count or budget exceeds limit".into());
            }
            let tasks: Vec<_> = request
                .tasks
                .into_iter()
                .map(|t| investigation_dag::Task {
                    id: t.id,
                    dependencies: t.dependencies,
                    authorised: t.authorised,
                    cost_units: t.cost_units,
                })
                .collect();
            let result = investigation_dag::compile(&tasks, MAX_TASKS, request.budget)
                .map_err(|e| format!("{e:?}"))?;
            Ok(json!({
                "schema": "huntsman-investigation-plan-v1",
                "network_action": false,
                "input_sha256": input_sha256,
                "input_bytes": input.len(),
                "input_digest_algorithm": "sha256",
                "grants_authorisation": false,
                "batches": result.batches,
                "blocked": result.blocked,
                "total_cost": result.total_cost
            }))
        }
        _ => Err("usage: investigation-evaluate {corroborate|plan} < input.json".into()),
    }
}

fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [mode] = args.as_slice() else {
        return Err("usage: investigation-evaluate {corroborate|plan} < input.json".into());
    };
    if mode != "corroborate" && mode != "plan" {
        return Err("unsupported mode".into());
    }
    let mut input = Vec::new();
    io::stdin()
        .take(MAX_INPUT_BYTES + 1)
        .read_to_end(&mut input)
        .map_err(|e| e.to_string())?;
    if input.len() as u64 > MAX_INPUT_BYTES {
        return Err("input exceeds 1 MiB".into());
    }
    let result = evaluate(mode, &input)?;
    println!("{result}");
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corroboration_deduplicates_mirrors_and_flags_conflicts() {
        let data = br#"[
            {"subject":"record","predicate":"amount","value":"10","origin":"ledger","verified":true},
            {"subject":"record","predicate":"amount","value":"10","origin":"ledger","verified":true},
            {"subject":"record","predicate":"amount","value":"20","origin":"invoice","verified":false}
        ]"#;
        let result = evaluate("corroborate", data).expect("valid claims");
        assert_eq!(result["assessments"][0]["distinct_origins"], 1);
        assert_eq!(result["assessments"][0]["status"], "CONFLICTED");
        assert_eq!(result["assessments"][1]["status"], "CONFLICTED");
        assert_eq!(result["network_action"], false);
        assert_eq!(result["input_sha256"].as_str().expect("digest").len(), 64);
        assert_eq!(result["input_sha256"], sha256_hex(data));
        assert_eq!(result["input_bytes"], data.len());
        assert_eq!(result["input_digest_algorithm"], "sha256");
    }

    fn sha256_hex(data: &[u8]) -> String {
        digest(&SHA256, data)
            .as_ref()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    #[test]
    fn plan_blocks_unauthorised_dependencies() {
        let data = br#"{"tasks":[
            {"id":"a","dependencies":[],"authorised":false,"cost_units":1},
            {"id":"b","dependencies":["a"],"authorised":true,"cost_units":1},
            {"id":"c","dependencies":[],"authorised":true,"cost_units":1}
        ],"budget":1}"#;
        let result = evaluate("plan", data).expect("valid plan");
        assert_eq!(result["blocked"], json!(["a", "b"]));
        assert_eq!(result["batches"], json!([["c"]]));
        assert_eq!(result["total_cost"], 1);
        assert_eq!(result["input_sha256"], sha256_hex(data));
        assert_eq!(result["input_bytes"], data.len());
        assert_eq!(result["input_digest_algorithm"], "sha256");
    }

    #[test]
    fn input_digest_tracks_exact_bytes() {
        let a = evaluate("corroborate", b"[]").expect("valid empty input");
        let b = evaluate("corroborate", b"[] ").expect("valid whitespace");
        assert_ne!(a["input_sha256"], b["input_sha256"]);
        assert_eq!(a["input_bytes"], 2);
        assert_eq!(b["input_bytes"], 3);
        assert_eq!(a["input_sha256"], sha256_hex(b"[]"));
    }

    #[test]
    fn rejects_unknown_fields_and_excessive_budget() {
        assert!(evaluate("plan", br#"{"tasks":[],"budget":1000001}"#).is_err());
        assert!(evaluate("plan", br#"{"tasks":[],"budget":0,"extra":1}"#).is_err());
        assert!(evaluate("corroborate", br#"[{"unknown":1}]"#).is_err());
        assert!(evaluate("other", b"{}").is_err());
    }
}
