//! The models each provider lets the person use, as its own command line lists them, so there's no
//! list here to keep up to date:
//!
//! | Provider | Asked with |
//! | --- | --- |
//! | Claude Code | the `initialize` request its Agent SDK starts with, and no prompt |
//! | Codex | `codex debug models` |
//! | Antigravity | `agy models` |
//! | Grok Build | `grok models` |
//!
//! Only the current generation is offered (`current`).

use std::time::Duration;

use serde::Serialize;
use serde_json::Value;
use tauri::AppHandle;

use crate::agent_launch::{answer, empty_dir, Plan};

#[derive(Serialize, Debug, PartialEq, Clone)]
pub struct Model {
    /// What the command calls it.
    pub id: String,
    pub name: String,
    /// The same for the next version of this model, which takes its place once it's out.
    pub family: String,
    /// How hard it can think, least first. Empty when that can't be chosen.
    pub efforts: Vec<String>,
    /// How hard it thinks unless told otherwise, if the command says.
    pub effort: Option<String>,
}

const LISTED_WITHIN: Duration = Duration::from_secs(30);

/// The models `agent` has for this person, asked as `run`.
#[tauri::command]
pub async fn agents_models(
    app: AppHandle,
    run: String,
    agent: String,
) -> Result<Vec<Model>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let (plan, read) = listing(&agent)?;
        let program = plan.program;
        let said = answer(run, plan, &empty_dir(&app)?, LISTED_WITHIN)?;
        let models = current(read(&said));
        if models.is_empty() {
            return Err(format!(
                "{program} listed no models. Are you signed in to it?"
            ));
        }
        Ok(models)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Reads what a command said.
type Reader = fn(&str) -> Vec<Listed>;

/// How to have `agent` list its models, and how to read what it says.
fn listing(agent: &str) -> Result<(Plan, Reader), String> {
    let claude_args: &[&str] = &[
        "-p",
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
        "--verbose",
        "--safe-mode",
        "--strict-mcp-config",
        "--no-session-persistence",
    ];
    let (program, args, read): (_, &[&str], Reader) = match agent {
        "claude" => ("claude", claude_args, claude),
        "codex" => ("codex", &["debug", "models"], codex),
        "antigravity" => ("agy", &["models"], antigravity),
        "grok" => ("grok", &["models"], grok),
        _ => return Err("Writan doesn't know that provider.".into()),
    };
    let plan = Plan {
        program,
        args: args.iter().map(|a| (*a).to_owned()).collect(),
        stdin: (agent == "claude").then(|| CLAUDE_ASK.to_owned()),
        file: None,
    };
    Ok((plan, read))
}

const CLAUDE_ASK: &str =
    "{\"type\":\"control_request\",\"request_id\":\"1\",\"request\":{\"subtype\":\"initialize\"}}\n";

/// A model as its command lists it, before its family and version are known.
#[derive(Debug, Clone)]
struct Listed {
    id: String,
    name: String,
    efforts: Vec<String>,
    effort: Option<String>,
}

fn text(v: &Value, key: &str) -> Option<String> {
    v[key].as_str().map(str::to_owned)
}

/// Its names always mean the latest: `opus`, called “Opus 5.6” at the start of its description.
fn claude(said: &str) -> Vec<Listed> {
    let answer = said
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .find(|v| v["type"] == "control_response");
    let Some(answer) = answer else {
        return Vec::new();
    };
    let models = answer["response"]["response"]["models"].as_array();
    models
        .into_iter()
        .flatten()
        // One of the others, said again.
        .filter(|m| m["value"] != "default")
        .filter_map(|m| {
            let short = text(m, "displayName")?;
            let full = text(m, "description")
                .and_then(|d| d.split(" · ").next().map(str::to_owned))
                .filter(|d| d.starts_with(&short) && d.len() < short.len() + 12);
            let efforts = m["supportedEffortLevels"].as_array();
            Some(Listed {
                id: text(m, "value")?,
                name: full.unwrap_or(short),
                efforts: efforts
                    .into_iter()
                    .flatten()
                    .filter_map(|e| e.as_str().map(str::to_owned))
                    .collect(),
                effort: None,
            })
        })
        .collect()
}

