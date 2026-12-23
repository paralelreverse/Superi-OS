use serde_json::{json, Value};
use std::{future::Future, pin::Pin};
use ultima_ai_harness::executor::ToolExecutionResult;
use ultima_ai_harness::mcp_tools::{search_tools_for_turn, to_openai_tool_schema, McpHarnessError, ToolDomain};
use ultima_ai_harness::thinking::*;

struct Fake;
impl ToolRunner for Fake {
    fn run_tool<'a>(&'a self, c: &'a ToolCall, _: bool, _: LoopSecurityState) -> Pin<Box<dyn Future<Output = Result<ToolExecutionResult, McpHarnessError>> + Send + 'a>> {
        Box::pin(async move {
            let a = c.parsed_arguments().unwrap_or_default();
            let n = c.function.name.as_str();
            let q = a["query"].as_str().unwrap_or_default().to_lowercase();
            let has = |w: &[&str]| w.iter().any(|w| q.contains(w));
            let said = match n {
                "files_search" if has(&["electric", "bill", "elektr", "faktúr", "účet"]) => "Found files, the best first:\n1. /var/home/tester/Documents/scan-0412.txt (Document, Today, 16:43): Západoslovenská energetika Faktúra č. 7203311 za elektrinu\n\nText of the first file:\nZápadoslovenská energetika\nFaktúra č. 7203311 za elektrinu, december 2026\nSpolu na úhradu: 84,20 EUR\nSplatnosť: 15. 1. 2027\n".into(),
                "files_search" if has(&["dog", "pes", "psom", "psa"]) => "Found files, the best first:\n1. /var/home/tester/Pictures/IMG_2001.jpg (this photo shows what you searched for, Today, 16:43)\n".into(),
                "files_search" if has(&["rent", "contract", "lease", "landlord", "flat", "zmluv"]) => "Found files, the best first:\n1. /var/home/tester/Documents/scan-0077.txt (Document, Today, 16:43)\n\nText of the first file:\nLease agreement. The tenant pays 520 EUR a month. Notice period: three months. Landlord: Peter Novak, phone 0900 555 010.\n".into(),
                "files_search" => "No files found.".into(),
                "app_open" if !a["app"].as_str().unwrap_or("").to_lowercase().contains("firefox") => return Ok(ToolExecutionResult::err(n, "not installed", format!("`{}` is not installed on this PC. The user can look for it in the Store.", a["app"].as_str().unwrap_or("")))),
                "calculator" | "unit_convert" => match ultima_ai_harness::executor::execute_tool_call(n, &a, &ultima_ai_harness::executor::ToolExecutionContext::load_default().unwrap(), false).await { Ok(r) => return Ok(r), Err(e) => e.to_string() },
                _ => json!({"ok": true}).to_string(),
            };
            Ok(ToolExecutionResult::ok(n, format!("{n} {a}"), ultima_ai_harness::executor::spell_out_dates(&said), vec![]))
        })
    }
}

#[tokio::main]
async fn main() {
    let client = LocalInferenceClient::new("http://127.0.0.1:11436");
    for q in include_str!("questions.txt").lines() {
        let tools: Vec<Value> = search_tools_for_turn(q, ToolDomain::DEFAULT_ENABLED, false, false, false, 6).into_iter().map(to_openai_tool_schema).collect();
        let t = std::time::Instant::now();
        println!("ASK {q}");
        match run_tool_calling_loop(&[ChatMessage::user(q)], tools, &client, &Fake).await {
            Ok(AgentLoopOutcome::Finished { content, steps, .. }) => println!("SAY {:.0}s {:?} {}\n", t.elapsed().as_secs_f32(), steps.iter().map(|s| s.format_line()).collect::<Vec<_>>(), content.replace('\n', " / ")),
            Ok(AgentLoopOutcome::NeedsConfirmation(s)) => println!("SAY needs yes: {}\n", s.pending_call.display_summary()),
            Err(e) => println!("SAY error {e}\n"),
        }
    }
}
