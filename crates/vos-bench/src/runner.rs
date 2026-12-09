//! External agent runner for paired ON/OFF outcome runs.
//!
//! VOS never calls an LLM. An outcome benchmark is driven by an external
//! command (an agent harness script) that receives one task at a time and
//! reports whether it solved it. The command line may contain placeholders:
//!
//! | placeholder     | value                                         |
//! |-----------------|-----------------------------------------------|
//! | `{task_id}`     | task identifier                               |
//! | `{workdir}`     | working directory for the task                |
//! | `{seed}`        | fixed seed shared by both arms                |
//! | `{budget}`      | token budget shared by both arms              |
//! | `{memory}`      | `on` or `off`                                 |
//! | `{prompt_file}` | JSON file with the task (instruction + raw)   |
//!
//! The same values are exported as `VOS_BENCH_TASK_ID`, `VOS_BENCH_WORKDIR`,
//! `VOS_BENCH_SEED`, `VOS_BENCH_BUDGET`, `VOS_BENCH_MEMORY` and
//! `VOS_BENCH_PROMPT_FILE`.
//!
//! The outcome is read from the last stdout line that parses as a JSON
//! object with a `resolved` or `score` key (optionally `tokens`). If no such
//! line exists, exit status 0 means resolved and anything else means failed.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::dataset::OutcomeTask;
use crate::paired::{RunConditions, TaskOutcome};
use crate::{BenchError, Result};

/// The memory switch for one arm.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MemoryArm {
    On,
    Off,
}

impl MemoryArm {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::On => "on",
            Self::Off => "off",
        }
    }
}

/// External agent command with placeholder arguments.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentCommand {
    pub program: String,
    #[serde(default)]
    pub args: Vec<String>,
}

impl AgentCommand {
    /// Split a command line on whitespace, honoring double quotes.
    pub fn parse(command_line: &str) -> Result<Self> {
        let mut parts = Vec::new();
        let mut current = String::new();
        let mut in_quotes = false;
        let mut has_token = false;
        for ch in command_line.chars() {
            match ch {
                '"' => {
                    in_quotes = !in_quotes;
                    has_token = true;
                }
                c if c.is_whitespace() && !in_quotes => {
                    if has_token {
                        parts.push(std::mem::take(&mut current));
                        has_token = false;
                    }
                }
                c => {
                    current.push(c);
                    has_token = true;
                }
            }
        }
        if in_quotes {
            return Err(BenchError::Invalid(
                "agent command has an unterminated quote".to_string(),
            ));
        }
        if has_token {
            parts.push(current);
        }
        let mut iter = parts.into_iter();
        let program = iter
            .next()
            .ok_or_else(|| BenchError::Invalid("agent command is empty".to_string()))?;
        Ok(Self {
            program,
            args: iter.collect(),
        })
    }
}

/// Values substituted into the command for one task in one arm.
#[derive(Debug, Clone, PartialEq)]
pub struct TaskContext {
    pub task_id: String,
    pub workdir: PathBuf,
    pub seed: u64,
    pub budget_tokens: u64,
    pub memory: MemoryArm,
    pub prompt_file: PathBuf,
}

impl TaskContext {
    fn pairs(&self) -> [(&'static str, String); 6] {
        [
            ("task_id", self.task_id.clone()),
            ("workdir", self.workdir.display().to_string()),
            ("seed", self.seed.to_string()),
            ("budget", self.budget_tokens.to_string()),
            ("memory", self.memory.as_str().to_string()),
            ("prompt_file", self.prompt_file.display().to_string()),
        ]
    }
}

/// Substitute `{placeholder}` tokens in one argument.
pub fn expand_placeholders(arg: &str, ctx: &TaskContext) -> String {
    let mut out = arg.to_string();
    for (key, value) in ctx.pairs() {
        out = out.replace(&format!("{{{key}}}"), &value);
    }
    out
}

/// Parsed agent report.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AgentReport {
    pub resolved: bool,
    pub score: Option<f64>,
    pub tokens: Option<u64>,
}

/// Parse the agent's stdout; falls back to the exit status.
pub fn parse_agent_output(stdout: &str, exit_success: bool) -> AgentReport {
    for line in stdout.lines().rev() {
        let Ok(Value::Object(map)) = serde_json::from_str::<Value>(line.trim()) else {
            continue;
        };
        if !map.contains_key("resolved") && !map.contains_key("score") {
            continue;
        }
        let score = map.get("score").and_then(Value::as_f64);
        let resolved = map
            .get("resolved")
            .and_then(Value::as_bool)
            .unwrap_or_else(|| score.is_some_and(|s| s >= 1.0));
        return AgentReport {
            resolved,
            score,
            tokens: map.get("tokens").and_then(Value::as_u64),
        };
    }
    AgentReport {
        resolved: exit_success,
        score: None,
        tokens: None,
    }
}

/// Run the agent for one task in one arm.
pub fn run_task(agent: &AgentCommand, ctx: &TaskContext) -> Result<TaskOutcome> {
    let mut command = Command::new(expand_placeholders(&agent.program, ctx));
    command.args(agent.args.iter().map(|a| expand_placeholders(a, ctx)));
    for (key, value) in ctx.pairs() {
        command.env(format!("VOS_BENCH_{}", key.to_ascii_uppercase()), value);
    }
    if ctx.workdir.is_dir() {
        command.current_dir(&ctx.workdir);
    }
    let started = Instant::now();
    let output = command
        .output()
        .map_err(|e| BenchError::io(format!("agent command `{}`", agent.program), e))?;
    let duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let report = parse_agent_output(&stdout, output.status.success());
    if let Some(score) = report.score
        && !(0.0..=1.0).contains(&score)
    {
        return Err(BenchError::Invalid(format!(
            "agent reported score {score} outside [0, 1] for task `{}`",
            ctx.task_id
        )));
    }
    Ok(TaskOutcome {
        task_id: ctx.task_id.clone(),
        resolved: report.resolved,
        score: report.score,
        tokens: report.tokens,
        duration_ms: Some(duration_ms),
    })
}