fn codex(said: &str) -> Vec<Listed> {
    let list: Value = serde_json::from_str(said).unwrap_or_default();
    let mut models: Vec<&Value> = list["models"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|m| m["visibility"] == "list")
        .collect();
    models.sort_by_key(|m| m["priority"].as_i64().unwrap_or(i64::MAX));
    models
        .into_iter()
        .filter_map(|m| {
            let efforts = m["supported_reasoning_levels"].as_array();
            let name = text(m, "display_name")?;
            Some(Listed {
                id: text(m, "slug")?,
                // “GPT-6.2-Sol”, and “GPT-6.1 Terra”.
                name: match name.rsplit_once('-') {
                    Some((start, end)) if start.contains('-') => format!("{start} {end}"),
                    _ => name,
                },
                efforts: efforts
                    .into_iter()
                    .flatten()
                    .filter_map(|e| text(e, "effort"))
                    // Ways of working for hours, or with several agents, rather than thinking.
                    .filter(|e| e != "ultra" && e != "persistent")
                    .collect(),
                effort: text(m, "default_reasoning_level"),
            })
        })
        .collect()
}

const EFFORTS: [&str; 7] = ["none", "minimal", "low", "medium", "high", "xhigh", "max"];

/// A line for each effort of each model: `gemini-4-neon-high`, a tab, `Gemini Neon (High)`.
fn antigravity(said: &str) -> Vec<Listed> {
    let mut models: Vec<Listed> = Vec::new();
    for line in said.lines() {
        let Some((id, name)) = line.split_once('\t') else {
            continue;
        };
        let (id, name) = (id.trim(), name.trim());
        let split = id
            .rsplit_once('-')
            .filter(|(_, e)| EFFORTS.contains(e) && name.ends_with(')'));
        let Some((base, effort)) = split else {
            models.push(Listed {
                id: id.into(),
                name: name.into(),
                efforts: Vec::new(),
                effort: None,
            });
            continue;
        };
        if let Some(m) = models.iter_mut().find(|m| m.id == base) {
            m.efforts.push(effort.into());
            continue;
        }
        let name = name.rsplit_once(" (").map_or(name, |(n, _)| n);
        models.push(Listed {
            id: base.into(),
            name: name.into(),
            efforts: vec![effort.into()],
            effort: None,
        });
    }
    for m in &mut models {
        m.efforts
            .sort_by_key(|e| EFFORTS.iter().position(|x| x == e));
    }
    models
}

/// `  * grok-4.7 (default)` and `  - grok-4.6`, under “Available models:”. It doesn't say how hard
/// they can think: every Grok 4 model takes these three.
fn grok(said: &str) -> Vec<Listed> {
    let after = said.split_once("Available models:").map_or("", |(_, l)| l);
    after
        .lines()
        .filter_map(|l| {
            let l = l.trim();
            let l = l.strip_prefix("* ").or_else(|| l.strip_prefix("- "))?;
            let id = l.strip_suffix(" (default)").unwrap_or(l).trim();
            let reasons = id.starts_with("grok-4");
            Some(Listed {
                id: id.into(),
                name: id.replacen("grok-", "Grok ", 1),
                efforts: if reasons {
                    vec!["low".into(), "medium".into(), "high".into()]
                } else {
                    Vec::new()
                },
                effort: None,
            })
        })
        .collect()
}

/// A model's maker, its family, and its version: `gpt-6.2-sol` is OpenAI's `gpt-sol`, 6.2.
fn parts(id: &str) -> (String, String, Vec<u32>) {
    let (mut words, mut version) = (Vec::new(), Vec::new());
    for part in id.split('-') {
        let numbers: Result<Vec<u32>, _> = part.split('.').map(str::parse).collect();
        match numbers {
            Ok(n) => version.extend(n),
            Err(_) => words.push(part),
        }
    }
    let maker = words.first().copied().unwrap_or_default().to_owned();
    (maker, words.join("-"), version)
}

