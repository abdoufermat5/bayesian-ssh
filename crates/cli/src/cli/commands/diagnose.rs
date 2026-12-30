//! Offline command failure diagnosis with automatic secret redaction (`bssh diagnose`).

use crate::config::AppConfig;
use crate::services::ai::synthesis::{
    ErrorDiagnosisRequest, ErrorDiagnosisResult, diagnose_command_error,
    diagnose_offline_heuristics,
};
use crate::ui::{KvList, Style, Tone, heading};
use anyhow::Result;
use std::io::{IsTerminal, Read};

/// CLI arguments for `bssh diagnose`.
#[derive(Debug, Clone)]
pub struct DiagnoseArgs {
    pub command: String,
    pub exit_code: i32,
    pub output: Option<String>,
    pub cwd: Option<String>,
    pub host: Option<String>,
    pub json: bool,
}

/// Run offline heuristic diagnosis with secret redaction.
pub fn run_diagnosis(args: &DiagnoseArgs, output_tail: String) -> ErrorDiagnosisResult {
    let req = ErrorDiagnosisRequest {
        command: args.command.clone(),
        exit_code: args.exit_code,
        cwd: args.cwd.clone(),
        host_os: args.host.clone(),
        host_kind: Some("ssh".to_string()),
        output_tail,
    };
    diagnose_offline_heuristics(&req, &[])
}

/// Format a diagnosis result for terminal display.
pub fn format_diagnosis_text(result: &ErrorDiagnosisResult, style: &Style) -> String {
    let risk_tone = match result.risk_level.to_ascii_lowercase().as_str() {
        "high" => Tone::Bad,
        "medium" => Tone::Warn,
        "low" => Tone::Ok,
        _ => Tone::Info,
    };

    let mut out = String::new();
    let source_label = if result.used_llm { "llm" } else { "offline" };
    out.push_str(&heading(style, "Command Diagnosis", Some(source_label)));
    out.push_str("\n\n");

    let mut summary = KvList::new();
    summary.push("Root cause", style.paint(Tone::Strong, &result.root_cause));
    summary.push("Risk level", style.paint(risk_tone, &result.risk_level));
    summary.push("Redactions", result.redactions_applied.to_string());
    summary.push("Explanation", result.explanation.clone());
    if let Some(ref fix) = result.suggested_fix {
        summary.push("Suggested fix", style.paint(Tone::Info, fix));
    }
    out.push_str(&summary.render(style));
    out.push('\n');
    out
}

fn read_output_tail(explicit: Option<String>) -> Result<String> {
    if let Some(text) = explicit {
        return Ok(text);
    }
    let mut stdin = std::io::stdin();
    if stdin.is_terminal() {
        return Ok(String::new());
    }
    let mut buf = String::new();
    stdin.read_to_string(&mut buf)?;
    Ok(buf)
}

pub async fn execute(args: DiagnoseArgs) -> Result<()> {
    let output_tail = read_output_tail(args.output.clone())?;
    let backend = AppConfig::load(None).ok().and_then(|c| c.ai.llm_backend);
    let req = ErrorDiagnosisRequest {
        command: args.command.clone(),
        exit_code: args.exit_code,
        cwd: args.cwd.clone(),
        host_os: args.host.clone(),
        host_kind: Some("ssh".to_string()),
        output_tail: output_tail.clone(),
    };
    let result = match diagnose_command_error(backend.as_ref(), &req, &[]).await {
        Ok(res) => res,
        Err(err) => {
            if !args.json {
                eprintln!("[warn] LLM diagnosis unavailable ({err}); using offline heuristics");
            }
            diagnose_offline_heuristics(&req, &[])
        }
    };

    if args.json {
        println!("{}", serde_json::to_string_pretty(&result)?);
    } else {
        let style = Style::terminal();
        print!("{}", format_diagnosis_text(&result, &style));
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnoses_common_failure_and_redacts_secrets() {
        let args = DiagnoseArgs {
            command: "curl http://127.0.0.1:8080".to_string(),
            exit_code: 7,
            output: None,
            cwd: Some("/srv/app".to_string()),
            host: Some("web-prod".to_string()),
            json: false,
        };
        let tail = "Connection refused using postgres://admin:superSecretPw@db:5432/app";
        let result = run_diagnosis(&args, tail.to_string());

        assert_eq!(result.root_cause, "Connection refused");
        assert!(result.redactions_applied >= 1);
        assert!(result.suggested_fix.is_some());

        let text = format_diagnosis_text(&result, &Style::plain());
        assert!(
            text.starts_with("Command Diagnosis  offline\n\n  Root cause"),
            "{text:?}"
        );
        assert!(text.ends_with('\n'), "{text:?}");
        assert!(text.contains("Connection refused"));
        assert!(!text.contains("superSecretPw"));
        assert!(text.contains("Redactions"));
    }

    #[test]
    fn diagnoses_exit_code_127_as_command_not_found() {
        let args = DiagnoseArgs {
            command: "nonexistent-tool --version".to_string(),
            exit_code: 127,
            output: None,
            cwd: None,
            host: None,
            json: true,
        };
        let result = run_diagnosis(&args, String::new());
        assert_eq!(result.root_cause, "Command not found");
        assert_eq!(result.risk_level, "low");

        let json = serde_json::to_string(&result).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed["root_cause"], "Command not found");
        assert_eq!(parsed["risk_level"], "low");
    }

    #[test]
    fn diagnoses_disk_full_with_high_risk() {
        let args = DiagnoseArgs {
            command: "apt-get upgrade".to_string(),
            exit_code: 100,
            output: None,
            cwd: None,
            host: None,
            json: false,
        };
        let result = run_diagnosis(&args, "No space left on device".to_string());
        assert_eq!(result.root_cause, "Disk full");
        assert_eq!(result.risk_level, "high");
    }
}