/// Settings for a paired outcome run.
#[derive(Debug, Clone, PartialEq)]
pub struct PairedRunPlan {
    pub agent: AgentCommand,
    pub conditions: RunConditions,
    /// Base working directory; each task runs in `<workdir>/<task_id>` if
    /// that directory exists, otherwise in `<workdir>`.
    pub workdir: PathBuf,
    /// Directory where prompt files are written.
    pub scratch_dir: PathBuf,
}

/// Outcomes of both arms.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PairedRunOutcomes {
    pub on: Vec<TaskOutcome>,
    pub off: Vec<TaskOutcome>,
}

fn safe_file_stem(id: &str) -> String {
    id.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// Run every task in both arms. Arms alternate per task (OFF first on even
/// indices, ON first on odd) so slow drift in the agent backend does not
/// systematically favor one arm.
pub fn run_paired(plan: &PairedRunPlan, tasks: &[OutcomeTask]) -> Result<PairedRunOutcomes> {
    std::fs::create_dir_all(&plan.scratch_dir)
        .map_err(|e| BenchError::io(plan.scratch_dir.display().to_string(), e))?;
    let mut outcomes = PairedRunOutcomes::default();
    for (idx, task) in tasks.iter().enumerate() {
        let prompt_file = plan
            .scratch_dir
            .join(format!("{}.task.json", safe_file_stem(&task.id)));
        let payload = serde_json::to_string_pretty(task)
            .map_err(|e| BenchError::json(format!("task `{}`", task.id), e))?;
        std::fs::write(&prompt_file, payload)
            .map_err(|e| BenchError::io(prompt_file.display().to_string(), e))?;
        let task_dir = plan.workdir.join(safe_file_stem(&task.id));
        let workdir = if task_dir.is_dir() {
            task_dir
        } else {
            plan.workdir.clone()
        };
        let order = if idx % 2 == 0 {
            [MemoryArm::Off, MemoryArm::On]
        } else {
            [MemoryArm::On, MemoryArm::Off]
        };
        for memory in order {
            let ctx = TaskContext {
                task_id: task.id.clone(),
                workdir: workdir.clone(),
                seed: plan.conditions.seed,
                budget_tokens: plan.conditions.budget_tokens,
                memory,
                prompt_file: prompt_file.clone(),
            };
            let outcome = run_task(&plan.agent, &ctx)?;
            match memory {
                MemoryArm::On => outcomes.on.push(outcome),
                MemoryArm::Off => outcomes.off.push(outcome),
            }
        }
    }
    Ok(outcomes)
}

/// Write outcomes as JSONL.
pub fn write_outcomes(path: &Path, outcomes: &[TaskOutcome]) -> Result<()> {
    let mut body = String::new();
    for outcome in outcomes {
        let line = serde_json::to_string(outcome)
            .map_err(|e| BenchError::json(format!("outcome `{}`", outcome.task_id), e))?;
        body.push_str(&line);
        body.push('\n');
    }
    std::fs::write(path, body).map_err(|e| BenchError::io(path.display().to_string(), e))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx(memory: MemoryArm) -> TaskContext {
        TaskContext {
            task_id: "t-1".into(),
            workdir: PathBuf::from("work"),
            seed: 7,
            budget_tokens: 8000,
            memory,
            prompt_file: PathBuf::from("p.json"),
        }
    }

    #[test]
    fn parses_quoted_command_lines() {
        let cmd = AgentCommand::parse(r#"python "my agent.py" --memory {memory}"#).unwrap();
        assert_eq!(cmd.program, "python");
        assert_eq!(cmd.args, vec!["my agent.py", "--memory", "{memory}"]);
        assert!(AgentCommand::parse("  ").is_err());
        assert!(AgentCommand::parse("a \"b").is_err());
    }

    #[test]
    fn expands_all_placeholders() {
        let c = ctx(MemoryArm::Off);
        assert_eq!(
            expand_placeholders("{task_id}:{seed}:{budget}:{memory}:{prompt_file}", &c),
            "t-1:7:8000:off:p.json"
        );
        assert_eq!(expand_placeholders("--wd={workdir}", &c), "--wd=work");
    }

    #[test]
    fn reads_last_json_report_or_exit_status() {
        let out = "log line\n{\"resolved\":false}\n{\"resolved\":true,\"tokens\":1200}\nbye\n";
        let r = parse_agent_output(out, false);
        assert!(r.resolved);
        assert_eq!(r.tokens, Some(1200));
        let s = parse_agent_output("{\"score\":0.5}", true);
        assert!(!s.resolved);
        assert_eq!(s.score, Some(0.5));
        assert!(parse_agent_output("{\"other\":1}\nplain", true).resolved);
        assert!(!parse_agent_output("", false).resolved);
    }

    #[test]
    fn missing_program_is_an_error() {
        let agent = AgentCommand {
            program: "vos-bench-definitely-missing-program".into(),
            args: vec![],
        };
        assert!(run_task(&agent, &ctx(MemoryArm::On)).is_err());
    }
}