/// Leaves out a model when there's a newer one of its family, or its maker has started a new
/// generation since: with GPT-6.2 Sol there, not GPT-6.1 Sol, and not GPT-5.5.
fn current(listed: Vec<Listed>) -> Vec<Model> {
    let all: Vec<_> = listed.iter().map(|m| parts(&m.id)).collect();
    listed
        .into_iter()
        .zip(&all)
        .filter(|(_, (maker, family, version))| {
            let newer = all.iter().any(|(_, f, v)| f == family && v > version);
            let old = !version.is_empty()
                && all
                    .iter()
                    .any(|(m, _, v)| m == maker && v.first() > version.first());
            !newer && !old
        })
        .map(|(m, (_, family, _))| Model {
            id: m.id,
            name: m.name,
            family: family.clone(),
            efforts: m.efforts,
            effort: m.effort,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(models: Vec<Listed>) -> Vec<String> {
        current(models)
            .into_iter()
            .map(|m| format!("{} = {} {}", m.id, m.name, m.efforts.join("/")))
            .collect()
    }

    #[test]
    fn claude_names_its_latest() {
        let said = r#"{"type":"system"}
{"type":"control_response","response":{"response":{"models":[
{"value":"default","displayName":"Default (recommended)","description":"Use the default model"},
{"value":"opus","displayName":"Opus","description":"Opus 5.6 · For complex work","supportedEffortLevels":["low","high"]},
{"value":"haiku","displayName":"Haiku","description":"Fastest for quick answers"}]}}}"#
            .replace(":[\n", ":[")
            .replace(",\n", ",");
        assert_eq!(
            names(claude(&said)),
            ["opus = Opus 5.6 low/high", "haiku = Haiku "]
        );
    }

    #[test]
    fn codex_keeps_the_newest_of_each_family() {
        let model = |slug: &str, name: &str, priority: u32, visibility: &str| {
            serde_json::json!({ "slug": slug, "display_name": name, "priority": priority,
                "visibility": visibility, "default_reasoning_level": "low",
                "supported_reasoning_levels": [{ "effort": "low" }, { "effort": "ultra" }] })
        };
        let said = serde_json::json!({ "models": [
            model("gpt-6.1-sol", "GPT-6.1-Sol", 6, "list"),
            model("gpt-6.2-sol", "GPT-6.2-Sol", 2, "list"),
            model("gpt-6.3-astra", "GPT-6.3-Astra", 1, "list"),
            model("gpt-6-luna", "GPT-6-Luna", 9, "list"),
            model("gpt-5.6-luna", "GPT-5.6-Luna", 10, "list"),
            model("gpt-5.5", "GPT-5.5", 11, "list"),
            model("codex-auto-review", "Codex Auto Review", 12, "hide"),
        ] });
        assert_eq!(
            names(codex(&said.to_string())),
            [
                "gpt-6.3-astra = GPT-6.3 Astra low",
                "gpt-6.2-sol = GPT-6.2 Sol low",
                "gpt-6-luna = GPT-6 Luna low"
            ]
        );
    }

    #[test]
    fn antigravity_has_a_line_for_each_effort() {
        let said = "Fetching available models...\n\
            gemini-4-neon-high\tGemini Neon (High)\n\
            gemini-4-neon-low\tGemini Neon (Low)\n\
            gemini-helium-medium\tGemini Helium (Medium)\n\
            gemini-pro-orchestrator\tOrchestrator (Carbon)\n\
            claude-opus-5-5-high\tClaude Opus 5.5 (High)\n";
        assert_eq!(
            names(antigravity(said)),
            [
                "gemini-4-neon = Gemini Neon low/high",
                "gemini-helium = Gemini Helium medium",
                "gemini-pro-orchestrator = Orchestrator (Carbon) ",
                "claude-opus-5-5 = Claude Opus 5.5 high"
            ]
        );
    }

    #[test]
    fn grok_lists_its_default_first() {
        let said = "You are logged in with grok.com.\n\nDefault model: grok-4.7\n\n\
            Available models:\n  * grok-4.7 (default)\n  - grok-4.6\n  - grok-code\n";
        assert_eq!(
            names(grok(said)),
            [
                "grok-4.7 = Grok 4.7 low/medium/high",
                "grok-code = Grok code "
            ]
        );
    }
}
